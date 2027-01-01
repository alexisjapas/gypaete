//! What agents ask their user, what the user answers, the points they
//! follow (ADR 0043), and the sheets agents tell them (ADR 0049).
//!
//! It is kept on disk, beside the list of sessions: a question outlives the
//! session that asks it, and the daemon. Whoever changes something is
//! answered once it is written, or told that it could not be, and nothing
//! is changed then. The thread that owns the state does not wait for the
//! disk: it [`Questions::promise`]s an answer, and hears from the thread
//! that writes.
//!
//! An answer is written to an agent by [`Messages`], as what is handed over
//! is. Which ones are to be is not kept twice: [`Questions::settle`] has
//! those held that should be, whatever happened before, be it that the
//! daemon was started again.

mod decided;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};

use gypaete_agents::Agent;
use gypaete_proto::{
    Ask, Document, ErrorCode, ErrorReply, FollowUp, Query, QueryAnswer, Question, QuestionChange,
    QuestionList, QuestionStep, ServerReply, SessionId, SessionInfo, Sheet, Tell,
};
use serde_json::{Value, json};

use self::decided::Decided;
pub(crate) use self::decided::ToRead;
use crate::handovers::can_be_handed_one;
use crate::messages::{Messages, Topic};
use crate::records;
use crate::registry::{Event, Request};

/// The version of the file. Another one is not read: it is put aside.
const FILE_VERSION: u64 = 1;

const FILE_NAME: &str = "questions.json";

/// How many questions of one session can wait for the user at a time. More
/// than that is no longer read.
const OPEN_AT_MOST: usize = 5;
/// How many points of one repository can wait to be done.
const FOLLOWED_AT_MOST: usize = 100;
/// How many questions that are over, and points that are done, are kept of
/// each repository.
const KEPT: usize = 100;

const QUERIES_AT_MOST: usize = 4;
const CHOICES: std::ops::RangeInclusive<usize> = 2..=5;

/// How long each part can be, in characters.
const TITLE_CHARACTERS: usize = 120;
const TEXT_CHARACTERS: usize = 300;
const CHOICE_CHARACTERS: usize = 200;
const WHY_CHARACTERS: usize = 1000;
const FOLLOWED_CHARACTERS: usize = 1000;
const REASON_CHARACTERS: usize = 300;
/// And in bytes, for what can be long.
const CONTEXT_BYTES: usize = 12 << 10;
const NOTE_BYTES: usize = 8 << 10;
pub(crate) const DOCUMENT_BYTES: usize = 256 << 10;
/// An explanation longer than this is not read beside a terminal.
const SHEET_BYTES: usize = 64 << 10;

/// A question, with the text of what there is to read with it: clients ask
/// for it when it is read.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    question: Question,
    document: String,
    /// Where the document was read, to tell its agent when it changes;
    /// empty when it is not known.
    path: String,
}

/// A sheet, with its text: clients ask for it when it is read.
#[derive(Clone, Debug, PartialEq)]
struct Told {
    sheet: Sheet,
    text: String,
}

/// All there is to write, as it is at one time.
#[derive(Clone, Debug, Default, PartialEq)]
struct All {
    /// The next identifier: one that nothing had, over or not.
    next: u64,
    questions: Vec<Kept>,
    follow_ups: Vec<FollowUp>,
    sheets: Vec<Told>,
    decided: Vec<Decided>,
}

/// What was before a change, by its identifier: `None` for what was not
/// there.
#[derive(Debug, Default)]
struct Before {
    questions: Vec<(u64, Option<Kept>)>,
    follow_ups: Vec<(u64, Option<FollowUp>)>,
    sheets: Vec<(u64, Option<Told>)>,
    decided: Vec<(u64, Option<Decided>)>,
}

/// What whoever asked for a change is answered once it is on disk.
#[derive(Debug)]
struct Promise {
    request: Request,
    reply: ServerReply,
    before: Before,
}

pub(crate) struct Questions {
    all: All,
    /// The changes that are being written, and those that came since.
    writing: Option<Vec<Promise>>,
    promised: Vec<Promise>,
    /// Something changed that nobody waits for: it is written all the same.
    changed: bool,
    writer: Option<Writer>,
    /// Numbers what is read before an answer is given.
    reads: u64,
}

struct Writer {
    to_write: Sender<All>,
    /// What came of each, in turn.
    written: Receiver<io::Result<()>>,
    thread: JoinHandle<()>,
}

impl Drop for Questions {
    /// Returns once everything is written as it last was.
    fn drop(&mut self) {
        let left = self.changed || !self.promised.is_empty();
        if let Some(writer) = self.writer.take() {
            if left {
                let _ = writer.to_write.send(self.all.clone());
            }
            drop(writer.to_write);
            let _ = writer.thread.join();
        }
    }
}

impl Questions {
    /// Reads what is kept for the sessions of `runtime_dir`. A file that
    /// cannot be used is put aside rather than written over. `events` is
    /// told when something was written.
    pub(crate) fn open(data_dir: &Path, runtime_dir: &Path, events: SyncSender<Event>) -> Self {
        let directory = records::directory(data_dir, runtime_dir);
        let all = records::read_or_put_aside(&directory, FILE_NAME, parse).unwrap_or_default();
        Self {
            all: All {
                next: all.next.max(1),
                ..all
            },
            writing: None,
            promised: Vec::new(),
            changed: false,
            writer: writer(directory, events)
                .inspect_err(|error| log::error!("cannot keep what is asked: {error}"))
                .ok(),
            reads: 0,
        }
    }

    pub(crate) fn list(&self) -> QuestionList {
        QuestionList {
            questions: self
                .all
                .questions
                .iter()
                .map(|kept| kept.question.clone())
                .collect(),
            follow_ups: self.all.follow_ups.clone(),
            sheets: self
                .all
                .sheets
                .iter()
                .map(|told| told.sheet.clone())
                .collect(),
            decided: (self.all.decided.iter())
                .map(|one| one.answer.clone())
                .collect(),
        }
    }

    /// The highest number a session that is named here has: no other session
    /// is to have it, the answer would go to that one.
    pub(crate) fn highest_session(&self) -> u64 {
        let asked = self
            .all
            .questions
            .iter()
            .flat_map(|kept| [&kept.question.session, &kept.question.to]);
        let followed = self.all.follow_ups.iter().map(|one| &one.session);
        let told = self.all.sheets.iter().map(|told| &told.sheet.session);
        let decided = self.all.decided.iter().map(|one| &one.answer.to);
        asked
            .chain(followed)
            .chain(told)
            .filter_map(Option::as_ref)
            .chain(decided)
            .filter_map(|session| session.as_str().parse().ok())
            .max()
            .unwrap_or(0)
    }

    /// The number that the next question has.
    pub(crate) fn next_number(&self) -> u64 {
        self.all.next
    }

    /// The questions of the agent of `session` that wait for the user.
    pub(crate) fn open_of(&self, session: &SessionId) -> Vec<u64> {
        let all = self.all.questions.iter().map(|kept| &kept.question);
        all.filter(|question| question.is_open() && question.session.as_ref() == Some(session))
            .map(|question| question.id)
            .collect()
    }

    /// The questions asked from a worktree whose agent has not had its
    /// answer, the oldest first. Its session can be closed.
    pub(crate) fn unanswered(&self, repository: &str, worktree: &str) -> Vec<&Question> {
        self.asked_from(repository, worktree)
            .filter(|question| !question.step.is_over())
            .collect()
    }

    /// The first question that keeps a worktree from being merged by itself:
    /// its agent has not had the answer, and it is not among those `known` to
    /// the user, who agreed all the same.
    pub(crate) fn that_stops(
        &self,
        repository: &str,
        worktree: &str,
        known: &[u64],
    ) -> Option<&Question> {
        self.asked_from(repository, worktree)
            .find(|question| !question.step.is_over() && !known.contains(&question.id))
    }

    /// Whether the user had something to answer from a worktree: one of the
    /// questions `known`, or one from the number `since` on that was not
    /// taken back without them.
    pub(crate) fn had_to_answer(
        &self,
        repository: &str,
        worktree: &str,
        known: &[u64],
        since: Option<u64>,
    ) -> bool {
        self.asked_from(repository, worktree).any(|question| {
            let is_void = matches!(
                question.step,
                QuestionStep::PutAway | QuestionStep::Withdrawn(_) | QuestionStep::Replaced(_)
            );
            let is_new = since.is_some_and(|since| question.id >= since);
            known.contains(&question.id) || is_new && !is_void
        })
    }

    fn asked_from(&self, repository: &str, worktree: &str) -> impl Iterator<Item = &Question> {
        let all = self.all.questions.iter().map(|kept| &kept.question);
        all.filter(move |question| {
            question.repository == repository && question.worktree == worktree
        })
    }

    // ----------------------------------------------------------- Changes

    /// Takes in what the agent of `from` asks. `request` is answered once it
    /// is on disk.
    pub(crate) fn ask(
        &mut self,
        request: Request,
        from: &SessionInfo,
        ask: Ask,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let ask = checked_ask(ask)?;
        if let Some(id) = ask.replaces {
            self.own_and_open(&from.id, id)?;
        }
        let of_this_one = |kept: &&Kept| {
            kept.question.is_open() && kept.question.session.as_ref() == Some(&from.id)
        };
        // Asked again under the same title, it is replaced too.
        let replaced: Vec<u64> = self
            .all
            .questions
            .iter()
            .filter(of_this_one)
            .filter(|kept| {
                kept.question.title == ask.title || Some(kept.question.id) == ask.replaces
            })
            .map(|kept| kept.question.id)
            .collect();
        let open = self.all.questions.iter().filter(of_this_one).count();
        if open - replaced.len() >= OPEN_AT_MOST {
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                format!(
                    "{OPEN_AT_MOST} questions from here wait for the user already: decide this \
                     one yourself and tell them, or go on with what does not depend on it"
                ),
            ));
        }
        let mut before = Before::default();
        let id = self.next_id();
        // What it replaces stays, to be read, and says by what.
        for old in &replaced {
            if let Some(kept) = self
                .all
                .questions
                .iter_mut()
                .find(|kept| kept.question.id == *old)
            {
                before.questions.push((*old, Some(kept.clone())));
                kept.question.step = QuestionStep::Replaced(id);
                kept.question.step_unix_ms = now;
            }
        }
        before.questions.push((id, None));
        let document = ask.document.unwrap_or_default();
        self.all.questions.push(Kept {
            question: Question {
                id,
                session: Some(from.id.clone()),
                to: None,
                repository: from.repository.clone(),
                worktree: from.worktree.clone(),
                agent: from.agent.clone(),
                title: ask.title,
                context: ask.context,
                queries: ask.queries,
                document: document.name,
                answers: Vec::new(),
                step: QuestionStep::Open,
                asked_unix_ms: now,
                step_unix_ms: now,
                replaces: ask.replaces.or_else(|| replaced.first().copied()),
                document_changed: false,
                let_go: false,
            },
            document: document.text,
            path: document.path,
        });
        self.promise(request, ServerReply::Number(id), before);
        Ok(())
    }

    /// The agent of `session` takes back a question it asked, for `reason`:
    /// it is over, and was not answered.
    pub(crate) fn withdraw(
        &mut self,
        request: Request,
        session: &SessionId,
        id: u64,
        reason: &str,
        now: u64,
    ) -> Result<(), ErrorReply> {
        self.own_and_open(session, id)?;
        let reason = in_one_line(reason);
        if reason.is_empty() || reason.chars().count() > REASON_CHARACTERS {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!(
                    "say why in one line, of {REASON_CHARACTERS} characters at most: the user \
                     reads it where the question was"
                ),
            ));
        }
        self.change(request, id, now, |question| {
            question.step = QuestionStep::Withdrawn(reason);
        });
        Ok(())
    }

    /// Refuses what the agent of `session` does to question `id`, unless it
    /// asked it and the user has not answered it.
    fn own_and_open(&self, session: &SessionId, id: u64) -> Result<(), ErrorReply> {
        let question = &self.get(id)?.question;
        if question.session.as_ref() != Some(session) {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!("question {id} was not asked from this session"),
            ));
        }
        match &question.step {
            QuestionStep::Open => Ok(()),
            QuestionStep::Held(_) | QuestionStep::Written => Err(ErrorReply::new(
                ErrorCode::Failed,
                format!(
                    "the user answered question {id} already, and the answer comes to you as a \
                     message: go by it, and ask anew only what it leaves open"
                ),
            )),
            _ => Err(over(question)),
        }
    }

    /// What the agent of `session` is to be told as its turn ends: which of
    /// the documents of its open questions are no longer what it asked
    /// about, once each. The files are read now, and only those: a few
    /// small files, once a turn.
    pub(crate) fn at_turn_end(&mut self, session: &SessionId) -> Option<String> {
        let mut changed = Vec::new();
        for kept in &mut self.all.questions {
            let question = &kept.question;
            let is_to_look_at = question.is_open()
                && question.session.as_ref() == Some(session)
                && !question.document_changed
                && !kept.path.is_empty();
            if !is_to_look_at {
                continue;
            }
            let now =
                std::fs::read(&kept.path).map(|bytes| cleaned(&String::from_utf8_lossy(&bytes)));
            if now.is_ok_and(|now| now == kept.document) {
                continue;
            }
            changed.push((question.id, question.document.clone()));
            kept.question.document_changed = true;
        }
        if changed.is_empty() {
            return None;
        }
        self.changed = true;
        self.write();
        let program = std::env::current_exe().map_or_else(
            |_| "gypaete".to_owned(),
            |path| gypaete_agents::shell_word(&path.to_string_lossy()),
        );
        let which: Vec<String> = changed
            .iter()
            .map(|(id, name)| format!("question {id} ({name})"))
            .collect();
        Some(format!(
            "Gypaete: the file you gave with {} changed since you asked, or is gone. The user \
             would read the text it had then, and decide on it. Unless it changed only in form, \
             ask again with `{program} ask --replaces <number> --read <file> \"<title>\"`, or \
             take the question back with `{program} ask --withdraw <number> \"<why>\"`. Then end \
             your turn.",
            which.join(" and ")
        ))
    }

    /// Takes in what the user answers, for the agent of `to` to be given it;
    /// `None` when they pass it on by themselves. One that was given already
    /// is given again.
    pub(crate) fn answer(
        &mut self,
        request: Request,
        id: u64,
        answers: Vec<QueryAnswer>,
        to: Option<&SessionInfo>,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let question = &self.get(id)?.question;
        if question.step.is_over() {
            return Err(over(question));
        }
        if let Some(to) = to {
            if question.session.as_ref() != Some(&to.id) && question.repository != to.repository {
                return Err(ErrorReply::new(
                    ErrorCode::Invalid,
                    format!("session {} is not in the repository it is about", to.id),
                ));
            }
            if !can_be_handed_one(to) {
                return Err(ErrorReply::new(
                    ErrorCode::Failed,
                    format!(
                        "session {} has no agent that can be given an answer: copy it instead",
                        to.id
                    ),
                ));
            }
        }
        let answers = checked_answers(&question.queries, answers)?;
        let to = to.map(|to| to.id.clone());
        self.change(request, id, now, |question| {
            question.step = match to {
                Some(_) => QuestionStep::Held(String::new()),
                None => QuestionStep::ByHand,
            };
            question.answers = answers;
            question.to = to;
        });
        Ok(())
    }

    /// Takes in what the user answered in the terminal of the session that
    /// asked, as its agent says it.
    pub(crate) fn answered_in_terminal(
        &mut self,
        request: Request,
        session: &SessionId,
        id: u64,
        answer: &str,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let question = &self.get(id)?.question;
        if question.session.as_ref() != Some(session) {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!("question {id} was not asked from this session"),
            ));
        }
        if question.step.is_over() {
            return Err(over(question));
        }
        let answer = checked_text("the answer", answer, NOTE_BYTES)?;
        if answer.is_empty() {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                "say what the user decided: it is what is kept of it",
            ));
        }
        self.change(request, id, now, |question| {
            question.step = QuestionStep::InTerminal(answer);
        });
        Ok(())
    }

    pub(crate) fn change_step(
        &mut self,
        request: Request,
        id: u64,
        change: QuestionChange,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let question = &self.get(id)?.question;
        let step = match (change, &question.step) {
            (QuestionChange::TakeBack, QuestionStep::Held(_))
            | (QuestionChange::BringBack, QuestionStep::PutAway) => QuestionStep::Open,
            (QuestionChange::TakeBack, QuestionStep::Written) => {
                return Err(ErrorReply::new(
                    ErrorCode::Failed,
                    "its agent was given it already: tell it there",
                ));
            }
            (QuestionChange::PutAway, step) if !step.is_over() => QuestionStep::PutAway,
            (_, step) if step.is_over() => return Err(over(question)),
            // It is what was asked for already.
            _ => question.step.clone(),
        };
        self.change(request, id, now, |question| question.step = step);
        Ok(())
    }

    /// Takes in what the agent of `from` explains. `request` is answered once
    /// it is on disk.
    pub(crate) fn tell(
        &mut self,
        request: Request,
        from: &SessionInfo,
        tell: Tell,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let refused = |why: String| Err(ErrorReply::new(ErrorCode::Invalid, why));
        let title = in_one_line(&tell.title);
        if title.is_empty() || title.chars().count() > TITLE_CHARACTERS {
            return refused(format!(
                "the title is to say what it explains in one line, of {TITLE_CHARACTERS} \
                 characters at most"
            ));
        }
        let text = checked_text("the explanation", &tell.text, SHEET_BYTES)?;
        if text.is_empty() {
            return refused(
                "there is nothing to read: the text comes on the standard input".into(),
            );
        }
        let replaced: Vec<u64> = self
            .all
            .sheets
            .iter()
            .filter(|told| told.sheet.session.as_ref() == Some(&from.id))
            .filter(|told| told.sheet.title == title)
            .map(|told| told.sheet.id)
            .collect();
        let mut before = Before::default();
        for id in replaced {
            let index = self.all.sheets.iter().position(|told| told.sheet.id == id);
            let gone = index.map(|index| self.all.sheets.remove(index));
            before.sheets.push((id, gone));
        }
        let id = self.next_id();
        before.sheets.push((id, None));
        self.all.sheets.push(Told {
            sheet: Sheet {
                id,
                session: Some(from.id.clone()),
                repository: from.repository.clone(),
                worktree: from.worktree.clone(),
                agent: from.agent.clone(),
                title,
                told_unix_ms: now,
                seen_unix_ms: None,
            },
            text,
        });
        self.promise(request, ServerReply::Number(id), before);
        Ok(())
    }

    /// Takes note that the user had these sheets on the screen. Those that
    /// are gone are no matter.
    pub(crate) fn seen(&mut self, request: Request, ids: &[u64], now: u64) {
        let mut before = Before::default();
        for told in &mut self.all.sheets {
            if ids.contains(&told.sheet.id) && told.sheet.seen_unix_ms.is_none() {
                before.sheets.push((told.sheet.id, Some(told.clone())));
                told.sheet.seen_unix_ms = Some(now);
            }
        }
        self.promise(request, ServerReply::Ok, before);
    }

    /// The text of what goes with a question, or of a sheet.
    pub(crate) fn document(&self, id: u64) -> Result<Document, ErrorReply> {
        if let Some(told) = self.all.sheets.iter().find(|told| told.sheet.id == id) {
            return Ok(Document {
                name: told.sheet.title.clone(),
                text: told.text.clone(),
                path: String::new(),
            });
        }
        let kept = self.get(id)?;
        if kept.question.document.is_empty() {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                format!("there is nothing to read with question {id}"),
            ));
        }
        Ok(Document {
            name: kept.question.document.clone(),
            text: kept.document.clone(),
            path: String::new(),
        })
    }

    /// Writes a point down: from the session `from`, or by the user, about
    /// `repository`.
    pub(crate) fn follow(
        &mut self,
        request: Request,
        from: Option<&SessionInfo>,
        repository: &str,
        text: &str,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let text = cleaned(text);
        if text.is_empty() || text.chars().count() > FOLLOWED_CHARACTERS {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!(
                    "what is to be followed is to be said, in {FOLLOWED_CHARACTERS} characters \
                     at most"
                ),
            ));
        }
        let repository = from.map_or(repository, |from| &from.repository);
        let mut there = self
            .all
            .follow_ups
            .iter()
            .filter(|one| one.repository == repository && one.done_unix_ms.is_none());
        if there.clone().any(|one| one.text == text) {
            // Said twice, it is there once.
            self.promise(request, ServerReply::Ok, Before::default());
            return Ok(());
        }
        if there.nth(FOLLOWED_AT_MOST - 1).is_some() {
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                format!("{FOLLOWED_AT_MOST} points are followed there already"),
            ));
        }
        let follow_up = FollowUp {
            id: self.next_id(),
            repository: repository.to_owned(),
            worktree: from.map(|from| from.worktree.clone()).unwrap_or_default(),
            session: from.map(|from| from.id.clone()),
            text,
            created_unix_ms: now,
            done_unix_ms: None,
        };
        let before = Before {
            follow_ups: vec![(follow_up.id, None)],
            ..Before::default()
        };
        self.all.follow_ups.push(follow_up);
        self.promise(request, ServerReply::Ok, before);
        Ok(())
    }

    pub(crate) fn tick(
        &mut self,
        request: Request,
        id: u64,
        done: bool,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let Some(one) = self.all.follow_ups.iter_mut().find(|one| one.id == id) else {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                format!("there is no point {id}"),
            ));
        };
        let before = Before {
            follow_ups: vec![(id, Some(one.clone()))],
            ..Before::default()
        };
        // Ticked twice, it was done the first time.
        one.done_unix_ms = done.then(|| one.done_unix_ms.unwrap_or(now));
        self.promise(request, ServerReply::Ok, before);
        Ok(())
    }

    // ---------------------------------------------------------- Messages

    /// Whether an answer waits to be written to an agent.
    pub(crate) fn has_held(&self) -> bool {
        self.all.questions.iter().any(is_held) || self.has_held_decisions()
    }

    /// Has `messages` hold the answers that wait to be written, and no
    /// other: those of which whoever answered is told that they are taken in
    /// once they are on disk are held from then on. Returns what is to be read
    /// before some of the others are: see [`Self::read_again`].
    pub(crate) fn settle(
        &mut self,
        sessions: &[SessionInfo],
        messages: &mut Messages,
    ) -> Vec<ToRead> {
        let to_hold: Vec<(&SessionId, &Question)> = self
            .all
            .questions
            .iter()
            .filter(|kept| is_held(kept) && !self.is_promised(kept.question.id))
            .filter_map(|kept| {
                let to = kept.question.to.as_ref()?;
                let session = sessions.iter().find(|session| session.id == *to)?;
                can_be_handed_one(session).then_some((to, &kept.question))
            })
            .collect();
        messages.retain_answers(|session, id| {
            to_hold
                .iter()
                .any(|(to, question)| *to == session && question.id == id)
        });
        for (to, question) in to_hold {
            let topic = Topic::Answer(question.id);
            if !messages.holds(to, topic) {
                let is_its_own = question.session.as_ref() == Some(to);
                let (words, besides) = Agent::answered(question, is_its_own);
                messages.post_with(to, topic, &words, &besides);
            }
        }
        self.settle_decisions(sessions, messages)
    }

    /// Takes note of why each answer that is not written is not. Returns
    /// whether something else is to be told.
    pub(crate) fn describe(&mut self, sessions: &[SessionInfo], messages: &Messages) -> bool {
        let mut changed = self.describe_decisions(sessions, messages);
        for kept in self.all.questions.iter_mut().filter(|kept| is_held(kept)) {
            let question = &mut kept.question;
            let Some(to) = &question.to else {
                continue;
            };
            let session = sessions.iter().find(|session| session.id == *to);
            let why = match session {
                None => "its session is closed",
                Some(session) if !can_be_handed_one(session) => "its agent has ended",
                Some(_) => {
                    let held = messages.why_held(to, Topic::Answer(question.id), session);
                    // Nothing holds it when another one comes first: it is
                    // next.
                    let Some(held) = held else {
                        continue;
                    };
                    held.in_words()
                }
            };
            if question.step != QuestionStep::Held(why.to_owned()) {
                question.step = QuestionStep::Held(why.to_owned());
                changed = true;
            }
        }
        changed
    }

    /// The answer to a question was written in the terminal of its agent.
    pub(crate) fn written(&mut self, id: u64, now: u64) {
        self.move_on(now, |question| {
            (question.id == id).then_some(QuestionStep::Written)
        });
    }

    /// The agent of a session began a turn: it has what was written to it.
    /// Returns whether something else is to be told.
    pub(crate) fn begun(&mut self, session: &SessionId, now: u64) -> bool {
        let decided = self.decisions_begun(session, now);
        self.move_on(now, |question| {
            let is_it =
                question.step == QuestionStep::Written && question.to.as_ref() == Some(session);
            is_it.then_some(QuestionStep::Taken)
        }) || decided
    }

    /// Changes the step of the questions that `next` gives one, which nobody
    /// waits for. Returns whether there was any.
    fn move_on(&mut self, now: u64, next: impl Fn(&Question) -> Option<QuestionStep>) -> bool {
        let mut moved = false;
        for kept in &mut self.all.questions {
            if let Some(step) = next(&kept.question) {
                kept.question.let_go = false;
                kept.question.step = step;
                kept.question.step_unix_ms = now;
                moved = true;
            }
        }
        if moved {
            self.changed = true;
            self.write();
        }
        moved
    }

    // ------------------------------------------------------------ Keeping

    fn next_id(&mut self) -> u64 {
        let id = self.all.next;
        self.all.next += 1;
        id
    }

    fn get(&self, id: u64) -> Result<&Kept, ErrorReply> {
        let mut all = self.all.questions.iter();
        all.find(|kept| kept.question.id == id).ok_or_else(|| {
            ErrorReply::new(ErrorCode::NotFound, format!("there is no question {id}"))
        })
    }

    /// Changes a question that is there, for whoever asked.
    fn change(&mut self, request: Request, id: u64, now: u64, change: impl FnOnce(&mut Question)) {
        let mut before = Before::default();
        if let Some(kept) = self
            .all
            .questions
            .iter_mut()
            .find(|kept| kept.question.id == id)
        {
            before.questions.push((id, Some(kept.clone())));
            change(&mut kept.question);
            kept.question.let_go = false;
            kept.question.step_unix_ms = now;
        }
        self.promise(request, ServerReply::Ok, before);
    }

    /// Whether whoever changed a question was not answered yet.
    fn is_promised(&self, id: u64) -> bool {
        self.writing
            .iter()
            .flatten()
            .chain(&self.promised)
            .flat_map(|promise| &promise.before.questions)
            .any(|(changed, _)| *changed == id)
    }

    /// Answers a request once what it changed is on disk.
    fn promise(&mut self, request: Request, reply: ServerReply, before: Before) {
        self.promised.push(Promise {
            request,
            reply,
            before,
        });
        self.write();
    }

    /// Has everything written as it is now, once what is being written is.
    fn write(&mut self) {
        if self.writing.is_some() || (self.promised.is_empty() && !self.changed) {
            return;
        }
        self.forget_the_oldest();
        // Without a thread to write, it is told as any other failure is.
        if let Some(writer) = &self.writer {
            let _ = writer.to_write.send(self.all.clone());
        }
        self.changed = false;
        self.writing = Some(std::mem::take(&mut self.promised));
    }

    /// What came of the last writing, if it is over: the requests to answer.
    /// When it failed, everything is again as it was before them.
    pub(crate) fn take_written(&mut self) -> Vec<(Request, ServerReply)> {
        if self.writing.is_none() {
            return Vec::new();
        }
        let written = match self.writer.as_ref().map(|writer| writer.written.try_recv()) {
            Some(Ok(written)) => written,
            Some(Err(mpsc::TryRecvError::Empty)) => return Vec::new(),
            None | Some(Err(mpsc::TryRecvError::Disconnected)) => {
                Err(io::Error::other("nothing writes it any more"))
            }
        };
        let mut promises = self.writing.take().unwrap_or_default();
        let Err(error) = written else {
            self.write();
            return promises
                .into_iter()
                .map(|promise| (promise.request, promise.reply))
                .collect();
        };
        log::warn!("cannot write what is asked of the user: {error}");
        // What came since was made on top of it.
        promises.append(&mut self.promised);
        for promise in promises.iter_mut().rev() {
            self.undo(std::mem::take(&mut promise.before));
        }
        // Tried again with the next change.
        self.changed = true;
        let why = ErrorReply::new(
            ErrorCode::Failed,
            format!("it could not be written to disk, and is not kept: {error}"),
        );
        promises
            .into_iter()
            .map(|promise| (promise.request, ServerReply::Error(why.clone())))
            .collect()
    }

    fn undo(&mut self, before: Before) {
        for (id, kept) in before.questions {
            self.all.questions.retain(|known| known.question.id != id);
            self.all.questions.extend(kept);
        }
        for (id, kept) in before.follow_ups {
            self.all.follow_ups.retain(|known| known.id != id);
            self.all.follow_ups.extend(kept);
        }
        for (id, told) in before.sheets {
            self.all.sheets.retain(|known| known.sheet.id != id);
            self.all.sheets.extend(told);
        }
        for (id, one) in before.decided {
            self.all.decided.retain(|known| known.answer.id != id);
            self.all.decided.extend(one);
        }
        self.all.decided.sort_by_key(|one| one.answer.id);
        self.all.questions.sort_by_key(|kept| kept.question.id);
        self.all.follow_ups.sort_by_key(|one| one.id);
        self.all.sheets.sort_by_key(|told| told.sheet.id);
    }

    /// Of what is over, only the last of each repository is kept, and so of
    /// the sheets.
    fn forget_the_oldest(&mut self) {
        let All {
            questions,
            follow_ups,
            sheets,
            decided,
            ..
        } = &mut self.all;
        let gone = decided::forgotten(decided);
        decided.retain(|one| !gone.contains(&one.answer.id));
        let told = sheets.iter().map(|told| {
            let sheet = &told.sheet;
            (sheet.repository.as_str(), sheet.told_unix_ms, sheet.id)
        });
        let gone = oldest(told.collect());
        sheets.retain(|told| !gone.contains(&told.sheet.id));
        let over = questions.iter().filter_map(|kept| {
            let Question {
                id,
                repository,
                step,
                step_unix_ms,
                ..
            } = &kept.question;
            step.is_over()
                .then_some((repository.as_str(), *step_unix_ms, *id))
        });
        let gone = oldest(over.collect());
        questions.retain(|kept| !gone.contains(&kept.question.id));
        let done = follow_ups
            .iter()
            .filter_map(|one| Some((one.repository.as_str(), one.done_unix_ms?, one.id)));
        let gone = oldest(done.collect());
        follow_ups.retain(|one| !gone.contains(&one.id));
    }
}

/// Of things that are over, each with its repository, when and its
/// identifier: those that are not among the last ones of their repository.
fn oldest(over: Vec<(&str, u64, u64)>) -> Vec<u64> {
    oldest_of(over, KEPT)
}

/// The same, when `kept` of each repository are.
fn oldest_of(mut over: Vec<(&str, u64, u64)>, kept: usize) -> Vec<u64> {
    over.sort_unstable();
    let mut gone = Vec::new();
    for of_one in over.chunk_by(|one, next| one.0 == next.0) {
        let too_many = of_one.len().saturating_sub(kept);
        gone.extend(of_one[..too_many].iter().map(|(_, _, id)| *id));
    }
    gone
}

fn is_held(kept: &Kept) -> bool {
    matches!(kept.question.step, QuestionStep::Held(_))
}

fn over(question: &Question) -> ErrorReply {
    let id = question.id;
    let why = match question.step {
        QuestionStep::PutAway => format!("the user put question {id} away without an answer"),
        QuestionStep::Withdrawn(_) => format!("question {id} was taken back"),
        QuestionStep::Replaced(by) => format!("question {id} was replaced by question {by}"),
        _ => format!("question {id} was answered already"),
    };
    ErrorReply::new(ErrorCode::Failed, why)
}

// ------------------------------------------------------------------ Checks

/// Text without what a terminal or a window would take for something else.
fn cleaned(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect();
    text.trim().to_owned()
}

fn in_one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    cleaned(&words.join(" "))
}

fn checked_text(what: &str, text: &str, bytes: usize) -> Result<String, ErrorReply> {
    let text = cleaned(text);
    if text.len() > bytes {
        return Err(ErrorReply::new(
            ErrorCode::Invalid,
            format!("{what} is longer than {} KiB", bytes >> 10),
        ));
    }
    Ok(text)
}

/// What an agent asks, as it can be shown, or what is wrong with it for that
/// agent to read.
fn checked_ask(ask: Ask) -> Result<Ask, ErrorReply> {
    let refused = |why: String| Err(ErrorReply::new(ErrorCode::Invalid, why));
    let title = in_one_line(&ask.title);
    if title.is_empty() || title.chars().count() > TITLE_CHARACTERS {
        return refused(format!(
            "the title is to say what it is about in one line, of {TITLE_CHARACTERS} characters \
             at most"
        ));
    }
    if ask.queries.is_empty() || ask.queries.len() > QUERIES_AT_MOST {
        return refused(format!(
            "one to {QUERIES_AT_MOST} questions are asked together, not {}",
            ask.queries.len()
        ));
    }
    let context = checked_text("the context", &ask.context, CONTEXT_BYTES)?;
    let is_alone = ask.queries.len() == 1;
    let mut queries = Vec::new();
    for (query, number) in ask.queries.into_iter().zip(1..) {
        let text = in_one_line(&query.text);
        if text.is_empty() && !is_alone {
            return refused(format!("question {number} asks nothing"));
        }
        let why = cleaned(&query.why);
        for (what, text, characters) in [
            ("the question", &text, TEXT_CHARACTERS),
            ("why it is asked", &why, WHY_CHARACTERS),
        ] {
            if text.chars().count() > characters {
                return refused(format!(
                    "in question {number}, {what} is longer than {characters} characters: the \
                     context is where to explain"
                ));
            }
        }
        let choices: Vec<String> = query.choices.iter().map(|one| in_one_line(one)).collect();
        if !CHOICES.contains(&choices.len()) {
            return refused(format!(
                "question {number} has {} choices, not {} to {}: the user can always answer in \
                 their own words",
                choices.len(),
                CHOICES.start(),
                CHOICES.end()
            ));
        }
        for choice in &choices {
            if choice.is_empty() || choice.chars().count() > CHOICE_CHARACTERS {
                return refused(format!(
                    "a choice of question {number} is empty or longer than {CHOICE_CHARACTERS} \
                     characters"
                ));
            }
        }
        queries.push(Query {
            recommended: query.recommended.filter(|index| *index < choices.len()),
            text,
            why,
            choices,
        });
    }
    let document = match ask.document {
        None => None,
        Some(document) => {
            let name = in_one_line(&document.name);
            let text = checked_text("the document", &document.text, DOCUMENT_BYTES)?;
            if name.is_empty() || text.is_empty() {
                return refused("there is nothing in the document to read".to_owned());
            }
            Some(Document {
                name,
                text,
                path: document.path,
            })
        }
    };
    Ok(Ask {
        title,
        context,
        queries,
        document,
        replaces: ask.replaces,
    })
}

/// What the user answers to these questions: something to each.
fn checked_answers(
    queries: &[Query],
    answers: Vec<QueryAnswer>,
) -> Result<Vec<QueryAnswer>, ErrorReply> {
    let answers: Vec<QueryAnswer> = answers
        .into_iter()
        .map(|answer| {
            Ok(QueryAnswer {
                choice: answer.choice,
                note: checked_text("the note", &answer.note, NOTE_BYTES)?,
            })
        })
        .collect::<Result<_, ErrorReply>>()?;
    let fits = answers.len() == queries.len()
        && answers.iter().zip(queries).all(|(answer, query)| {
            !answer.is_empty()
                && answer
                    .choice
                    .is_none_or(|choice| choice < query.choices.len())
        });
    if fits {
        Ok(answers)
    } else {
        Err(ErrorReply::new(
            ErrorCode::Invalid,
            "each question is to be answered, with one of its choices or in other words",
        ))
    }
}

// ---------------------------------------------------------------- The file

/// Starts the thread that writes. What came of each writing is there to be
/// taken before `events` is told of it, and it is no harm when `events` is
/// full: whoever reads them looks after each.
fn writer(directory: PathBuf, events: SyncSender<Event>) -> io::Result<Writer> {
    let (to_write, lists) = mpsc::channel::<All>();
    let (done, written) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("gypaete-questions".to_owned())
        .spawn(move || {
            while let Ok(all) = lists.recv() {
                let result = crate::files::write(&directory, FILE_NAME, &render(&all));
                let _ = done.send(result);
                let _ = events.try_send(Event::QuestionsWritten);
            }
        })?;
    Ok(Writer {
        to_write,
        written,
        thread,
    })
}

fn render(all: &All) -> String {
    let name = |session: &Option<SessionId>| {
        session
            .as_ref()
            .map_or_else(String::new, ToString::to_string)
    };
    let questions: Vec<Value> = all
        .questions
        .iter()
        .map(|kept| {
            let question = &kept.question;
            let queries: Vec<Value> = question
                .queries
                .iter()
                .map(|query| {
                    json!({
                        "text": query.text,
                        "why": query.why,
                        "choices": query.choices,
                        "recommended": query.recommended,
                    })
                })
                .collect();
            let answers: Vec<Value> = question
                .answers
                .iter()
                .map(|answer| json!({ "choice": answer.choice, "note": answer.note }))
                .collect();
            let (step, words) = step_to_text(&question.step);
            json!({
                "id": question.id,
                "session": name(&question.session),
                "to": name(&question.to),
                "repository": question.repository,
                "worktree": question.worktree,
                "agent": question.agent,
                "title": question.title,
                "context": question.context,
                "queries": queries,
                "document": question.document,
                "document_text": kept.document,
                "document_path": kept.path,
                "replaced_by": match question.step {
                    QuestionStep::Replaced(by) => Some(by),
                    _ => None,
                },
                "replaces": question.replaces,
                "document_changed": question.document_changed,
                "let_go": question.let_go,
                "answers": answers,
                "step": step,
                "words": words,
                "asked_unix_ms": question.asked_unix_ms,
                "step_unix_ms": question.step_unix_ms,
            })
        })
        .collect();
    let follow_ups: Vec<Value> = all
        .follow_ups
        .iter()
        .map(|one| {
            json!({
                "id": one.id,
                "repository": one.repository,
                "worktree": one.worktree,
                "session": name(&one.session),
                "text": one.text,
                "created_unix_ms": one.created_unix_ms,
                "done_unix_ms": one.done_unix_ms,
            })
        })
        .collect();
    let sheets: Vec<Value> = all
        .sheets
        .iter()
        .map(|told| {
            let sheet = &told.sheet;
            json!({
                "id": sheet.id,
                "session": name(&sheet.session),
                "repository": sheet.repository,
                "worktree": sheet.worktree,
                "agent": sheet.agent,
                "title": sheet.title,
                "text": told.text,
                "told_unix_ms": sheet.told_unix_ms,
                "seen_unix_ms": sheet.seen_unix_ms,
            })
        })
        .collect();
    let mut text = format!(
        "{:#}",
        json!({
            "version": FILE_VERSION,
            "next": all.next,
            "questions": questions,
            "follow_ups": follow_ups,
            "sheets": sheets,
            "decided": all.decided.iter().map(decided::to_json).collect::<Vec<_>>(),
        })
    );
    text.push('\n');
    text
}

/// How a step is called in the file. Why an answer is held is of the
/// moment, and is not kept.
fn step_to_text(step: &QuestionStep) -> (&'static str, &str) {
    match step {
        QuestionStep::Unknown | QuestionStep::Open => ("open", ""),
        QuestionStep::Held(_) => ("answered", ""),
        QuestionStep::Written => ("written", ""),
        QuestionStep::Taken => ("taken", ""),
        QuestionStep::InTerminal(answer) => ("in_terminal", answer),
        QuestionStep::ByHand => ("by_hand", ""),
        QuestionStep::PutAway => ("put_away", ""),
        QuestionStep::Withdrawn(why) => ("withdrawn", why),
        QuestionStep::Replaced(_) => ("replaced", ""),
    }
}

fn step_from_text(step: &str, words: String, by: Option<u64>) -> Result<QuestionStep, String> {
    Ok(match step {
        "open" => QuestionStep::Open,
        "answered" => QuestionStep::Held(String::new()),
        "written" => QuestionStep::Written,
        "taken" => QuestionStep::Taken,
        "in_terminal" => QuestionStep::InTerminal(words),
        "by_hand" => QuestionStep::ByHand,
        "put_away" => QuestionStep::PutAway,
        "withdrawn" => QuestionStep::Withdrawn(words),
        "replaced" => QuestionStep::Replaced(by.ok_or("a question in it was replaced by nothing")?),
        _ => return Err(format!("a question in it is at an unknown step, {step:?}")),
    })
}

/// The entries of a list of the file. One that cannot be read, as when a
/// later version wrote it, is left out: the others are the user's still.
fn readable<'a, T>(
    entries: impl IntoIterator<Item = &'a Value>,
    read: impl Fn(&Value) -> Result<T, String>,
) -> Vec<T> {
    let read = entries.into_iter().map(read);
    read.filter_map(|entry| {
        entry
            .inspect_err(|why| log::warn!("{FILE_NAME}: {why}, which is left out"))
            .ok()
    })
    .collect()
}

fn parse(text: &str) -> Result<All, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    records::check_version(&value, FILE_VERSION)?;
    let list = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("it holds no {key}"))
    };
    let asked = list("questions")?;
    let points = list("follow_ups")?;
    // A file from before there were sheets has none, nor are there answers to
    // what is written in one from before those.
    let optional = |key: &str| value.get(key).and_then(Value::as_array);
    let told = optional("sheets").map_or(&[][..], Vec::as_slice);
    let answered = optional("decided").map_or(&[][..], Vec::as_slice);
    // Whatever the file says, no number is given twice, nor is that of an
    // entry that is left out.
    let entries = asked.iter().chain(points).chain(told).chain(answered);
    let highest = entries.filter_map(|entry| number(entry, "id")).max();
    let highest = highest.unwrap_or(0);

    let questions = readable(asked, question_from_json);
    let follow_ups = readable(points, |entry| {
        Ok(FollowUp {
            id: number(entry, "id").ok_or("a point in it has no number")?,
            repository: string(entry, "repository"),
            worktree: string(entry, "worktree"),
            session: session(entry, "session"),
            text: string(entry, "text"),
            created_unix_ms: number(entry, "created_unix_ms").unwrap_or(0),
            done_unix_ms: number(entry, "done_unix_ms"),
        })
    });
    let sheets = readable(told, |entry| {
        Ok(Told {
            sheet: Sheet {
                id: number(entry, "id").ok_or("a sheet in it has no number")?,
                session: Some(session(entry, "session").ok_or("a sheet in it is nobody's")?),
                repository: string(entry, "repository"),
                worktree: string(entry, "worktree"),
                agent: string(entry, "agent"),
                title: string(entry, "title"),
                told_unix_ms: number(entry, "told_unix_ms").unwrap_or(0),
                seen_unix_ms: number(entry, "seen_unix_ms"),
            },
            text: string(entry, "text"),
        })
    });
    let decided = readable(answered, decided::from_json);
    Ok(All {
        next: number(&value, "next").unwrap_or(1).max(highest + 1),
        questions,
        follow_ups,
        sheets,
        decided,
    })
}

fn string(entry: &Value, key: &str) -> String {
    let text = entry.get(key).and_then(Value::as_str);
    text.unwrap_or_default().to_owned()
}

fn number(entry: &Value, key: &str) -> Option<u64> {
    entry.get(key).and_then(Value::as_u64)
}

fn session(entry: &Value, key: &str) -> Option<SessionId> {
    let name = string(entry, key);
    (!name.is_empty()).then(|| SessionId::new(name))
}

fn question_from_json(entry: &Value) -> Result<Kept, String> {
    let items = |key: &str| {
        let items = entry.get(key).and_then(Value::as_array);
        items.map(Vec::as_slice).unwrap_or_default()
    };
    let index =
        |entry: &Value, key: &str| number(entry, key).and_then(|index| usize::try_from(index).ok());
    let queries: Vec<Query> = items("queries")
        .iter()
        .map(|query| {
            let choices: Vec<String> = query
                .get("choices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            Query {
                text: string(query, "text"),
                why: string(query, "why"),
                recommended: index(query, "recommended").filter(|index| *index < choices.len()),
                choices,
            }
        })
        .collect();
    let answers = items("answers")
        .iter()
        .map(|answer| QueryAnswer {
            choice: index(answer, "choice"),
            note: string(answer, "note"),
        })
        .collect();
    Ok(Kept {
        question: Question {
            id: number(entry, "id").ok_or("a question in it has no number")?,
            session: Some(session(entry, "session").ok_or("a question in it was asked by nobody")?),
            to: session(entry, "to"),
            repository: string(entry, "repository"),
            worktree: string(entry, "worktree"),
            agent: string(entry, "agent"),
            title: string(entry, "title"),
            context: string(entry, "context"),
            queries,
            document: string(entry, "document"),
            answers,
            step: step_from_text(
                &string(entry, "step"),
                string(entry, "words"),
                number(entry, "replaced_by"),
            )?,
            asked_unix_ms: number(entry, "asked_unix_ms").unwrap_or(0),
            step_unix_ms: number(entry, "step_unix_ms").unwrap_or(0),
            replaces: number(entry, "replaces"),
            document_changed: entry
                .get("document_changed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            let_go: entry["let_go"].as_bool().unwrap_or(false),
        },
        document: string(entry, "document_text"),
        path: string(entry, "document_path"),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use gypaete_proto::Status;
    use gypaete_term::GridSize;

    use super::*;

    /// What is kept, in a directory of the test.
    pub(super) struct Bench {
        directory: PathBuf,
        pub(super) questions: Option<Questions>,
        written: Receiver<Event>,
        pub(super) messages: Messages,
        now: u64,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.questions = None;
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    pub(super) const REQUEST: Request = Request { client: 1, id: 1 };

    impl Bench {
        pub(super) fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("gyp-q-{}-{number}", std::process::id());
            let mut bench = Self {
                directory: std::env::temp_dir().join(name),
                questions: None,
                written: mpsc::sync_channel(1).1,
                messages: Messages::default(),
                now: 0,
            };
            bench.start_again();
            bench
        }

        /// As a daemon that is started again: nothing is known but what is on
        /// disk.
        pub(super) fn start_again(&mut self) {
            self.questions = None;
            let (events, written) = mpsc::sync_channel(8);
            let runtime = Path::new("/run/gypaete");
            self.questions = Some(Questions::open(&self.directory, runtime, events));
            self.written = written;
            self.messages = Messages::default();
        }

        fn file(&self) -> PathBuf {
            records::directory(&self.directory, Path::new("/run/gypaete")).join(FILE_NAME)
        }

        pub(super) fn questions(&mut self) -> &mut Questions {
            self.questions.as_mut().expect("it is there")
        }

        /// Does something and waits for what is answered.
        pub(super) fn ask_for(
            &mut self,
            what: impl FnOnce(&mut Questions, u64) -> Result<(), ErrorReply>,
        ) -> Result<ServerReply, ErrorReply> {
            self.now += 1;
            let now = self.now;
            what(self.questions(), now)?;
            loop {
                let mut replies = self.questions().take_written();
                match replies.pop() {
                    Some((_, ServerReply::Error(error))) => return Err(error),
                    Some((_, reply)) => return Ok(reply),
                    None => drop(self.written.recv().expect("it is written")),
                }
            }
        }

        pub(super) fn ask(&mut self, from: &SessionInfo, title: &str) -> Result<u64, ErrorReply> {
            let asked = self.ask_for(|all, now| all.ask(REQUEST, from, ask(title), now));
            asked.map(|reply| match reply {
                ServerReply::Number(id) => id,
                other => panic!("not a number: {other:?}"),
            })
        }

        pub(super) fn answer(
            &mut self,
            id: u64,
            to: Option<&SessionInfo>,
        ) -> Result<ServerReply, ErrorReply> {
            self.ask_for(|all, now| all.answer(REQUEST, id, vec![choice(1)], to, now))
        }

        fn change(&mut self, id: u64, change: QuestionChange) -> Result<ServerReply, ErrorReply> {
            self.ask_for(|all, now| all.change_step(REQUEST, id, change, now))
        }

        fn step(&mut self, id: u64) -> QuestionStep {
            let questions = self.questions();
            questions
                .get(id)
                .expect("it is there")
                .question
                .step
                .clone()
        }

        /// Whether a message is held for the answer to a question.
        fn is_held(&mut self, id: u64, sessions: &[SessionInfo], to: &SessionInfo) -> bool {
            let questions = self.questions.as_mut().expect("it is there");
            questions.settle(sessions, &mut self.messages);
            questions.describe(sessions, &self.messages);
            self.messages.holds(&to.id, Topic::Answer(id))
        }
    }

    fn ask(title: &str) -> Ask {
        Ask {
            title: title.to_owned(),
            context: "Main moves alone.".to_owned(),
            queries: vec![Query {
                text: "One commit each?".to_owned(),
                why: String::new(),
                choices: vec!["Yes".to_owned(), "No".to_owned()],
                recommended: Some(0),
            }],
            document: None,
            replaces: None,
        }
    }

    fn choice(index: usize) -> QueryAnswer {
        QueryAnswer {
            choice: Some(index),
            note: String::new(),
        }
    }

    pub(super) fn session(id: &str, worktree: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: "claude".to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: 0,
            size: GridSize::new(30, 5),
            title: String::new(),
            exit: None,
            pid: 1,
            agent: "claude".to_owned(),
            status: Status::Working,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: "app".to_owned(),
            worktree: worktree.to_owned(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    #[test]
    fn a_question_is_there_until_it_is_answered_whatever_happens_to_the_daemon() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let sessions = [here.clone()];
        let id = bench.ask(&here, "Merge  together").expect("it is asked");
        assert_eq!(bench.step(id), QuestionStep::Open);
        assert!(!bench.is_held(id, &sessions, &here));

        bench.start_again();
        let list = bench.questions().list();
        assert_eq!(list.questions[0].title, "Merge together");
        assert_eq!(list.questions[0].queries[0].recommended, Some(0));
        assert_eq!(bench.step(id), QuestionStep::Open);

        // An answer that is not written is not lost either.
        bench.answer(id, Some(&here)).expect("it is answered");
        assert!(bench.is_held(id, &sessions, &here));
        let held = QuestionStep::Held("its agent is at work".to_owned());
        assert_eq!(bench.step(id), held);
        bench.start_again();
        assert!(bench.is_held(id, &sessions, &here));
        assert_eq!(bench.step(id), held);

        bench.questions().written(id, 7);
        assert_eq!(bench.step(id), QuestionStep::Written);
        assert!(!bench.is_held(id, &sessions, &here));
        assert!(!bench.questions().begun(&SessionId::new("2"), 8));
        assert!(bench.questions().begun(&here.id, 8));
        // Nobody waited for that, and it is on disk all the same.
        bench.start_again();
        assert_eq!(bench.step(id), QuestionStep::Taken);
        assert_eq!(bench.questions().list().questions[0].answers, [choice(1)]);
        assert!(bench.answer(id, Some(&here)).is_err());
        // Its number is not given again, and neither is that of a session.
        assert!(bench.ask(&here, "And then?").expect("it is asked") > id);
        assert_eq!(bench.questions().highest_session(), 1);
    }

    #[test]
    fn whoever_asks_is_told_when_nothing_can_be_written() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let sessions = [here.clone()];
        let id = bench.ask(&here, "Merge together").expect("it is asked");
        // What it is written to beside the file is in the way.
        let beside = bench.file().with_file_name("questions.json.new");
        std::fs::create_dir(&beside).expect("create a directory");
        let refusal = bench.answer(id, Some(&here)).expect_err("nothing is kept");
        assert!(refusal.message.contains("could not be written"));
        assert_eq!(bench.step(id), QuestionStep::Open);
        assert!(!bench.is_held(id, &sessions, &here));
        assert!(bench.ask(&here, "And then?").is_err());
        assert_eq!(bench.questions().list().questions.len(), 1);

        std::fs::remove_dir(&beside).expect("remove it");
        bench.answer(id, Some(&here)).expect("it is answered");
        assert!(bench.is_held(id, &sessions, &here));
    }

    #[test]
    fn an_answer_is_not_given_before_it_is_on_disk_and_can_be_taken_back() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let sessions = [here.clone()];
        let id = bench.ask(&here, "Merge together").expect("it is asked");
        let answered = |all: &mut Questions, messages: &mut Messages| {
            all.answer(REQUEST, id, vec![choice(0)], Some(&here), 5)?;
            all.settle(&sessions, messages);
            Ok(())
        };
        let mut messages = Messages::default();
        bench
            .ask_for(|all, _| answered(all, &mut messages))
            .expect("it is answered");
        assert!(!messages.holds(&here.id, Topic::Answer(id)));
        assert!(bench.is_held(id, &sessions, &here));

        bench
            .change(id, QuestionChange::TakeBack)
            .expect("it is taken back");
        assert!(!bench.is_held(id, &sessions, &here));
        // What was chosen is still there to be changed.
        assert_eq!(bench.questions().list().questions[0].answers, [choice(0)]);
        bench.answer(id, Some(&here)).expect("it is answered");
        bench.questions().written(id, 9);
        assert!(bench.change(id, QuestionChange::TakeBack).is_err());
        // It can be given again, as when its agent did not begin.
        bench.answer(id, Some(&here)).expect("it is given again");
        assert!(bench.is_held(id, &sessions, &here));
    }

    #[test]
    fn a_question_outlives_its_session_and_goes_to_another_agent() {
        let mut bench = Bench::new();
        let (here, there) = (session("1", "bones"), session("2", "scroll"));
        let id = bench.ask(&here, "Merge together").expect("it is asked");
        bench.answer(id, Some(&here)).expect("it is answered");
        let left = [there.clone()];
        assert!(!bench.is_held(id, &left, &here));
        let closed = QuestionStep::Held("its session is closed".to_owned());
        assert_eq!(bench.step(id), closed);

        bench.answer(id, Some(&there)).expect("it is given");
        assert!(bench.is_held(id, &left, &there));
        let elsewhere = SessionInfo {
            repository: "site".to_owned(),
            ..there.clone()
        };
        let deaf = SessionInfo {
            agent: "codex".to_owned(),
            ..there.clone()
        };
        assert!(bench.answer(id, Some(&elsewhere)).is_err());
        assert!(bench.answer(id, Some(&deaf)).is_err());
        // The user passes it on by themselves.
        bench.answer(id, None).expect("it is over");
        assert_eq!(bench.step(id), QuestionStep::ByHand);
        assert!(!bench.is_held(id, &left, &there));
    }

    #[test]
    fn a_question_is_put_away_or_answered_in_the_terminal() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let id = bench.ask(&here, "Merge together").expect("it is asked");
        bench.change(id, QuestionChange::PutAway).expect("put away");
        assert_eq!(bench.step(id), QuestionStep::PutAway);
        assert!(bench.answer(id, Some(&here)).is_err());
        bench.change(id, QuestionChange::BringBack).expect("back");
        assert_eq!(bench.step(id), QuestionStep::Open);

        let mut said = |session: &str, answer: &str| {
            let session = SessionId::new(session);
            bench.ask_for(|all, now| all.answered_in_terminal(REQUEST, &session, id, answer, now))
        };
        assert!(said("2", "Yes.").is_err());
        assert!(said("1", " ").is_err());
        said("1", "Yes.").expect("it is noted");
        assert!(said("1", "No.").is_err());
        bench.start_again();
        assert_eq!(bench.step(id), QuestionStep::InTerminal("Yes.".to_owned()));
        assert!(bench.change(id, QuestionChange::PutAway).is_err());
        assert!(bench.change(id + 1, QuestionChange::PutAway).is_err());
    }

    #[test]
    fn a_session_does_not_ask_too_much_and_replaces_what_it_asks_again() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let mut first = 0;
        for number in 0..OPEN_AT_MOST {
            let title = format!("Question {number}");
            let id = bench.ask(&here, &title).expect("it is asked");
            first = if number == 0 { id } else { first };
        }
        assert!(bench.ask(&here, "One more").is_err());
        let again = bench.ask(&here, "Question 0").expect("it replaces it");
        let all = bench.questions().list().questions;
        let open: Vec<&Question> = all.iter().filter(|question| question.is_open()).collect();
        assert_eq!(open.len(), OPEN_AT_MOST);
        assert_eq!(open.last().map(|question| question.id), Some(again));
        // What it replaced is kept, and says by what.
        assert_eq!(bench.step(first), QuestionStep::Replaced(again));
        assert_eq!(
            open.last().and_then(|question| question.replaces),
            Some(first)
        );
        let there = session("2", "scroll");
        bench.ask(&there, "One more").expect("it is another one");
    }

    #[test]
    fn an_agent_replaces_or_takes_back_only_what_it_asked_and_is_open() {
        let mut bench = Bench::new();
        let (here, there) = (session("1", "bones"), session("2", "scroll"));
        let first = bench.ask(&here, "Pair how").expect("it is asked");
        let replacing = |replaces: u64| Ask {
            replaces: Some(replaces),
            ..ask("Pair with a code")
        };
        let asked = |bench: &mut Bench, from: &SessionInfo, asked: Ask| {
            let reply = bench.ask_for(|all, now| all.ask(REQUEST, from, asked, now));
            reply.map(|reply| match reply {
                ServerReply::Number(id) => id,
                other => panic!("not a number: {other:?}"),
            })
        };
        // Not those of another session.
        let refusal = asked(&mut bench, &there, replacing(first)).expect_err("not its own");
        assert!(refusal.message.contains("not asked from this session"));
        let second = asked(&mut bench, &here, replacing(first)).expect("it replaces it");
        bench.start_again();
        assert_eq!(bench.step(first), QuestionStep::Replaced(second));
        let list = bench.questions().list();
        assert_eq!(list.questions[1].replaces, Some(first));
        assert!(!list.questions[0].is_open());
        // Nor what is over, nor what the user answered.
        assert!(asked(&mut bench, &here, replacing(first)).is_err());
        bench.answer(second, Some(&here)).expect("it is answered");
        let refusal = asked(&mut bench, &here, replacing(second)).expect_err("answered");
        assert!(refusal.message.contains("answered question"));

        let third = bench.ask(&here, "Which port").expect("it is asked");
        let mut withdraw = |session: &SessionInfo, id: u64, why: &str| {
            let session = session.id.clone();
            bench.ask_for(|all, now| all.withdraw(REQUEST, &session, id, why, now))
        };
        assert!(withdraw(&there, third, "Not needed.").is_err());
        assert!(withdraw(&here, third, " ").is_err());
        assert!(withdraw(&here, second, "Not needed.").is_err());
        withdraw(&here, third, "The user\nsaid it.").expect("it is taken back");
        assert!(withdraw(&here, third, "Again.").is_err());
        bench.start_again();
        let withdrawn = QuestionStep::Withdrawn("The user said it.".to_owned());
        assert_eq!(bench.step(third), withdrawn);
        // It was not the user's answer.
        assert!(
            bench
                .questions()
                .get(third)
                .expect("it is there")
                .question
                .answers
                .is_empty()
        );
        assert!(bench.answer(third, Some(&here)).is_err());
        assert!(bench.change(third, QuestionChange::BringBack).is_err());
    }

    #[test]
    fn its_agent_is_told_once_when_a_document_changed_in_its_turn() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        std::fs::create_dir_all(&bench.directory).expect("a directory");
        let path = bench.directory.join("0050.md");
        std::fs::write(&path, "# Pairing\n\nBy a code.\n").expect("write");
        let with_document = |title: &str| Ask {
            document: Some(Document {
                name: "0050.md".to_owned(),
                text: "# Pairing\n\nBy a code.\n".to_owned(),
                path: path.to_string_lossy().into_owned(),
            }),
            ..ask(title)
        };
        let reply = bench.ask_for(|all, now| all.ask(REQUEST, &here, with_document("Accept"), now));
        let Ok(ServerReply::Number(id)) = reply else {
            panic!("it is not asked: {reply:?}");
        };
        // Nothing changed: nothing is said, not even of another session.
        assert_eq!(bench.questions().at_turn_end(&here.id), None);
        std::fs::write(&path, "# Pairing\n\nBy a link.\n").expect("write");
        assert_eq!(bench.questions().at_turn_end(&SessionId::new("2")), None);
        let note = bench.questions().at_turn_end(&here.id).expect("it is told");
        assert!(note.contains(&format!("question {id} (0050.md)")), "{note}");
        assert!(note.contains("--replaces"));
        // Once.
        assert_eq!(bench.questions().at_turn_end(&here.id), None);
        // The text that was asked is kept, and the change too.
        while bench.questions().take_written().is_empty() && bench.questions().writing.is_some() {
            drop(bench.written.recv());
        }
        bench.start_again();
        let list = bench.questions().list();
        assert!(list.questions[0].document_changed);
        let document = bench.questions().document(id).expect("it is there");
        assert_eq!(document.text, "# Pairing\n\nBy a code.");
        // A file that is gone is no longer what was asked either.
        let again = bench.ask_for(|all, now| all.ask(REQUEST, &here, with_document("Again"), now));
        assert!(again.is_ok());
        std::fs::remove_file(&path).expect("remove");
        assert!(bench.questions().at_turn_end(&here.id).is_some());
    }

    #[test]
    fn what_is_wrong_with_a_question_is_said() {
        let refusal = |change: &dyn Fn(&mut Ask)| {
            let mut asked = ask("Merge together");
            change(&mut asked);
            checked_ask(asked).expect_err("it is refused").message
        };
        assert!(refusal(&|ask| ask.title = " ".to_owned()).contains("title"));
        assert!(refusal(&|ask| ask.title = "a".repeat(121)).contains("title"));
        assert!(refusal(&|ask| ask.queries.clear()).contains("not 0"));
        assert!(refusal(&|ask| ask.queries = vec![Query::default(); 5]).contains("not 5"));
        assert!(refusal(&|ask| ask.context = "a".repeat(20_000)).contains("context"));
        assert!(refusal(&|ask| ask.queries[0].choices.truncate(1)).contains("has 1 choices"));
        assert!(refusal(&|ask| ask.queries[0].choices[1].clear()).contains("empty"));
        assert!(refusal(&|ask| ask.queries[0].why = "a".repeat(1001)).contains("why"));
        let nothing = Some(Document::default());
        assert!(refusal(&|ask| ask.document.clone_from(&nothing)).contains("document"));
        // Of several, each has to say what it asks.
        let two = |ask: &mut Ask| {
            let mut second = ask.queries[0].clone();
            second.text.clear();
            ask.queries.push(second);
        };
        assert!(refusal(&two).contains("question 2"));

        let queries = ask("Merge together").queries;
        let checked = |answers| checked_answers(&queries, answers);
        assert!(checked(Vec::new()).is_err());
        assert!(checked(vec![QueryAnswer::default()]).is_err());
        assert!(checked(vec![choice(2)]).is_err());
        assert!(checked(vec![choice(1), choice(1)]).is_err());
        assert!(checked(vec![choice(1)]).is_ok());
    }

    #[test]
    fn points_are_followed_until_they_are_ticked() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let mut follow = |from: Option<&SessionInfo>, text: &str| {
            bench.ask_for(|all, now| all.follow(REQUEST, from, "app", text, now))
        };
        follow(Some(&here), "Try the icon").expect("it is noted");
        follow(None, "Push main\n").expect("it is noted");
        follow(None, "Push main").expect("it is there already");
        assert!(follow(None, " \n").is_err());
        bench.start_again();
        let points = bench.questions().list().follow_ups;
        let [icon, main] = &points[..] else {
            panic!("two are followed: {points:?}");
        };
        assert_eq!((&*icon.worktree, &*main.worktree), ("bones", ""));
        assert_eq!(main.text, "Push main");
        let mut tick = |done: bool| bench.ask_for(|all, now| all.tick(REQUEST, icon.id, done, now));
        tick(true).expect("it is done");
        tick(false).expect("it is not");
        tick(true).expect("it is done");
        assert!(
            bench
                .ask_for(|all, now| all.tick(REQUEST, 99, true, now))
                .is_err()
        );
        bench.start_again();
        let points = bench.questions().list().follow_ups;
        assert!(points[0].done_unix_ms.is_some());
        assert_eq!(points[1].done_unix_ms, None);
    }

    #[test]
    fn a_sheet_is_kept_read_and_replaced_by_one_with_its_title() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let tell = |bench: &mut Bench, title: &str, text: &str| {
            let told = Tell {
                title: title.to_owned(),
                text: text.to_owned(),
            };
            let reply = bench.ask_for(|all, now| all.tell(REQUEST, &here, told, now));
            reply.map(|reply| match reply {
                ServerReply::Number(id) => id,
                other => panic!("not a number: {other:?}"),
            })
        };
        let first = tell(
            &mut bench,
            "Why  it\ncompiles",
            "| a | b |\n|---|---|\n| 1 | 2 |",
        )
        .expect("it is told");
        let other = tell(&mut bench, "Another", "Text.").expect("it is told");
        bench.start_again();
        let sheets = bench.questions().list().sheets;
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].title, "Why it compiles");
        assert_eq!(sheets[0].seen_unix_ms, None);
        assert_eq!(sheets[0].worktree, "bones");
        let document = bench.questions().document(first).expect("it is there");
        assert_eq!(document.text, "| a | b |\n|---|---|\n| 1 | 2 |");
        // Nothing waits for it: no question is open.
        assert!(bench.questions().list().questions.is_empty());

        let seen = bench.ask_for(|all, now| {
            all.seen(REQUEST, &[other, 99], now);
            Ok(())
        });
        assert_eq!(seen, Ok(ServerReply::Ok));
        bench.start_again();
        let sheets = bench.questions().list().sheets;
        assert!(sheets[1].seen_unix_ms.is_some());

        // Told again, it is new.
        let again = tell(&mut bench, "Another", "Better.").expect("it is told");
        let sheets = bench.questions().list().sheets;
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[1].id, again);
        assert_eq!(sheets[1].seen_unix_ms, None);
        assert!(bench.questions().document(other).is_err());

        let refused = |reply: Result<u64, ErrorReply>| reply.expect_err("it is refused").message;
        assert!(refused(tell(&mut bench, "", "Text.")).contains("title"));
        assert!(refused(tell(&mut bench, "Empty", " \n")).contains("nothing to read"));
        let long = "a".repeat(SHEET_BYTES + 1);
        assert!(refused(tell(&mut bench, "Long", &long)).contains("64 KiB"));
    }

    #[test]
    fn only_the_last_ones_that_are_over_are_kept() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let first = bench.ask(&here, "Still open").expect("it is asked");
        let id = bench.ask(&here, "Merge together").expect("it is asked");
        bench.answer(id, None).expect("it is answered");
        let over = bench.questions().get(id).expect("it is there").clone();
        for _ in 0..KEPT + 3 {
            let mut another = over.clone();
            another.question.id = bench.questions().next_id();
            bench.questions().all.questions.push(another);
        }
        bench.ask(&here, "One more").expect("it is asked");
        let kept = bench.questions().list().questions;
        assert_eq!(kept.len(), KEPT + 2);
        assert_eq!(kept[0].id, first);
        assert_eq!(kept[1].id, id + 4);
    }

    #[test]
    fn a_file_that_cannot_be_used_is_put_aside() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let id = bench.ask(&here, "Merge together").expect("it is asked");
        bench.questions = None;
        let text = std::fs::read_to_string(bench.file()).expect("it is there");
        for unusable in ["{", r#"{"version":2}"#] {
            std::fs::write(bench.file(), unusable).expect("write");
            bench.start_again();
            assert_eq!(bench.questions().list(), QuestionList::default());
            let aside = bench.file().with_file_name("questions.json.unusable");
            let left = std::fs::read_to_string(&aside).expect("it is put aside");
            assert_eq!(left, unusable);
        }
        std::fs::write(bench.file(), &text).expect("write");
        bench.start_again();
        assert_eq!(bench.step(id), QuestionStep::Open);
    }

    #[test]
    fn an_entry_that_cannot_be_read_is_left_out_alone() {
        let mut bench = Bench::new();
        let here = session("1", "bones");
        let kept = bench.ask(&here, "Merge together").expect("it is asked");
        let left_out = bench.ask(&here, "Then what").expect("it is asked");
        bench.questions = None;
        let text = std::fs::read_to_string(bench.file()).expect("it is there");
        let mut file: Value = serde_json::from_str(&text).expect("it is JSON");
        let questions = file["questions"].as_array_mut().expect("a list");
        let last = questions.iter_mut().find(|one| one["id"] == left_out);
        last.expect("it is there")["step"] = json!("ajar");
        file["next"] = json!(1);
        file["decided"] = json!([{ "id": left_out + 5, "to": "1", "choice": "perhaps" }]);
        std::fs::write(bench.file(), file.to_string()).expect("write");
        bench.start_again();
        let list = bench.questions().list();
        let ids: Vec<u64> = list.questions.iter().map(|one| one.id).collect();
        assert_eq!((ids, list.decided.len()), (vec![kept], 0));
        // Its number is not given to another.
        assert_eq!(bench.questions().next_id(), left_out + 6);
    }
}
