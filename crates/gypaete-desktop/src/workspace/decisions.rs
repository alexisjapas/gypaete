//! What waits for the user to decide, in all projects: the questions their
//! agents ask (ADR 0043), and what is written in the files of a project
//! though no agent asks it, which is a line of a topic (ADR 0066) or a
//! decision record that is still proposed.
//!
//! The same decision is there once. A question that is open comes first,
//! since an agent waits for its answer, then the line of a topic, then the
//! record itself. How many there are is what the gold pill, the blocks of the
//! pages and the numbers of the list say: all of them count [`Workspace::to_decide`].
//!
//! What is written is asked of the daemon of every computer that has the
//! project, away from the UI thread: when its worktrees are listed the first
//! time or changed, when an agent there stopped working, when a page that
//! shows it is opened, and when the user comes back to the window after a
//! while. Never on a timer. What a daemon older than this window does not
//! tell is not there. What one computer settled is not asked for another one
//! that is behind.
//!
//! An answer to what is written goes to the agent that is on it, or to one
//! that is started for it. The daemon of that agent has it from then on: it
//! gives it once the agent is at rest, and says when the agent is no longer
//! at work on it. What is still written then waits again.

mod view;

pub(super) use view::from_in_words;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, ListAlignment, ListState, Subscription, Task,
    Window,
};
use gypaete_client::{
    AnswerDecision, AnswerStep, Decision, DecisionAnswer, DecisionChoice, Document, Question,
    QuestionStep, ReadDecisionDocument, SessionInfo, WorktreeInfo,
};

use super::questions::{box_inks, now_unix_ms};
use super::{Said, Workspace};
use crate::computers::computer_of;
use crate::describe;
use crate::places::{self, Place};
use crate::prose::{self, Block};
use crate::replies::{self, About, Replies};
use crate::status::Mark;
use crate::task_prompt::WorktreePrompt;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::tried;
use crate::workspace::others::Other;
use crate::zoom::{self, px};
use gypaete_client::Listing;

/// How many projects a computer is asked for together.
const AT_ONCE: usize = 2;
/// What was read of a project is good enough for this long when the user
/// comes back to the window.
const FRESH: Duration = Duration::from_secs(60);
/// A repository that has not answered after so long is not waited for: what
/// is known of it is shown.
const PATIENCE: Duration = Duration::from_secs(10);

/// One decision that waits.
#[derive(Clone, Copy, Debug)]
pub(super) enum ToDecide<'a> {
    Asked(&'a Question),
    /// With its project, by the name the window gives it.
    Written(&'a str, &'a Decision),
}

/// What is written in the files of a repository of one computer.
#[derive(Default)]
struct Written {
    listing: Listing,
    decisions: Vec<Decision>,
    /// What was decided there, and may wait on another computer still.
    settled: HashSet<String>,
    /// How many files were not looked at, and lines not told.
    left_out: u64,
    /// When it was told the last time.
    read: Option<Instant>,
    /// Why it could not be read since.
    trouble: Option<String>,
    /// The answers that were known to have come back when it was last asked
    /// for: what it tells is from after their agents were done.
    saw: HashSet<Known>,
    /// It takes, or took the last time, longer than [`PATIENCE`].
    is_late: bool,
    /// Notes that it does, once, unless it answers first.
    patience: Option<Task<()>>,
}

/// An answer that came back: its number, and when it was given, as the same
/// question can be answered again.
type Known = (u64, u64);

/// The decision that is open on the page.
struct Open {
    about: About,
    /// The project whose page it was opened from; `None` for that of all.
    within: Option<String>,
    /// Its answer is on its way to the daemon.
    is_giving: bool,
    /// Where the user writes, once they asked to, or had before.
    words: Option<(Entity<TextBox>, Subscription)>,
    reading: Option<Reading>,
    /// Why the last answer could not be given.
    trouble: Option<String>,
}

/// Its document, while it is read.
struct Reading {
    /// `None` until the daemon gave it.
    text: Option<Result<(Vec<Block>, ListState), String>>,
    zoom: zoom::Measured,
}

#[derive(Default)]
pub(super) struct Decisions {
    /// By the name the window gives the repository, that of each computer
    /// apart.
    written: HashMap<String, Written>,
    /// The repositories that are still to be asked for.
    to_read: Vec<String>,
    replies: Replies,
    open: Option<Open>,
    /// An answer that a new agent is to be asked to write down: the user can
    /// still say no.
    asking: Option<Starting>,
    /// Those whose agent is being started, until its session is there.
    starting: Vec<Starting>,
    /// The repositories that answer only after so long.
    #[cfg(test)]
    delays: HashMap<String, Duration>,
    /// How many times each repository was asked for.
    #[cfg(test)]
    readings: HashMap<String, usize>,
}

struct Starting {
    about: About,
    /// What was answered, as it was read.
    decision: Decision,
    /// The repository it was read in.
    repository: String,
    choice: DecisionChoice,
    words: String,
    /// What the agent is told, when it is not what an answer to a decision
    /// says.
    told: Option<String>,
    /// What the agent is asked: its session is known by it.
    request: String,
}

impl Decisions {
    pub(super) fn new(replies: Replies) -> Self {
        Self {
            replies,
            ..Self::default()
        }
    }

    /// What was written and not given, for the next window.
    pub(super) fn replies(&self) -> Replies {
        self.replies.clone()
    }

    pub(super) fn leave(&mut self) {
        self.open = None;
    }

    /// What the user wrote for a decision and did not give, or gave to an
    /// agent that did not write it down.
    fn words_for(
        &self,
        project: &str,
        decision: &Decision,
        came_back: Option<&DecisionAnswer>,
    ) -> String {
        let draft = replies::written_for(&self.replies, project, decision);
        let given = || came_back.map(|answer| answer.words.as_str());
        draft.or_else(given).unwrap_or_default().to_owned()
    }
}

/// Whether what is written is out of the hands of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Out<'a> {
    No,
    /// Somebody has it.
    Yes,
    /// It came back from the agent of a repository: what is written there
    /// since is what counts.
    Until(&'a str, Known),
}

/// Whether a question stands for what is written in the record it is about.
fn out_by_question(question: &Question) -> Out<'_> {
    match question.step {
        QuestionStep::Open | QuestionStep::Held(_) => Out::Yes,
        QuestionStep::Written
        | QuestionStep::Taken
        | QuestionStep::InTerminal(_)
        | QuestionStep::ByHand => {
            if question.let_go {
                Out::Until(&question.repository, (question.id, question.step_unix_ms))
            } else {
                Out::Yes
            }
        }
        _ => Out::No,
    }
}

fn out_by_answer(answer: &DecisionAnswer) -> Out<'_> {
    match answer.step {
        AnswerStep::Held(_) | AnswerStep::Written | AnswerStep::Taken => Out::Yes,
        AnswerStep::Back(_) => Out::Until(&answer.repository, (answer.id, answer.step_unix_ms)),
    }
}

/// What the repositories of one project say, each decision once: where
/// somebody works on it rather than in main, and as a topic asks it rather
/// than the record alone. What one of them settled is not asked for another.
fn together<'a>(parts: &[(&'a str, &'a Written)]) -> Vec<(&'a str, &'a Decision)> {
    let mut found: Vec<(&str, &Decision)> = Vec::new();
    for (at, (repository, written)) in parts.iter().enumerate() {
        let others = parts.iter().enumerate().filter(|(other, _)| *other != at);
        let others: Vec<&HashSet<String>> = others
            .map(|(_, (_, written))| &written.settled)
            .filter(|settled| !settled.is_empty())
            .collect();
        let from_here = found.len();
        for decision in &written.decisions {
            if !others.is_empty() && others.iter().any(|it| it.contains(&decision.key())) {
                continue;
            }
            // Those of one repository are there once already.
            let known = found[..from_here]
                .iter_mut()
                .find(|(_, known)| known.is(decision));
            let Some(known) = known else {
                found.push((repository, decision));
                continue;
            };
            let says = |it: &Decision| (!it.question.is_empty(), !it.worktree.is_empty());
            if says(decision) > says(known.1) {
                *known = (repository, decision);
            }
        }
    }
    found
}

impl Workspace {
    // ------------------------------------------------------- What waits

    /// The decisions that wait for the user, in one project or in all of
    /// them: what agents ask, the oldest first, then what is written, in the
    /// order of the projects.
    pub(super) fn to_decide(&self, project: Option<&str>) -> Vec<ToDecide<'_>> {
        let is_in = |repository: &str| {
            project.is_none_or(|project| self.others.shown_as(repository) == project)
        };
        let asked = self.pending();
        let asked = asked.filter(|question| question.is_open() && is_in(&question.repository));
        let mut waits: Vec<ToDecide<'_>> = asked.map(ToDecide::Asked).collect();
        let mut projects: Vec<&str> = Vec::new();
        for name in places::repositories(&self.worktrees) {
            let shown = self.others.shown_as(name);
            if is_in(shown) && !projects.contains(&shown) {
                projects.push(shown);
            }
        }
        for project in projects {
            let decisions = self.written_in(project).into_iter();
            let decisions = decisions.map(|(_, decision)| decision);
            let decisions = decisions.filter(|decision| self.is_still_to_decide(project, decision));
            waits.extend(decisions.map(|decision| ToDecide::Written(project, decision)));
        }
        waits
    }

    /// The repositories of a project, that of this computer first.
    fn repositories_of(&self, project: &str) -> Vec<&str> {
        let mut names = places::repositories(&self.worktrees);
        names.retain(|name| self.others.shown_as(name) == project);
        names.sort_by_key(|name| self.others.rank(computer_of(name)));
        names
    }

    /// What is written in the files of a project, on every computer that has
    /// it, with the repository each was read in.
    fn written_in(&self, project: &str) -> Vec<(&str, &Decision)> {
        let names = self.repositories_of(project).into_iter();
        let parts: Vec<(&str, &Written)> = names
            .filter_map(|name| Some((name, self.decisions.written.get(name)?)))
            .collect();
        together(&parts)
    }

    fn find_decision(&self, about: &About) -> Option<(&str, &Decision)> {
        let written = self.written_in(&about.project);
        let mut found = written.into_iter();
        found.find(|(_, decision)| decision.key() == about.key)
    }

    /// The answers to what is written in a project.
    fn answers_in<'a>(&'a self, project: &str) -> impl Iterator<Item = &'a DecisionAnswer> {
        let answers = self.questions.list.decided.iter();
        answers.filter(move |answer| self.others.shown_as(&answer.repository) == project)
    }

    /// The answer to a decision: the one that somebody has, or else the last
    /// one that came back.
    fn answer_to(&self, project: &str, decision: &Decision) -> Option<&DecisionAnswer> {
        let answers = self.answers_in(project);
        answers
            .filter(|answer| answer.decision.is(decision))
            .max_by_key(|answer| (out_by_answer(answer) == Out::Yes, answer.step_unix_ms))
    }

    /// Whether what is written waits for the user: no agent asks it, none has
    /// its answer, and it was read since the last one that had it is done.
    fn is_still_to_decide(&self, project: &str, decision: &Decision) -> bool {
        let questions = self.questions.list.questions.iter();
        let questions = questions.filter(|question| {
            replies::is_about(&question.document, decision)
                && self.others.shown_as(&question.repository) == project
        });
        let answers = self.answers_in(project);
        let answers = answers.filter(|answer| answer.decision.is(decision));
        let mut out = questions
            .map(out_by_question)
            .chain(answers.map(out_by_answer));
        out.all(|out| match out {
            Out::No => true,
            Out::Yes => false,
            Out::Until(at, known) => self.is_read_since(at, known),
        })
    }

    /// Whether the repository where an agent was at work was read since its
    /// answer came back. What that agent wrote down is there: no other
    /// computer is waited for, nor this one for ever.
    fn is_read_since(&self, repository: &str, known: Known) -> bool {
        let written = self.decisions.written.get(repository);
        written.is_some_and(|written| written.is_late || written.saw.contains(&known))
            || !self.can_be_read(repository)
    }

    fn can_be_read(&self, repository: &str) -> bool {
        !self.is_missing(&Place::new(repository, "")) && self.answers(repository)
    }

    /// The answers in a project that came back.
    fn came_back_in(&self, project: &str) -> HashSet<Known> {
        let questions = self.questions.list.questions.iter();
        let questions =
            questions.filter(|question| self.others.shown_as(&question.repository) == project);
        let answers = self.answers_in(project).map(out_by_answer);
        let out = questions.map(out_by_question).chain(answers);
        out.filter_map(|out| match out {
            Out::Until(_, known) => Some(known),
            _ => None,
        })
        .collect()
    }

    /// How many decisions wait in a project.
    pub(super) fn decisions_in(&self, repository: &str) -> usize {
        self.to_decide(Some(self.others.shown_as(repository))).len()
    }

    /// What was read of a project, or of all, by repository.
    fn read_of(&self, project: Option<&str>) -> impl Iterator<Item = (&String, &Written)> {
        let written = self.decisions.written.iter();
        written.filter(move |(name, _)| {
            project.is_none_or(|project| self.others.shown_as(name) == project)
        })
    }

    /// How many files of a project, or of all, were not looked at, and how
    /// many lines are not told.
    fn not_looked_at(&self, project: Option<&str>) -> u64 {
        self.read_of(project)
            .map(|(_, written)| written.left_out)
            .sum()
    }

    /// The repositories that could not be read though their computer
    /// answers, with why.
    fn not_read(&self, project: Option<&str>) -> Vec<(&str, &str)> {
        let failed = self.read_of(project);
        let failed = failed.filter(|(name, _)| self.can_be_read(name));
        let mut failed: Vec<(&str, &str)> = failed
            .filter_map(|(name, written)| Some((name.as_str(), written.trouble.as_deref()?)))
            .collect();
        failed.sort_unstable();
        failed
    }

    /// What is to be decided on each topic of a project, in a few words, by
    /// the name of the topic.
    pub(super) fn to_decide_on_topics(&self, project: &str) -> HashMap<String, String> {
        let mut found = HashMap::new();
        for waits in self.to_decide(Some(project)) {
            let (topic, words) = match waits {
                ToDecide::Written(_, decision) if !decision.topic.is_empty() => {
                    (decision.topic.clone(), replies::asked_in_short(decision))
                }
                ToDecide::Written(..) => continue,
                ToDecide::Asked(question) => {
                    // The line of the topic that asks the same knows which
                    // topic it is; or else it is that of its agent.
                    let known = self.written_in(project).into_iter();
                    let mut known = known
                        .map(|(_, decision)| decision)
                        .filter(|decision| replies::is_about(&question.document, decision));
                    let theirs = known.find(|decision| !decision.topic.is_empty());
                    let topic = match theirs {
                        Some(decision) => Some(decision.topic.clone()),
                        None => {
                            let place = Place::new(&question.repository, &question.worktree);
                            self.name_of_topic_at(project, &place)
                        }
                    };
                    let Some(topic) = topic else {
                        continue;
                    };
                    let words = theirs.map(replies::asked_in_short);
                    (topic, words.unwrap_or_else(|| question.title.clone()))
                }
            };
            found.entry(topic).or_insert(words);
        }
        found
    }

    // ----------------------------------------------------- What is read

    /// Asks for what is written in the projects of a computer that are not as
    /// they were in `before`, or of which nothing was told yet.
    pub(super) fn read_decisions_where_it_changed(
        &mut self,
        computer: Option<&str>,
        before: &[WorktreeInfo],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut names = self.all_repositories();
        let worktrees = &self.worktrees;
        self.decisions
            .written
            .retain(|name, _| names.contains(name));
        names.retain(|name| {
            let its = |known: &&WorktreeInfo| known.repository == *name;
            let is_known = self.decisions.written.contains_key(name);
            computer_of(name) == computer
                && (!is_known || !before.iter().filter(its).eq(worktrees.iter().filter(its)))
        });
        self.read_decisions(names, window, cx);
    }

    fn all_repositories(&self) -> Vec<String> {
        let names = places::repositories(&self.worktrees);
        names.into_iter().map(str::to_owned).collect()
    }

    /// A computer answers again: asks for all that is written there.
    pub(super) fn read_decisions_on(
        &mut self,
        computer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut names = self.all_repositories();
        names.retain(|name| computer_of(name) == computer);
        self.read_decisions(names, window, cx);
    }

    /// The user is back at the window: asks for what was read a while ago.
    pub(crate) fn read_old_decisions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mut names = self.all_repositories();
        names.retain(|name| {
            let written = self.decisions.written.get(name);
            let read = written.and_then(|written| written.read);
            read.is_none_or(|read| now.saturating_duration_since(read) > FRESH)
        });
        self.read_decisions(names, window, cx);
    }

    /// Agents are done with what they were answered: asks for what is still
    /// written in the project, where that was not asked since. Called again
    /// at the end of each reading, so what is being read is left alone, and
    /// each repository is asked for itself only.
    pub(super) fn read_what_was_let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut names = self.all_repositories();
        names.retain(|name| {
            let known = self.came_back_in(self.others.shown_as(name));
            let written = self.decisions.written.get(name);
            // One that is being asked for the first time tells later.
            written
                .is_some_and(|written| !written.listing.is_busy() && !known.is_subset(&written.saw))
        });
        for name in names {
            self.is_to_be_read(name);
        }
        self.read_next_decisions(window, cx);
    }

    fn is_to_be_read(&mut self, repository: String) {
        if !self.decisions.to_read.contains(&repository) {
            self.decisions.to_read.push(repository);
        }
    }

    /// Has what is written in the projects of some repositories asked for, on
    /// every computer that has them, each when it is its turn: what one
    /// settled depends on what the others have.
    pub(super) fn read_decisions(
        &mut self,
        names: impl IntoIterator<Item = String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for name in names {
            let project = self.others.shown_as(&name);
            let all = self.repositories_of(project).into_iter();
            let all: Vec<String> = all.map(str::to_owned).collect();
            for name in all {
                self.is_to_be_read(name);
            }
        }
        self.read_next_decisions(window, cx);
    }

    fn read_next_decisions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut later = Vec::new();
        for project in std::mem::take(&mut self.decisions.to_read) {
            // What is known of one that cannot be asked for stays.
            if !self.can_be_read(&project) {
                continue;
            }
            let computer = computer_of(&project);
            let written = self.decisions.written.iter();
            let busy = written
                .filter(|(name, written)| {
                    computer_of(name) == computer && written.listing.is_busy()
                })
                .count();
            if busy < AT_ONCE {
                self.read_decisions_of(project, window, cx);
            } else {
                later.push(project);
            }
        }
        self.decisions.to_read = later;
    }

    /// The commits the main working trees of the same repository have on the
    /// other computers.
    fn other_mains(&self, repository: &str) -> Vec<String> {
        let names = self.repositories_of(self.others.shown_as(repository));
        let others = names.into_iter().filter(|name| *name != repository);
        let mains = others.filter_map(|name| self.worktree(&Place::new(name, "")));
        mains.map(|main| main.head.clone()).collect()
    }

    fn read_decisions_of(&mut self, project: String, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.decisions.written.entry(project.clone()).or_default();
        if !written.listing.begins() {
            return;
        }
        let late = project.clone();
        let patience = cx.background_executor().timer(PATIENCE);
        written.patience = Some(cx.spawn(async move |this, cx| {
            patience.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(written) = this.decisions.written.get_mut(&late) {
                    written.is_late = true;
                    cx.notify();
                }
            });
        }));
        let other_mains = self.other_mains(&project);
        let saw = self.came_back_in(self.others.shown_as(&project));
        let daemons = self.daemons();
        let asked = project.clone();
        #[cfg(test)]
        let delay = {
            let readings = self.decisions.readings.entry(project.clone());
            let readings = readings.or_default();
            *readings += 1;
            // Or the test that sees it would not end either.
            assert!(*readings < 500, "{project} is read without end");
            let delay = self.decisions.delays.get(&project);
            delay.map(|delay| cx.background_executor().timer(*delay))
        };
        let reading =
            cx.background_spawn(async move { daemons.read_decisions(&asked, &other_mains) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            #[cfg(test)]
            if let Some(delay) = delay {
                delay.await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // It was forgotten meanwhile: nothing is kept of it.
                let is_listed = this.worktree(&Place::new(&project, "")).is_some();
                let written = this.decisions.written.get_mut(&project);
                if let Some(written) = written.filter(|_| is_listed) {
                    if written.listing.ends() {
                        this.decisions.to_read.push(project.clone());
                    }
                    // Also when it failed: what was known waits again.
                    written.saw = saw;
                    // Still there: it answered in time.
                    if let Some(patience) = written.patience.take() {
                        written.is_late &= patience.is_ready();
                    }
                    written.trouble = None;
                    match read {
                        Ok(list) => {
                            written.decisions = list.decisions;
                            written.settled = list.settled.into_iter().collect();
                            written.left_out = list.left_out;
                            written.read = Some(cx.background_executor().now());
                            this.settle_replies(&project);
                            this.check_what_is_asked(window, cx);
                        }
                        // What agents ask is there all the same.
                        Err(error) if error.is_unsupported() => {
                            written.read = Some(cx.background_executor().now());
                        }
                        Err(error) => {
                            let why = describe(&error);
                            log::warn!("what is to be decided in {project} is not read: {why}");
                            written.trouble = Some(why);
                        }
                    }
                }
                this.read_what_was_let_go(window, cx);
                this.read_next_decisions(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets go of what was written for what no longer waits, once all of a
    /// project is known: what is not there may be where nobody looked.
    fn settle_replies(&mut self, repository: &str) {
        let project = self.others.shown_as(repository).to_owned();
        let names = self.repositories_of(&project).into_iter();
        let written: Vec<Option<&Written>> = names
            .map(|name| {
                let written = self.decisions.written.get(name);
                let is_whole = |written: &&Written| {
                    written.read.is_some() && written.trouble.is_none() && written.left_out == 0
                };
                written.filter(|written| is_whole(written) && self.can_be_read(name))
            })
            .collect();
        // One that never answered can have the same project.
        let mut computers = self.others.computers.iter();
        if !computers.all(Other::answers) || written.iter().any(Option::is_none) {
            return;
        }
        let decisions = written.into_iter().flatten().flat_map(|it| &it.decisions);
        let keys: HashSet<String> = decisions
            .flat_map(|decision| [decision.key(), decision.document.clone()])
            .collect();
        let replies = &mut self.decisions.replies;
        replies.retain(|about, _| about.project != project || keys.contains(&about.key));
    }

    /// What is written changed: an agent is not started for an answer to
    /// what the user has not read.
    fn check_what_is_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asking) = &self.decisions.asking else {
            return;
        };
        // No file has it: what was tried is what the user says it is.
        if asking.told.is_some() {
            return;
        }
        let mut naming = self.naming.iter();
        if !naming.any(|prompt| prompt.request == asking.request) {
            return;
        }
        let now = self.find_decision(&asking.about);
        if now.is_some_and(|(_, decision)| decision.reads_as(&asking.decision)) {
            return;
        }
        self.decisions.asking = None;
        self.say_it_changed(window, cx);
    }

    /// Whether the agent of a prompt can be started, now that the user agrees
    /// to: one that is started for an answer only while what is answered
    /// still waits, as it was read. What they wrote is kept.
    pub(super) fn can_start_for(
        &mut self,
        request: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let asking = self.decisions.asking.take();
        let Some(asking) = asking.filter(|asking| asking.request == request) else {
            return true;
        };
        if asking.told.is_some() {
            self.decisions.starting.push(asking);
            return true;
        }
        let now = self.find_decision(&asking.about);
        let waits = now.is_some_and(|(_, decision)| {
            decision.reads_as(&asking.decision)
                && self.is_still_to_decide(&asking.about.project, decision)
        });
        if waits {
            self.decisions.starting.push(asking);
        } else {
            self.say_it_changed(window, cx);
        }
        waits
    }

    fn say_it_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let refusal = Said::Refusal {
            what: "No agent was started".to_owned(),
            why: "what you answer to changed since you read it, or was answered already. What \
                  you wrote is kept"
                .to_owned(),
        };
        self.say(refusal, window, cx);
    }

    // --------------------------------------------------- Opening, closing

    /// Opens a decision that is written: on the page of the project that is
    /// shown, or on that of all of them.
    pub(crate) fn open_decision(
        &mut self,
        about: About,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let within = self.project_shown().map(str::to_owned);
        let within = within.filter(|project| *project == about.project);
        if within.is_none() && !self.home_shown() {
            self.open_home(window, cx);
        }
        self.questions.overview = false;
        let wrote = !self.words_for_answer(&about).is_empty();
        self.decisions.open = Some(Open {
            about,
            within,
            is_giving: false,
            words: None,
            reading: None,
            trouble: None,
        });
        if wrote {
            self.write_words(window, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Whether a decision is open, on the page that is shown.
    pub(crate) fn decision_shown(&self) -> bool {
        self.decisions.open.is_some() && (self.home_shown() || self.project_shown().is_some())
    }

    /// Goes back to the page it was opened from, or from its document to the
    /// decision.
    pub(super) fn close_decision(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.decisions.open {
            Some(open) if open.reading.is_some() => open.reading = None,
            _ => self.decisions.open = None,
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Whether the user is writing an answer: the keys are for it.
    pub(super) fn writes_an_answer(&self, window: &Window, cx: &Context<Self>) -> bool {
        let open = self.decisions.open.as_ref();
        let words = open.and_then(|open| open.words.as_ref());
        words.is_some_and(|(words, _)| words.focus_handle(cx).is_focused(window))
    }

    /// Takes a key for the page of a decision: up and down go to the others
    /// that are written. Returns whether it was one.
    pub(super) fn decision_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = &self.decisions.open else {
            return false;
        };
        if open.reading.is_some() || !matches!(key, "up" | "down") {
            // None of the page that is under it.
            return matches!(key, "up" | "down" | "left" | "right" | "enter");
        }
        let written: Vec<About> = self
            .to_decide(open.within.as_deref())
            .into_iter()
            .filter_map(|waits| match waits {
                ToDecide::Written(project, decision) => Some(About::new(project, decision)),
                ToDecide::Asked(_) => None,
            })
            .collect();
        let at = written.iter().position(|about| *about == open.about);
        let next = match (at, key) {
            (None, _) => written.first(),
            (Some(at), "up") => at.checked_sub(1).and_then(|at| written.get(at)),
            (Some(at), _) => written.get(at + 1),
        };
        if let Some(next) = next.cloned() {
            self.open_decision(next, window, cx);
        }
        true
    }

    fn words_for_answer(&self, about: &About) -> String {
        let Some((_, decision)) = self.find_decision(about) else {
            return String::new();
        };
        let came_back = self.answer_to(&about.project, decision);
        self.decisions
            .words_for(&about.project, decision, came_back)
    }

    /// Shows where an answer is written, with what was written there before.
    fn write_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inks = box_inks(self.look(window, cx));
        let Some(open) = &self.decisions.open else {
            return;
        };
        let about = open.about.clone();
        let before = self.words_for_answer(&about);
        let words = cx.new(|cx| TextBox::new(&before, "Your answer", inks, cx));
        let subscription =
            cx.subscribe_in(&words, window, move |this, words, event, window, cx| {
                match event {
                    TextBoxEvent::Changed => {
                        let words = words.read(cx).text().to_owned();
                        this.decisions.replies.insert(about.clone(), words);
                    }
                    TextBoxEvent::Done | TextBoxEvent::Cancelled => {
                        window.focus(&this.focus_handle, cx);
                    }
                }
                cx.notify();
            });
        window.focus(&words.focus_handle(cx), cx);
        if let Some(open) = &mut self.decisions.open {
            open.words = Some((words, subscription));
        }
        cx.notify();
    }

    /// Reads the document of the decision that is open, in its place.
    fn read_its_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.decisions.open else {
            return;
        };
        let about = open.about.clone();
        open.reading = Some(Reading {
            text: None,
            zoom: zoom::Measured::default(),
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
        let Some((repository, decision)) = self.find_decision(&about) else {
            return;
        };
        let read = ReadDecisionDocument {
            repository: repository.to_owned(),
            worktree: decision.worktree.clone(),
            document: decision.document.clone(),
        };
        let daemons = self.daemons();
        let reading = cx.background_spawn(async move {
            let document = daemons.read_decision_document(read);
            document.map(|Document { text, .. }| prose::parse(&text))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let open = this.decisions.open.as_mut();
                let open = open.filter(|open| open.about == about);
                if let Some(reading) = open.and_then(|open| open.reading.as_mut()) {
                    let with_a_list = |blocks: Vec<Block>| {
                        let list = ListState::new(blocks.len(), ListAlignment::Top, px(800.));
                        (blocks, list)
                    };
                    reading.text = Some(read.map(with_a_list).map_err(|error| describe(&error)));
                }
                cx.notify();
            });
        })
        .detach();
    }

    // --------------------------------------------------- Giving an answer

    /// The agent an answer goes to: the one on the topic, or else the one
    /// where the decision is written. One of the computer it was read on
    /// comes first.
    fn agent_for(
        &self,
        project: &str,
        repository: &str,
        decision: &Decision,
    ) -> Option<&SessionInfo> {
        let is_on_it = |tab: &&SessionInfo| {
            let place = Place::of(tab);
            let on_topic = !decision.topic.is_empty()
                && self.name_of_topic_at(project, &place).as_ref() == Some(&decision.topic);
            let where_it_is = !decision.worktree.is_empty()
                && place == Place::new(repository, &decision.worktree);
            on_topic || where_it_is
        };
        let agents = self.agents_of_project(project);
        agents
            .filter(|tab| self.can_be_told(tab) && !tab.stopped && !tab.is_reviewer())
            .filter(is_on_it)
            .max_by_key(|tab| {
                let matters = match self.mark_of_tab(tab) {
                    Mark::Waiting => 2,
                    Mark::Working => 1,
                    _ => 0,
                };
                (tab.repository == repository, matters, tab.status_unix_ms)
            })
    }

    /// An answer as its daemon is to have it. Where the agent runs, it is
    /// compared with what is written before it is given: what that computer
    /// does not have cannot be.
    fn answer_for(
        &self,
        to: &SessionInfo,
        decision: &Decision,
        choice: DecisionChoice,
        words: &str,
    ) -> AnswerDecision {
        let there = self.decisions.written.get(&to.repository);
        let mut there = there.into_iter().flat_map(|written| &written.decisions);
        AnswerDecision {
            decision: decision.clone(),
            elsewhere: !there.any(|known| known.is(decision) && known.reads_as(decision)),
            choice,
            words: words.to_owned(),
            to: to.id.clone(),
            told: replies::told(decision, choice, words),
            given: false,
        }
    }

    /// The user decided what is open. It goes to the agent that is on it, or
    /// to one that they are asked to start.
    fn decide(&mut self, choice: DecisionChoice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.decisions.open else {
            return;
        };
        if open.is_giving {
            return;
        }
        open.trouble = None;
        let about = open.about.clone();
        let Some((repository, decision)) = self.find_decision(&about) else {
            return;
        };
        let (repository, decision) = (repository.to_owned(), decision.clone());
        // It was answered meanwhile, in another window.
        if !self.is_still_to_decide(&about.project, &decision) {
            return;
        }
        let words = self.words_for_answer(&about).trim().to_owned();
        if choice == DecisionChoice::Words && words.is_empty() {
            return;
        }
        self.give_to_agent(about, repository, decision, choice, words, None, window, cx);
    }

    /// Gives what the user says to the agent that is on its topic, or to one
    /// that they are asked to start. `told` is what the agent is told, when
    /// that is not what an answer to a decision says.
    #[expect(clippy::too_many_arguments, reason = "all that an answer is made of")]
    fn give_to_agent(
        &mut self,
        about: About,
        repository: String,
        decision: Decision,
        choice: DecisionChoice,
        words: String,
        told: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(to) = self.agent_for(&about.project, &repository, &decision) {
            let mut answer = self.answer_for(to, &decision, choice, &words);
            if let Some(told) = told {
                answer.told = told;
            }
            window.focus(&self.focus_handle, cx);
            self.give_answer(about, answer, window, cx);
            return;
        }
        if !self.answers(&repository) {
            self.reach_again(&repository, window, cx);
            return;
        }
        let Some(runs) = self.agent_to_start(&repository) else {
            let refusal = Said::Refusal {
                what: "Your answer is kept, and is not given yet".to_owned(),
                why: "no agent is on it, and none that can be started here takes a request"
                    .to_owned(),
            };
            self.say(refusal, window, cx);
            return;
        };
        // What was tried is what the branch that works on the topic says, be
        // it without an agent: another one may not have that text.
        let tried_on = tried::is_found_by_trying(&decision)
            .then(|| self.branch_shown_of(&repository, &decision.topic))
            .flatten();
        let branch = match &tried_on {
            Some(branch) => branch.clone(),
            None => self.branch_for(&repository, &decision),
        };
        let request = match &told {
            Some(told) => told.clone(),
            None => replies::request(&decision, choice, &words),
        };
        let mut prompt = WorktreePrompt::new(repository.clone(), runs, &branch)
            .asking(request.clone())
            .on_topic(decision.topic.clone());
        // What is only on a branch is on that computer alone.
        prompt.stays = !decision.worktree.is_empty();
        prompt.goes_on_with = tried_on.map(|branch| (repository.clone(), branch));
        self.prompt = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.naming = Some(prompt);
        self.decisions.asking = Some(Starting {
            about,
            decision,
            repository,
            choice,
            words,
            told,
            request,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// The same for what no file asks, which is told as it is given here.
    #[expect(clippy::too_many_arguments, reason = "all that an answer is made of")]
    pub(super) fn give_or_start(
        &mut self,
        project: String,
        decision: Decision,
        choice: DecisionChoice,
        words: String,
        told: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let about = About::new(&project, &decision);
        self.give_to_agent(
            about,
            project,
            decision,
            choice,
            words,
            Some(told),
            window,
            cx,
        );
    }

    /// The branch an agent is started on for an answer: the one that has it,
    /// if it is on one.
    fn branch_for(&self, repository: &str, decision: &Decision) -> String {
        let place = Place::new(repository, &decision.worktree);
        let there = self.worktree(&place).filter(|_| place.is_attached());
        there
            .map(|known| known.branch.clone())
            .filter(|branch| !branch.is_empty())
            .unwrap_or_else(|| replies::branch(decision))
    }

    /// A session is there: if it is one that was being started for an answer,
    /// its agent has it.
    pub(super) fn note_who_has_the_answer(
        &mut self,
        info: &SessionInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let starting = &self.decisions.starting;
        // The user may have chosen another computer for it.
        let shown = self.others.shown_as(&info.repository);
        let is_it = |one: &Starting| {
            self.others.shown_as(&one.repository) == shown && info.args.last() == Some(&one.request)
        };
        let Some(at) = starting.iter().position(is_it) else {
            return;
        };
        let one = self.decisions.starting.remove(at);
        let mut answer = AnswerDecision {
            given: true,
            ..self.answer_for(info, &one.decision, one.choice, &one.words)
        };
        if let Some(told) = one.told {
            answer.told = told;
        }
        self.give_answer(one.about, answer, window, cx);
    }

    /// Has the daemon of an agent keep an answer for it, and give it.
    fn give_answer(
        &mut self,
        about: About,
        answer: AnswerDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = |open: &&mut Open| open.about == about;
        if let Some(open) = self.decisions.open.as_mut().filter(is_open) {
            open.is_giving = true;
        }
        cx.notify();
        let daemons = self.daemons();
        let repository = self.session(&answer.to);
        let repository = repository.map_or(String::new(), |tab| tab.repository.clone());
        let given = answer.clone();
        let giving = cx.background_spawn(async move { daemons.decide(given) });
        cx.spawn_in(window, async move |this, cx| {
            let given = giving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let open = this.decisions.open.as_mut();
                let open = open.filter(|open| open.about == about);
                match given {
                    Ok(id) => {
                        if let Some(open) = open {
                            open.is_giving = false;
                            open.words = None;
                        }
                        let replies = &mut this.decisions.replies;
                        replies.retain(|known, _| {
                            known.project != about.project
                                || (known.key != about.key && known.key != answer.decision.document)
                        });
                        if answer.given {
                            let topic = &answer.decision;
                            this.note_who_was_started_with_it(&about.project, topic);
                        }
                        // Until the daemon lists it.
                        let decided = &mut this.questions.list.decided;
                        if !decided.iter().any(|known| known.id == id) {
                            decided.push(DecisionAnswer {
                                id,
                                repository,
                                decision: answer.decision,
                                choice: answer.choice,
                                words: answer.words,
                                to: answer.to,
                                step: if answer.given {
                                    AnswerStep::Taken
                                } else {
                                    AnswerStep::Held(String::new())
                                },
                                step_unix_ms: now_unix_ms(),
                            });
                        }
                    }
                    Err(error) => {
                        let why = if error.is_unsupported() {
                            "the daemon that runs is older than this window, and does not know of \
                             such answers. Restart it: the sessions keep running"
                                .to_owned()
                        } else {
                            describe(&error)
                        };
                        match open {
                            Some(open) => {
                                open.is_giving = false;
                                open.trouble = Some(why);
                            }
                            None => {
                                let what = "Your answer was not given, and is kept".to_owned();
                                this.say(Said::Refusal { what, why }, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes back an answer that its agent was not given yet. What was
    /// written is there to be changed.
    fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.decisions.open else {
            return;
        };
        let about = open.about.clone();
        let decision = self.find_decision(&about).map(|(_, decision)| decision);
        let answer = decision.and_then(|decision| self.answer_to(&about.project, decision));
        let Some(answer) = answer.cloned() else {
            return;
        };
        let daemons = self.daemons();
        let id = answer.id;
        let taking = cx.background_spawn(async move { daemons.take_back_decision(id) });
        cx.spawn_in(window, async move |this, cx| {
            let taken = taking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let open = this.decisions.open.as_mut();
                let is_open = open.is_some_and(|open| {
                    let is_it = open.about == about;
                    if is_it && let Err(error) = &taken {
                        open.trouble = Some(describe(error));
                    }
                    is_it
                });
                if taken.is_ok() {
                    let decided = &mut this.questions.list.decided;
                    decided.retain(|known| known.id != id);
                    let words = answer.words.clone();
                    if !words.is_empty() {
                        this.decisions.replies.entry(about).or_insert(words);
                        if is_open {
                            this.write_words(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ----------------------------------------------------------- For tests

    /// The decisions that wait, in words, of a project or of all.
    #[cfg(test)]
    pub(crate) fn decisions_told(&self, project: Option<&str>) -> Vec<String> {
        let waits = self.to_decide(project).into_iter();
        waits
            .map(|waits| match waits {
                ToDecide::Asked(question) => question.title.clone(),
                ToDecide::Written(_, decision) => replies::asked(decision),
            })
            .collect()
    }

    /// Whether nothing is being read, nor is to be.
    #[cfg(test)]
    pub(crate) fn decisions_are_read(&self) -> bool {
        let mut written = self.decisions.written.values();
        self.decisions.to_read.is_empty()
            && written.all(|written| written.read.is_some() && !written.listing.is_busy())
    }

    /// Has a repository answer only after so long, by the clock of the test,
    /// each time it is asked for from now on.
    #[cfg(test)]
    pub(crate) fn delay_decisions(&mut self, repository: &str, delay: Duration) {
        self.decisions.delays.insert(repository.to_owned(), delay);
    }

    /// How many times a repository was asked for.
    #[cfg(test)]
    pub(crate) fn readings_of(&self, repository: &str) -> usize {
        let readings = self.decisions.readings.get(repository);
        readings.copied().unwrap_or_default()
    }

    /// What was written and not given.
    #[cfg(test)]
    pub(crate) fn words_kept(&self) -> Vec<String> {
        self.decisions.replies.values().cloned().collect()
    }

    /// How far each answer is.
    #[cfg(test)]
    pub(crate) fn answers_given(&self) -> Vec<AnswerStep> {
        let answers = self.questions.list.decided.iter();
        answers.map(|answer| answer.step.clone()).collect()
    }

    /// The decision that is open, in words.
    #[cfg(test)]
    pub(crate) fn decision_open(&self) -> Option<String> {
        let open = self.decisions.open.as_ref()?;
        let (_, decision) = self.find_decision(&open.about)?;
        Some(replies::asked(decision))
    }

    #[cfg(test)]
    pub(crate) fn is_decision_document_read(&self) -> bool {
        let open = self.decisions.open.as_ref();
        let reading = open.and_then(|open| open.reading.as_ref());
        reading.is_some_and(|reading| matches!(reading.text, Some(Ok(_))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_stands_for_its_record_until_its_agent_is_done_with_the_answer() {
        let is_out = |step: QuestionStep, let_go: bool, expected: Out<'_>| {
            let question = Question {
                id: 7,
                repository: "app".to_owned(),
                step,
                step_unix_ms: 12,
                let_go,
                ..Question::default()
            };
            assert_eq!(out_by_question(&question), expected, "{question:?}");
        };
        is_out(QuestionStep::Open, false, Out::Yes);
        is_out(QuestionStep::Taken, false, Out::Yes);
        is_out(QuestionStep::Taken, true, Out::Until("app", (7, 12)));
        is_out(QuestionStep::PutAway, false, Out::No);
        is_out(QuestionStep::Withdrawn(String::new()), false, Out::No);
    }

    #[test]
    fn what_two_computers_have_is_there_once() {
        let line = |question: &str, worktree: &str| Decision {
            topic: "fix".to_owned(),
            question: question.to_owned(),
            worktree: worktree.to_owned(),
            ..Decision::default()
        };
        let record = |document: &str, question: &str| Decision {
            document: document.to_owned(),
            ..line(question, "")
        };
        let written = |decisions: &[Decision], settled: &[&str]| Written {
            decisions: decisions.to_vec(),
            settled: settled.iter().map(|&key| key.to_owned()).collect(),
            ..Written::default()
        };
        let here = written(
            &[
                line("Both?", ""),
                line("Settled there?", ""),
                record("docs/adr/0001-one.md", ""),
                record("docs/adr/0002-two.md", ""),
            ],
            &["fix: Settled here?"],
        );
        let there = written(
            &[
                line("Both?", "fix"),
                line("Settled here?", ""),
                line("Only there?", ""),
                record("docs/adr/0001-one.md", "Accept it?"),
                record("docs/adr/0001-one.md", "From when?"),
            ],
            &["fix: Settled there?", "docs/adr/0002-two.md"],
        );
        let parts = [("app", &here), ("desk/app", &there)];
        let found = together(&parts);
        let found = found
            .iter()
            .map(|(repository, decision)| (*repository, decision.question.as_str()));
        assert_eq!(
            found.collect::<Vec<_>>(),
            [
                ("desk/app", "Both?"),
                ("desk/app", "Accept it?"),
                ("desk/app", "Only there?"),
                ("desk/app", "From when?"),
            ]
        );
        assert_eq!(together(&[("app", &here)]).len(), 4);
    }
}
