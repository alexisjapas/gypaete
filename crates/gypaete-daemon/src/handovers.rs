//! The requests of the user that the agent of one session passes on to that
//! of another, which works on their subject already (ADR 0038).
//!
//! Nothing is written from here: [`Messages`] holds each until the agent it
//! is for can take it. This keeps what is to be told of each, on both sides:
//! where it comes from until the user is done with it, and where it goes
//! until it is written. It is kept on disk beside the records of the
//! sessions, written by a [`Keeper`] (ADR 0061): a daemon that starts holds
//! again what was not written.

use std::path::Path;

use gypaete_agents::Agent;
use gypaete_proto::{ErrorCode, ErrorReply, Handover, HandoverStep, SessionId, SessionInfo};
use serde_json::{Value, json};

use crate::files::Keeper;
use crate::messages::{Held, Messages, Topic};
use crate::proposals::{checked_message, checked_summary};
use crate::records::{check_version, read_or_put_aside};

const FILE_NAME: &str = "handovers.json";
const FILE_VERSION: u64 = 1;

/// How many requests of one session can wait to be written, and how many
/// that are over are still told of.
const AT_MOST: usize = 5;

/// How long one that is given in the middle of a turn can be. Claude Code
/// shows its model only the beginning of what a hook adds beyond 10,000
/// characters, as its documentation has it, and Gypaete adds its own words.
const AT_ONCE_CHARS: usize = 9_000;

pub(crate) struct Handovers {
    next: u64,
    all: Vec<Handover>,
    /// `None` for what is kept nowhere, in tests.
    file: Option<Keeper>,
}

impl std::fmt::Debug for Handovers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handovers")
            .field("next", &self.next)
            .field("all", &self.all)
            .finish_non_exhaustive()
    }
}

impl Handovers {
    /// `first` is the first identifier that is given, as for proposals.
    /// Nothing is kept.
    #[cfg(test)]
    pub(crate) fn new(first: u64) -> Self {
        Self {
            next: first.max(1),
            all: Vec::new(),
            file: None,
        }
    }

    /// Reads what is kept in `directory`, the one of the records of the
    /// sessions, and keeps there what changes. Identifiers go on from
    /// `first`, or from after the highest that is kept.
    pub(crate) fn open(directory: &Path, first: u64) -> Self {
        let (next, all) = read_or_put_aside(directory, FILE_NAME, parse).unwrap_or_default();
        Self {
            next: first.max(next).max(1),
            all,
            file: Some(Keeper::new(directory, FILE_NAME)),
        }
    }

    /// Takes up again what a daemon before this one held: what was for or
    /// from sessions that are not `known` any more is as when they are
    /// closed, and `messages` holds again what is still to be written.
    pub(crate) fn resume(&mut self, known: impl Fn(&SessionId) -> bool, messages: &mut Messages) {
        let mut gone: Vec<SessionId> = self
            .all
            .iter()
            .flat_map(|one| [&one.from, &one.to])
            .filter(|session| !known(session))
            .cloned()
            .collect();
        gone.sort_unstable();
        gone.dedup();
        for session in &gone {
            self.closed(session);
        }
        for one in self.all.iter().filter(|one| is_held(one)) {
            let (words, besides) = words_of(one);
            messages.post_with(&one.to, Topic::Handover(one.id), &words, &besides);
        }
    }

    fn write(&self) {
        if let Some(file) = &self.file {
            file.write(render(self.next, &self.all));
        }
    }

    /// Takes in what the agent of `from` passes on to that of `to`, for
    /// `messages` to write. What was passed on in the same words and is not
    /// written yet is replaced.
    pub(crate) fn add(
        &mut self,
        from: &SessionInfo,
        to: &SessionInfo,
        summary: &str,
        message: &str,
        at_once: bool,
        messages: &mut Messages,
    ) -> Result<(), ErrorReply> {
        let refused = |code, why: String| Err(ErrorReply::new(code, why));
        if from.id == to.id {
            return refused(
                ErrorCode::Invalid,
                "this is the session it is typed in: do it here, or propose it elsewhere"
                    .to_owned(),
            );
        }
        if from.repository.is_empty() || from.repository != to.repository {
            return refused(
                ErrorCode::Invalid,
                format!("session {} is not in the repository of this one", to.id),
            );
        }
        if !can_be_handed_one(to) {
            return refused(
                ErrorCode::Failed,
                format!(
                    "session {} has no agent that can be handed a request: only Claude Code can \
                     so far",
                    to.id
                ),
            );
        }
        let summary = checked_summary(summary)?;
        let message = checked_message(message)?;
        if at_once && summary.chars().count() + message.chars().count() > AT_ONCE_CHARS {
            return refused(
                ErrorCode::Invalid,
                format!(
                    "with --now a message has {AT_ONCE_CHARS} characters at most: say what it is \
                     to change, and where it can read the rest"
                ),
            );
        }
        let is_again = |known: &Handover| {
            is_held(known) && known.from == from.id && known.to == to.id && known.summary == summary
        };
        if let Some(index) = self.all.iter().position(is_again) {
            let before = self.all.remove(index);
            messages.withdraw(&before.to, Topic::Handover(before.id));
        }
        let of_this_one = |known: &&Handover| known.from == from.id;
        let held = self
            .all
            .iter()
            .filter(of_this_one)
            .filter(|one| is_held(one));
        if held.count() >= AT_MOST {
            return refused(
                ErrorCode::Failed,
                format!(
                    "{AT_MOST} requests from here still wait for the agents they are for: tell \
                     the user of this one instead"
                ),
            );
        }
        // Of those that are over, the oldest go: they are only told of.
        let is_over = |known: &Handover| known.from == from.id && !is_held(known);
        while self.all.iter().filter(|known| is_over(known)).count() >= AT_MOST {
            let oldest = self.all.iter().position(is_over);
            oldest.map(|index| self.all.remove(index));
        }

        let one = Handover {
            id: self.next,
            from: from.id.clone(),
            to: to.id.clone(),
            from_worktree: from.worktree.clone(),
            to_worktree: to.worktree.clone(),
            summary,
            message,
            at_once,
            step: HandoverStep::Held(String::new()),
        };
        let (words, besides) = words_of(&one);
        messages.post_with(&to.id, Topic::Handover(one.id), &words, &besides);
        self.all.push(one);
        self.next += 1;
        self.write();
        Ok(())
    }

    /// What is to be told of a session: what was passed on from there, and
    /// what it waits to be given, or was given in the middle of its work, which
    /// its terminal does not show.
    pub(crate) fn of(&self, session: &SessionId) -> Vec<Handover> {
        self.all
            .iter()
            .filter(|one| {
                one.from == *session
                    || (one.to == *session && (is_held(one) || is_given_at_once(one)))
            })
            .cloned()
            .collect()
    }

    /// What the agent of a session, which just ended a step of its work, is to
    /// be told before it goes on, if anything: what cannot wait for it to be at
    /// rest. It is written in no terminal, where a dialog could have opened.
    /// Returns the words, and its number.
    pub(crate) fn at_step(
        &self,
        session: &SessionId,
        messages: &mut Messages,
    ) -> Option<(String, u64)> {
        // The next one comes with the next step: their length is bounded.
        let mut all = self.all.iter();
        let one = all.find(|one| one.at_once && one.to == *session && is_held(one))?;
        messages.withdraw(session, Topic::Handover(one.id));
        let (words, besides) = words_of(one);
        Some((format!("Gypaete: {words}\n\n{besides}"), one.id))
    }

    /// The message of one was written. Returns the sessions of which
    /// something else is to be told.
    pub(crate) fn written(&mut self, id: u64) -> Vec<SessionId> {
        let Some(one) = self.all.iter_mut().find(|one| one.id == id) else {
            return Vec::new();
        };
        one.step = HandoverStep::Given;
        let changed = vec![one.from.clone(), one.to.clone()];
        self.write();
        changed
    }

    /// Takes note of why each one that is not written is not. Returns the
    /// sessions of which something else is to be told.
    pub(crate) fn describe(
        &mut self,
        sessions: &[SessionInfo],
        messages: &Messages,
    ) -> Vec<SessionId> {
        let mut changed = Vec::new();
        for one in self.all.iter_mut().filter(|one| is_held(one)) {
            let session = sessions.iter().find(|session| session.id == one.to);
            // Nothing holds it when another one comes first: it is next.
            let Some(held) = messages.why_held(&one.to, Topic::Handover(one.id), session) else {
                continue;
            };
            let why = match held {
                Held::Working if one.at_once => "its agent takes it after the step it is at",
                held => held.in_words(),
            };
            let step = HandoverStep::Held(why.to_owned());
            if one.step != step {
                one.step = step;
                changed.extend([one.from.clone(), one.to.clone()]);
            }
        }
        changed
    }

    /// The user is done with one, or takes it back: with `withdraw`, only if
    /// it is not written. Returns the sessions of which something else is to
    /// be told.
    pub(crate) fn end(
        &mut self,
        id: u64,
        withdraw: bool,
        messages: &mut Messages,
    ) -> Result<Vec<SessionId>, ErrorReply> {
        let Some(index) = self.all.iter().position(|one| one.id == id) else {
            return Ok(Vec::new());
        };
        if withdraw && self.all[index].step == HandoverStep::Given {
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                "it was given to that agent already: tell it there",
            ));
        }
        let one = self.all.remove(index);
        messages.withdraw(&one.to, Topic::Handover(one.id));
        self.write();
        Ok(vec![one.from, one.to])
    }

    /// A session was closed, and what it waited to be given is not to be.
    /// What was passed on from there still is. Returns the sessions of which
    /// something else is to be told.
    pub(crate) fn closed(&mut self, session: &SessionId) -> Vec<SessionId> {
        let before = self.all.len();
        self.all
            .retain(|one| one.from != *session || (is_held(one) && one.to != *session));
        let mut changed = Vec::new();
        for one in &mut self.all {
            if one.to == *session && is_held(one) {
                one.step = HandoverStep::Lost("its session was closed first".to_owned());
                changed.push(one.from.clone());
            }
        }
        if self.all.len() != before || !changed.is_empty() {
            self.write();
        }
        // Of one whose two sessions are gone there is nobody to tell.
        changed
    }
}

/// What the agent it is for is told: the line that asks, and what goes with it.
fn words_of(one: &Handover) -> (String, String) {
    Agent::handed_over(&one.from_worktree, &one.summary, &one.message, one.at_once)
}

fn is_given_at_once(handover: &Handover) -> bool {
    handover.at_once && handover.step == HandoverStep::Given
}

fn is_held(handover: &Handover) -> bool {
    matches!(handover.step, HandoverStep::Held(_))
}

/// Why one is held is of the moment, and is not kept: it is said again.
fn render(next: u64, all: &[Handover]) -> String {
    let all: Vec<Value> = all
        .iter()
        .map(|one| {
            let (step, words) = match &one.step {
                HandoverStep::Unknown | HandoverStep::Held(_) => ("held", ""),
                HandoverStep::Given => ("given", ""),
                HandoverStep::Lost(why) => ("lost", why.as_str()),
            };
            json!({
                "id": one.id,
                "from": one.from.as_str(),
                "to": one.to.as_str(),
                "from_worktree": one.from_worktree,
                "to_worktree": one.to_worktree,
                "summary": one.summary,
                "message": one.message,
                "at_once": one.at_once,
                "step": step,
                "words": words,
            })
        })
        .collect();
    let mut text = format!(
        "{:#}",
        json!({ "version": FILE_VERSION, "next": next, "handovers": all })
    );
    text.push('\n');
    text
}

fn parse(text: &str) -> Result<(u64, Vec<Handover>), String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    check_version(&value, FILE_VERSION)?;
    let string = |entry: &Value, key: &str| {
        let text = entry.get(key).and_then(Value::as_str);
        text.unwrap_or_default().to_owned()
    };
    let session = |entry: &Value, key: &str| {
        let name = string(entry, key);
        (!name.is_empty()).then(|| SessionId::new(name))
    };
    let all = value
        .get("handovers")
        .and_then(Value::as_array)
        .ok_or("it holds no handovers")?
        .iter()
        .map(|entry| {
            let words = string(entry, "words");
            Ok(Handover {
                id: entry
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or("a request in it has no number")?,
                from: session(entry, "from").ok_or("a request in it is from nobody")?,
                to: session(entry, "to").ok_or("a request in it is for nobody")?,
                from_worktree: string(entry, "from_worktree"),
                to_worktree: string(entry, "to_worktree"),
                summary: string(entry, "summary"),
                message: string(entry, "message"),
                at_once: entry
                    .get("at_once")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                step: match &*string(entry, "step") {
                    "held" => HandoverStep::Held(String::new()),
                    "given" => HandoverStep::Given,
                    "lost" => HandoverStep::Lost(words),
                    step => return Err(format!("a request in it is at an unknown step, {step:?}")),
                },
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    // Whatever the file says, no number is given twice.
    let after = all.iter().map(|one| one.id + 1).max().unwrap_or(1);
    let next = value.get("next").and_then(Value::as_u64).unwrap_or(1);
    Ok((next.max(after), all))
}

/// Whether the agent of a session can be handed a request, at once or once
/// it is started again.
pub(crate) fn can_be_handed_one(session: &SessionInfo) -> bool {
    // A reviewer reads the work of its worktree, and nothing else.
    session.exit.is_none()
        && !session.is_reviewer()
        && Agent::from_name(&session.agent).is_some_and(Agent::takes_messages)
}

#[cfg(test)]
pub(crate) mod tests {
    use gypaete_proto::Status;
    use gypaete_term::GridSize;

    use super::*;

    pub(crate) fn session(id: &str, worktree: &str) -> SessionInfo {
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

    struct Bench {
        handovers: Handovers,
        messages: Messages,
        from: SessionInfo,
        to: SessionInfo,
    }

    impl Bench {
        fn new() -> Self {
            Self {
                handovers: Handovers::new(100),
                messages: Messages::default(),
                from: session("1", "scroll"),
                to: session("2", "bones"),
            }
        }

        fn add(&mut self, summary: &str) -> Result<(), ErrorReply> {
            let Self {
                handovers,
                messages,
                from,
                to,
            } = self;
            handovers.add(from, to, summary, "Slowly.", false, messages)
        }

        fn steps(&self, session: &str) -> Vec<HandoverStep> {
            let told = self.handovers.of(&SessionId::new(session));
            told.into_iter().map(|one| one.step).collect()
        }
    }

    #[test]
    fn a_request_is_told_of_on_both_sides_until_it_is_written() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        assert!(bench.messages.holds(&bench.to.id, Topic::Handover(100)));
        let sessions = [bench.from.clone(), bench.to.clone()];
        let both = [bench.from.id.clone(), bench.to.id.clone()];
        let told = bench.handovers.describe(&sessions, &bench.messages);
        assert_eq!(told, both);
        let held = HandoverStep::Held("its agent is at work".to_owned());
        assert_eq!(bench.steps("1"), std::slice::from_ref(&held));
        assert_eq!(bench.steps("2"), [held]);
        // Nothing is told twice.
        let told = bench.handovers.describe(&sessions, &bench.messages);
        assert_eq!(told, []);

        assert_eq!(bench.handovers.written(100), both);
        assert_eq!(bench.steps("1"), [HandoverStep::Given]);
        assert_eq!(bench.steps("2"), []);
        // Too late to take it back, and it can be put away.
        let mut end = |withdraw| bench.handovers.end(100, withdraw, &mut bench.messages);
        assert!(end(true).is_err());
        assert_eq!(end(false), Ok(both.to_vec()));
        assert_eq!(end(true), Ok(Vec::new()));
        assert_eq!(bench.steps("1"), []);
    }

    #[test]
    fn what_cannot_wait_is_given_after_a_step_and_both_sides_see_it() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        let to = bench.to.id.clone();
        // One that can wait does.
        assert_eq!(bench.handovers.at_step(&to, &mut bench.messages), None);
        let (from, other) = (bench.from.clone(), bench.to.clone());
        let mut now = |message: &str| {
            let messages = &mut bench.messages;
            let handovers = &mut bench.handovers;
            handovers.add(&from, &other, "Stop", message, true, messages)
        };
        assert!(now(&"a".repeat(AT_ONCE_CHARS)).is_err());
        now("The tray has it already.").expect("it is taken in");
        let sessions = [bench.from.clone(), bench.to.clone()];
        bench.handovers.describe(&sessions, &bench.messages);
        let why = "its agent takes it after the step it is at";
        assert_eq!(bench.steps("2")[1], HandoverStep::Held(why.to_owned()));

        let told = bench.handovers.at_step(&to, &mut bench.messages);
        let (words, id) = told.expect("it is told");
        assert!(
            words.ends_with("Stop\n\nThe tray has it already."),
            "{words}"
        );
        assert!(!bench.messages.holds(&to, Topic::Handover(id)));
        bench.handovers.written(id);
        assert_eq!(bench.steps("2")[1], HandoverStep::Given);
        assert_eq!(bench.handovers.at_step(&to, &mut bench.messages), None);
    }

    #[test]
    fn a_request_that_is_taken_back_or_said_again_is_not_written() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        bench.add("Turn  the bones").expect("it is taken in");
        assert!(!bench.messages.holds(&bench.to.id, Topic::Handover(100)));
        assert!(bench.messages.holds(&bench.to.id, Topic::Handover(101)));
        assert_eq!(bench.steps("1").len(), 1);
        bench
            .handovers
            .end(101, true, &mut bench.messages)
            .expect("it is taken back");
        assert!(bench.messages.sessions().is_empty());
    }

    #[test]
    fn a_session_that_is_closed_leaves_what_can_still_be_done() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        // Where it was asked for: the other agent is still to be given it.
        assert_eq!(bench.handovers.closed(&bench.from.id), []);
        assert_eq!(bench.steps("2").len(), 1);

        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        let told = bench.handovers.closed(&bench.to.id);
        assert_eq!(told, std::slice::from_ref(&bench.from.id));
        assert!(matches!(bench.steps("1")[..], [HandoverStep::Lost(_)]));
        assert_eq!(bench.handovers.closed(&bench.from.id), []);
        assert_eq!(bench.steps("1"), []);
    }

    #[test]
    fn what_is_not_written_is_held_again_by_the_next_daemon() {
        let directory =
            std::env::temp_dir().join(format!("gypaete-handovers-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let mut bench = Bench::new();
        let gone = session("3", "tray");
        bench.handovers = Handovers::open(&directory, 100);
        bench.add("Turn the bones").expect("it is taken in");
        bench.add("Paint the bones").expect("it is taken in");
        bench.handovers.written(101);
        let (from, to) = (bench.from.clone(), gone.clone());
        let Bench {
            handovers,
            messages,
            ..
        } = &mut bench;
        handovers
            .add(&from, &to, "Fold the tray", "Slowly.", false, messages)
            .expect("it is taken in");
        drop(bench);

        let mut messages = Messages::default();
        let mut handovers = Handovers::open(&directory, 1);
        handovers.resume(|session| session.as_str() != "3", &mut messages);
        let steps: Vec<(u64, HandoverStep)> = handovers
            .of(&SessionId::new("1"))
            .into_iter()
            .map(|one| (one.id, one.step))
            .collect();
        assert_eq!(steps[0], (100, HandoverStep::Held(String::new())));
        assert_eq!(steps[1], (101, HandoverStep::Given));
        assert!(matches!(steps[2], (102, HandoverStep::Lost(_))));
        assert!(messages.holds(&SessionId::new("2"), Topic::Handover(100)));
        assert!(!messages.holds(&SessionId::new("2"), Topic::Handover(101)));
        assert!(!messages.holds(&SessionId::new("3"), Topic::Handover(102)));
        drop(handovers);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn what_cannot_be_handed_over_is_refused() {
        let mut bench = Bench::new();
        let to = bench.to.clone();
        assert!(bench.add(" ").is_err());
        for other in [
            bench.from.clone(),
            SessionInfo {
                repository: "site".to_owned(),
                ..to.clone()
            },
            SessionInfo {
                agent: "codex".to_owned(),
                ..to.clone()
            },
            SessionInfo {
                agent: String::new(),
                ..to.clone()
            },
        ] {
            bench.to = other;
            assert!(bench.add("Turn the bones").is_err(), "{:?}", bench.to);
        }
        bench.to = to;
        for number in 0..AT_MOST {
            bench.add(&format!("Bone {number}")).expect("it is taken");
        }
        assert!(bench.add("One more").is_err());
        // Those that are over leave room for others, and do not pile up.
        for number in 0..2 * AT_MOST as u64 {
            bench.handovers.written(100 + number);
            bench.add(&format!("Next {number}")).expect("it is taken");
        }
        assert!(bench.steps("1").len() <= 2 * AT_MOST);
    }
}
