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
//! What is written is asked of the daemon that has the project, away from the
//! UI thread: when its worktrees are listed the first time or changed, when an
//! agent there stopped working, when a page that shows it is opened, and when
//! the user comes back to the window after a while. Never on a timer. What a
//! daemon older than this window does not tell is not there.
//!
//! An answer to what is written goes to the agent that is on it, once it is
//! at rest, or to one that is started for it.

mod view;

pub(super) use view::from_in_words;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, ListAlignment, ListState, Subscription,
    Window, px,
};
use gypaete_client::{
    Decision, Document, Question, QuestionStep, ReadDecisionDocument, SessionId, SessionInfo,
    Status, WorktreeInfo,
};

use super::questions::box_inks;
use super::{Said, Workspace};
use crate::computers::computer_of;
use crate::describe;
use crate::places::{self, Place};
use crate::prose::{self, Block};
use crate::replies::{self, About, Choice, Replies, Sent};
use crate::status::Mark;
use crate::task_prompt::WorktreePrompt;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::workspace::others::Listing;
use crate::zoom;

/// How many projects a computer is asked for together.
const AT_ONCE: usize = 2;
/// What was read of a project is good enough for this long when the user
/// comes back to the window.
const FRESH: Duration = Duration::from_secs(60);

/// One decision that waits.
#[derive(Clone, Copy, Debug)]
pub(super) enum ToDecide<'a> {
    Asked(&'a Question),
    /// With its project, by the name the window gives it.
    Written(&'a str, &'a Decision),
}

/// What is written in the files of a project.
#[derive(Default)]
struct Written {
    listing: Listing,
    decisions: Vec<Decision>,
    /// How many files were not looked at.
    left_out: u64,
    /// When it was told the last time.
    read: Option<Instant>,
}

/// The decision that is open on the page.
struct Open {
    about: About,
    /// The project whose page it was opened from; `None` for that of all.
    within: Option<String>,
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
    /// By the name the window gives the project.
    written: HashMap<String, Written>,
    /// The projects that are still to be asked for.
    to_read: Vec<String>,
    replies: Replies,
    open: Option<Open>,
    /// An answer that a new agent is asked to write down, until its session is
    /// there: the user can still say no.
    starting: Option<Starting>,
}

struct Starting {
    about: About,
    choice: Choice,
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

    fn find(&self, about: &About) -> Option<&Decision> {
        let mut decisions = self.written.get(&about.project)?.decisions.iter();
        decisions.find(|decision| replies::key(decision) == about.key)
    }
}

/// Whether a question stands for what is written in a record: while it waits,
/// and once it is answered as long as the agent that asked is there to write
/// the answer down.
fn stands_for(question: &Question, is_there: impl Fn(&SessionId) -> bool) -> bool {
    match question.step {
        QuestionStep::Open => true,
        QuestionStep::Held(_)
        | QuestionStep::Written
        | QuestionStep::Taken
        | QuestionStep::InTerminal(_)
        | QuestionStep::ByHand => question.session.as_ref().is_some_and(is_there),
        _ => false,
    }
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
        let mut written: Vec<(&String, &Written)> = self.decisions.written.iter().collect();
        let order = places::repositories(&self.worktrees);
        written.sort_by_key(|(name, _)| order.iter().position(|known| known == name));
        for (name, written) in written.into_iter().filter(|(name, _)| is_in(name)) {
            let decisions = written.decisions.iter();
            let decisions = decisions.filter(|decision| self.is_still_to_decide(name, decision));
            waits.extend(decisions.map(|decision| ToDecide::Written(name, decision)));
        }
        waits
    }

    /// Whether what is written waits for the user: no agent asks it, and
    /// none was given its answer.
    fn is_still_to_decide(&self, project: &str, decision: &Decision) -> bool {
        let reply = self.decisions.replies.get(&About::new(project, decision));
        if reply.is_some_and(|reply| reply.sent.is_some()) {
            return false;
        }
        let is_there = |session: &SessionId| self.session(session).is_some();
        !self.questions.list.questions.iter().any(|question| {
            replies::is_about(&question.document, decision)
                && self.others.shown_as(&question.repository) == project
                && stands_for(question, is_there)
        })
    }

    /// How many decisions wait in a project.
    pub(super) fn decisions_in(&self, repository: &str) -> usize {
        self.to_decide(Some(self.others.shown_as(repository))).len()
    }

    /// How many files of a project, or of all, were not looked at.
    fn not_looked_at(&self, project: Option<&str>) -> u64 {
        let written = self.decisions.written.iter();
        let written = written.filter(|(name, _)| project.is_none_or(|project| project == *name));
        written.map(|(_, written)| written.left_out).sum()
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
                    let known = self.decisions.written.get(project);
                    let known = known.into_iter().flat_map(|written| &written.decisions);
                    let mut known =
                        known.filter(|decision| replies::is_about(&question.document, decision));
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
        let mut projects = self.home_projects();
        let worktrees = &self.worktrees;
        self.decisions
            .written
            .retain(|name, _| projects.contains(name));
        projects.retain(|project| {
            let its = |known: &&WorktreeInfo| known.repository == *project;
            let is_known = self.decisions.written.contains_key(project);
            computer_of(project) == computer
                && (!is_known || !before.iter().filter(its).eq(worktrees.iter().filter(its)))
        });
        self.read_decisions(projects, window, cx);
    }

    /// The user is back at the window: asks for what was read a while ago.
    pub(crate) fn read_old_decisions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mut projects = self.home_projects();
        projects.retain(|project| {
            let written = self.decisions.written.get(project);
            let read = written.and_then(|written| written.read);
            read.is_none_or(|read| now.saturating_duration_since(read) > FRESH)
        });
        self.read_decisions(projects, window, cx);
    }

    /// Has what is written in some projects asked for, each when it is its
    /// turn.
    pub(super) fn read_decisions(
        &mut self,
        projects: impl IntoIterator<Item = String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for project in projects {
            if !self.decisions.to_read.contains(&project) {
                self.decisions.to_read.push(project);
            }
        }
        self.read_next_decisions(window, cx);
    }

    fn read_next_decisions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut later = Vec::new();
        for project in std::mem::take(&mut self.decisions.to_read) {
            // What is known of one that cannot be asked for stays.
            if self.is_missing(&Place::new(&project, "")) || !self.answers(&project) {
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

    fn read_decisions_of(&mut self, project: String, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.decisions.written.entry(project.clone()).or_default();
        if !written.listing.begins() {
            return;
        }
        let daemons = self.daemons();
        let asked = project.clone();
        let reading = cx.background_spawn(async move { daemons.read_decisions(&asked) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // It was forgotten meanwhile: nothing is kept of it.
                let is_listed = this.worktree(&Place::new(&project, "")).is_some();
                let written = this.decisions.written.get_mut(&project);
                if let Some(written) = written.filter(|_| is_listed) {
                    if written.listing.ends() {
                        this.decisions.to_read.push(project.clone());
                    }
                    match read {
                        Ok(list) => {
                            written.decisions = list.decisions;
                            written.left_out = list.left_out;
                            written.read = Some(cx.background_executor().now());
                            this.settle_replies(&project);
                            this.give_replies(window, cx);
                        }
                        // What agents ask is there all the same.
                        Err(error) if error.is_unsupported() => {
                            written.read = Some(cx.background_executor().now());
                        }
                        Err(error) => {
                            let why = describe(&error);
                            log::warn!("what is to be decided in {project} is not read: {why}");
                        }
                    }
                }
                this.read_next_decisions(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets go of what was answered to what no longer waits. What waits still
    /// though the agent that was given the answer ended its turn is to be
    /// decided again: it did not write it down.
    fn settle_replies(&mut self, project: &str) {
        let Some(written) = self.decisions.written.get(project) else {
            return;
        };
        // What is not there may be in what was not looked at.
        let is_whole = written.left_out == 0;
        let keys: Vec<String> = written.decisions.iter().map(replies::key).collect();
        let sessions = &self.sessions;
        let works = |id: &SessionId| {
            let mut working = sessions.iter().filter(|tab| tab.status == Status::Working);
            working.any(|tab| tab.id == *id)
        };
        self.decisions.replies.retain(|about, reply| {
            if about.project != project {
                return true;
            }
            if !keys.contains(&about.key) {
                return !is_whole;
            }
            // It may have begun again since.
            !reply
                .sent
                .as_ref()
                .is_some_and(|sent| sent.over && !works(&sent.to))
        });
    }

    // --------------------------------------------------- Opening, closing

    /// Opens a decision that is written: on the page of the project that is
    /// shown, or on that of all of them.
    pub(super) fn open_decision(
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
        let reply = self.decisions.replies.get(&about);
        let wrote = reply.is_some_and(|reply| !reply.words.is_empty());
        self.decisions.open = Some(Open {
            about,
            within,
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

    /// Shows where an answer is written, with what was written there before.
    fn write_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inks = box_inks(self.look(window, cx));
        let Some(open) = &self.decisions.open else {
            return;
        };
        let about = open.about.clone();
        let reply = self.decisions.replies.get(&about);
        let before = reply.map_or("", |reply| reply.words.as_str()).to_owned();
        let words = cx.new(|cx| TextBox::new(&before, "Your answer", inks, cx));
        let subscription =
            cx.subscribe_in(&words, window, move |this, words, event, window, cx| {
                match event {
                    TextBoxEvent::Changed => {
                        let words = words.read(cx).text().to_owned();
                        this.decisions.keep_words(&about, words);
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
        let Some(decision) = self.decisions.find(&about) else {
            return;
        };
        let read = ReadDecisionDocument {
            repository: about.project.clone(),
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
    /// where the decision is written.
    fn agent_for(&self, project: &str, decision: &Decision) -> Option<&SessionInfo> {
        let is_on_it = |tab: &&SessionInfo| {
            let place = Place::of(tab);
            let on_topic = !decision.topic.is_empty()
                && self.name_of_topic_at(project, &place).as_ref() == Some(&decision.topic);
            let where_it_is =
                !decision.worktree.is_empty() && place == Place::new(project, &decision.worktree);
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
                (matters, tab.status_unix_ms)
            })
    }

    /// The user decided what is open. It goes to the agent that is on it, or
    /// to one that they are asked to start.
    fn decide(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.decisions.open else {
            return;
        };
        open.trouble = None;
        let about = open.about.clone();
        let Some(decision) = self.decisions.find(&about).cloned() else {
            return;
        };
        let reply = self.decisions.replies.get(&about);
        let words = reply.map_or("", |reply| reply.words.trim()).to_owned();
        if choice == Choice::Words && words.is_empty() {
            return;
        }
        let agent = self.agent_for(&about.project, &decision);
        if let Some(to) = agent.map(|tab| tab.id.clone()) {
            let reply = self.decisions.replies.entry(about).or_default();
            reply.sent = Some(Sent {
                choice,
                to,
                given: false,
                over: false,
            });
            window.focus(&self.focus_handle, cx);
            self.give_replies(window, cx);
            cx.notify();
            return;
        }
        if !self.answers(&about.project) {
            self.reach_again(&about.project, window, cx);
            return;
        }
        let Some(runs) = self.agent_to_start(&about.project) else {
            let refusal = Said::Refusal {
                what: "Your answer is kept, and is not given yet".to_owned(),
                why: "no agent is on it, and none that can be started here takes a request"
                    .to_owned(),
            };
            self.say(refusal, window, cx);
            return;
        };
        let branch = self.branch_for(&about.project, &decision);
        let request = replies::request(&decision, choice, &words);
        let prompt =
            WorktreePrompt::new(about.project.clone(), runs, &branch).asking(request.clone());
        self.prompt = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.naming = Some(prompt);
        self.decisions.starting = Some(Starting {
            about,
            choice,
            request,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// The branch an agent is started on for an answer: the one that has it,
    /// if it is on one.
    fn branch_for(&self, project: &str, decision: &Decision) -> String {
        let place = Place::new(project, &decision.worktree);
        let there = self.worktree(&place).filter(|_| place.is_attached());
        there
            .map(|known| known.branch.clone())
            .filter(|branch| !branch.is_empty())
            .unwrap_or_else(|| replies::branch(decision))
    }

    /// A session is there: if it is the one that was being started for an
    /// answer, its agent has it.
    pub(super) fn note_who_has_the_answer(&mut self, info: &SessionInfo) {
        let is_it = |starting: &mut Starting| info.args.last() == Some(&starting.request);
        let Some(starting) = self.decisions.starting.take_if(is_it) else {
            return;
        };
        let reply = self.decisions.replies.entry(starting.about).or_default();
        reply.sent = Some(Sent {
            choice: starting.choice,
            to: info.id.clone(),
            given: true,
            over: false,
        });
    }

    /// Something changed in a session: gives its agent the answers that
    /// waited for it to be at rest. One whose session is gone is taken back.
    pub(super) fn give_replies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Which sessions are gone is not known while a daemon is away.
        let mut gone = Vec::new();
        let mut now = Vec::new();
        for (about, reply) in &self.decisions.replies {
            let Some(sent) = &reply.sent else {
                continue;
            };
            match self.session(&sent.to) {
                None if self.answers(sent.to.as_str()) => gone.push(about.clone()),
                Some(tab) if !sent.given && tab.is_at_rest() && self.can_be_told(tab) => {
                    now.push((about.clone(), sent.clone()));
                }
                // What stopped is not there to be told.
                Some(tab) if !sent.given && (tab.stopped || tab.exit.is_some()) => {
                    gone.push(about.clone());
                }
                _ => {}
            }
        }
        for about in gone {
            let Some(reply) = self.decisions.replies.get_mut(&about) else {
                continue;
            };
            let was_given = reply.sent.take().is_some_and(|sent| sent.given);
            // What was written is there to be given to another one, unless
            // it was given.
            if was_given || reply.words.is_empty() {
                self.decisions.replies.remove(&about);
            }
        }
        for (about, sent) in now {
            self.give(about, sent, window, cx);
        }
    }

    fn give(&mut self, about: About, sent: Sent, window: &mut Window, cx: &mut Context<Self>) {
        let decision = self.decisions.find(&about).cloned();
        let reply = self.decisions.replies.get_mut(&about);
        let (Some(decision), Some(reply)) = (decision, reply) else {
            return;
        };
        let (line, besides) = replies::message(&decision, sent.choice, &reply.words);
        // Said now, so that it is not given twice.
        reply.sent = Some(Sent {
            given: true,
            ..sent.clone()
        });
        let daemons = self.daemons();
        let to = sent.to.clone();
        let giving = cx.background_spawn(async move { daemons.tell_agent(&to, &line, &besides) });
        cx.spawn_in(window, async move |this, cx| {
            let Err(error) = giving.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let why = describe(&error);
                // It began something else just before: the answer waits.
                let works = this
                    .session(&sent.to)
                    .is_some_and(|tab| !tab.is_at_rest() && !tab.stopped && tab.exit.is_none());
                if let Some(reply) = this.decisions.replies.get_mut(&about) {
                    reply.sent = works.then_some(sent);
                }
                if works {
                    cx.notify();
                    return;
                }
                let open = this.decisions.open.as_mut();
                match open.filter(|open| open.about == about) {
                    Some(open) => open.trouble = Some(why),
                    None => {
                        let what = "Your answer was not given, and is kept".to_owned();
                        this.say(Said::Refusal { what, why }, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes back an answer that its agent was not given yet.
    fn take_back(&mut self, cx: &mut Context<Self>) {
        let open = self.decisions.open.as_ref();
        let Some(about) = open.map(|open| open.about.clone()) else {
            return;
        };
        if let Some(reply) = self.decisions.replies.get_mut(&about) {
            reply.sent.take_if(|sent| !sent.given);
        }
        cx.notify();
    }

    /// The agent of a session ended its turn: what it did with an answer can
    /// be read. `before` is what it was doing.
    pub(super) fn note_what_was_decided(&mut self, before: Option<Status>, info: &SessionInfo) {
        let ended = matches!(info.status, Status::Idle | Status::Done);
        if !ended || !matches!(before, Some(Status::Working)) {
            return;
        }
        for reply in self.decisions.replies.values_mut() {
            let sent = reply.sent.as_mut();
            if let Some(sent) = sent.filter(|sent| sent.given && sent.to == info.id) {
                sent.over = true;
            }
        }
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

    #[cfg(test)]
    pub(crate) fn replies_kept(&self) -> &Replies {
        &self.decisions.replies
    }

    /// The decision that is open, in words.
    #[cfg(test)]
    pub(crate) fn decision_open(&self) -> Option<String> {
        let open = self.decisions.open.as_ref()?;
        self.decisions.find(&open.about).map(replies::asked)
    }

    #[cfg(test)]
    pub(crate) fn is_decision_document_read(&self) -> bool {
        let open = self.decisions.open.as_ref();
        let reading = open.and_then(|open| open.reading.as_ref());
        reading.is_some_and(|reading| matches!(reading.text, Some(Ok(_))))
    }
}

impl Decisions {
    fn keep_words(&mut self, about: &About, words: String) {
        let reply = self.replies.entry(about.clone()).or_default();
        reply.words = words;
        if reply.words.is_empty() && reply.sent.is_none() {
            self.replies.remove(about);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_stands_for_its_record_while_its_answer_can_be_written_down() {
        let question = |step: QuestionStep| Question {
            session: Some(SessionId::new("1")),
            step,
            ..Question::default()
        };
        let stands = |step: QuestionStep, there: bool| stands_for(&question(step), |_| there);
        assert!(stands(QuestionStep::Open, false));
        assert!(stands(QuestionStep::Taken, true));
        assert!(!stands(QuestionStep::Taken, false));
        assert!(!stands(QuestionStep::PutAway, true));
        assert!(!stands(QuestionStep::Withdrawn(String::new()), true));
    }
}
