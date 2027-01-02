//! The topics of a project on its page (ADR 0066): what is known of them, put
//! together with the agents that are on them, and what is said of each.
//!
//! What a topic is comes with the overview the daemon tells; whether an agent
//! is on it comes from the sessions the window follows. Both change by events,
//! and the picture is only made again when one of them did.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Context, ScrollHandle, Window, point};
use gypaete_client::{SessionInfo, TopicFiles, WorktreeInfo};
use gypaete_topics::first_request;
use gypaete_topics::layout::{CARD, GUTTER, Layout, Way};
use gypaete_topics::roadmap::{self, Known, Live, Roadmap, Standing, State};
use gypaete_topics::{Kind, Stage, Topic, Try};

use super::{SECTIONS, Section, Told};
use crate::menu::{self, Action, Runs};
use crate::places::Place;
use crate::prose::{self, Block};
use crate::status::Mark;
use crate::task_prompt::WorktreePrompt;
use crate::workspace::Workspace;
use crate::zoom::px;

/// What the page keeps of the topics of a project.
#[derive(Default)]
pub(super) struct Topics {
    /// `None` when its daemon does not tell of topics.
    known: Option<Vec<Known>>,
    /// How many files were left out.
    pub(super) left_out: u64,
    /// The topic that is looked at, by name.
    chosen: Option<String>,
    /// All that the one that is looked at says is shown, where what there
    /// is to try comes first.
    pub(super) more: bool,
    /// What is finished or put aside is shown too.
    pub(super) unfolded: bool,
    /// How far the graph, or the board, is scrolled sideways.
    pub(super) across: ScrollHandle,
    drawn: RefCell<Option<(Asked, Rc<Picture>)>>,
}

/// What a picture was made for: it is made again once this is another one.
#[derive(PartialEq)]
struct Asked {
    live: HashMap<String, Live>,
    unfolded: bool,
    columns: usize,
}

/// Where the topics stand, and where each is on the graph.
pub(super) struct Picture {
    pub(super) roadmap: Roadmap,
    /// Those that the graph and the board show.
    pub(super) shown: Vec<usize>,
    pub(super) layout: Layout,
}

impl Topics {
    pub(super) fn take(&mut self, told: Option<&TopicFiles>) {
        self.left_out = told.map_or(0, |told| told.left_out);
        let known = told.map(|told| {
            let files = told.files.iter();
            roadmap::gather(files.map(|it| (it.name.as_str(), it.branch.as_str(), &*it.text)))
        });
        if known != self.known {
            self.known = known;
            self.drawn.take();
        }
    }

    /// What they are called. `None` when that is not known.
    pub(super) fn names(&self) -> Option<Vec<String>> {
        let known = self.known.as_ref()?.iter();
        Some(known.map(|topic| topic.name.clone()).collect())
    }

    /// One that was not among those of `before`, when that was known.
    pub(super) fn added_to(&self, before: Option<&[String]>) -> Option<String> {
        let before = before?;
        self.names()?
            .into_iter()
            .find(|name| !before.contains(name))
    }

    /// Whether there is any. Not known is none.
    pub(super) fn are_there(&self) -> bool {
        self.known.as_ref().is_some_and(|known| !known.is_empty())
    }

    /// Whether the daemon said that there is none.
    pub(super) fn are_none(&self) -> bool {
        self.known.as_ref().is_some_and(Vec::is_empty) && self.left_out == 0
    }

    /// A topic as the page shows it: what the first branch made of it, or
    /// main.
    pub(super) fn shown(&self, name: &str) -> Option<&Topic> {
        let mut known = self.known.iter().flatten();
        let known = known.find(|topic| topic.name == name)?;
        let branch = known.branches.first().map(|(_, topic)| topic);
        branch.or(known.main.as_ref())
    }

    /// What there is to try, in main and on each branch, with the name of its
    /// topic. `None` when not all is known.
    pub(super) fn all_to_try(&self) -> Option<Vec<(&str, &Try)>> {
        let known = self.known.as_ref().filter(|_| self.left_out == 0)?;
        let tries = known.iter().flat_map(|known| {
            let branches = known.branches.iter().map(|(_, topic)| topic);
            let versions = known.main.iter().chain(branches);
            let tries = versions.flat_map(|topic| topic.tries());
            tries.map(|what| (known.name.as_str(), what))
        });
        Some(tries.collect())
    }

    /// The topic a worktree is for, if it is for one.
    pub(super) fn of_worktree(&self, worktree: &WorktreeInfo) -> Option<&Known> {
        let known = self.known.as_deref()?;
        roadmap::topic_of_worktree(known, &worktree.branch, &worktree.topic)
    }
}

/// So many columns of the graph are seen at once in this room.
fn columns_in(room: f32) -> usize {
    let columns = (room + GUTTER) / (CARD.0 + GUTTER);
    // Rounded down, and never out of what a number of columns can be.
    (1..64)
        .rev()
        .find(|count| *count as f32 <= columns)
        .unwrap_or(1)
}

pub(super) fn things(count: usize, one: &str, several: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { several })
}

/// The few words of a card: `doing` is what its agent told of itself.
pub(super) fn state_in_words(topic: &Standing, doing: Option<&str>) -> String {
    let steps = topic.topic.steps().len();
    let done = topic.topic.done();
    match topic.state {
        State::Working => doing.unwrap_or("An agent is on it").to_owned(),
        State::Waiting => "Waits for you".to_owned(),
        State::Ready => match topic.stage {
            None | Some(Stage::Idea) => "Can start".to_owned(),
            _ => "Can go on".to_owned(),
        },
        State::Missing(count) => things(count, "thing missing", "things missing"),
        // In the project, and yet not finished: what is left is to use it.
        State::Trial if done < steps => format!("Being tried · {done} of {steps}"),
        State::Trial => "Being tried".to_owned(),
        State::Shipped => "Shipped".to_owned(),
        State::Paused => "Put aside".to_owned(),
        State::Dropped => "Dropped".to_owned(),
    }
}

/// The same for a topic that has something to decide.
pub(super) fn to_decide_in_words(decision: &str) -> String {
    format!("To decide: {decision}")
}

/// What the page says of an agent that works or waits. What it waits for is
/// not said: it can be a command, and it is above, where one answers.
pub(super) fn agent_in_words(mark: Mark, doing: Option<&str>) -> &str {
    match (mark, doing) {
        (Mark::Waiting, _) => "Waits for you",
        (_, Some(doing)) => doing,
        (_, None) => "At work",
    }
}

/// What the topic that is looked at is waiting for, in a sentence. It can have
/// an agent that is at rest.
pub(super) fn head_in_words(topic: &Standing, has_agent: bool) -> String {
    match (topic.state, topic.missing.is_empty()) {
        (State::Working, _) => "An agent is on it".to_owned(),
        (State::Waiting, _) => "Its agent waits for you".to_owned(),
        (State::Missing(_), _) => "To finish first, in this order:".to_owned(),
        (State::Ready, _) if has_agent => "Nothing is missing, and its agent is at rest".to_owned(),
        (State::Ready, _) => match topic.stage {
            None | Some(Stage::Idea) => "Nothing is missing: it can start".to_owned(),
            _ => "Nothing is missing, and no agent is on it".to_owned(),
        },
        (State::Trial, _) if topic.topic.done() < topic.topic.steps().len() => {
            "In the project, being tried in real use before it is finished".to_owned()
        }
        (State::Trial, _) => "In the project, being tried in real use".to_owned(),
        (State::Shipped, _) => "Finished".to_owned(),
        (State::Paused, true) => "Put aside for now".to_owned(),
        (State::Paused, false) => "Put aside for now. To finish before it:".to_owned(),
        (State::Dropped, _) => "It will not be done".to_owned(),
    }
}

pub(super) fn stage_in_words(stage: Stage) -> &'static str {
    match stage {
        Stage::Idea => "Idea",
        Stage::Design => "Design",
        Stage::Prototype => "Prototype",
        Stage::Development => "Development",
        Stage::Trial => "Trial",
        Stage::Shipped => "Shipped",
        Stage::Paused => "Put aside",
        Stage::Dropped => "Dropped",
    }
}

fn kind_in_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Feature => "a feature",
        Kind::Look => "how something looks",
        Kind::Fix => "a fix",
        Kind::Study => "a study",
        Kind::Maintenance => "maintenance",
    }
}

/// What its file says of it, and which file that is.
pub(super) fn facts_in_words(topic: &Standing) -> String {
    let mut facts = Vec::new();
    match topic.stage {
        Some(stage) => facts.push(stage_in_words(stage).to_owned()),
        None => facts.push(match topic.topic.stage_as_written() {
            "" => "No stage".to_owned(),
            word => format!("Its stage, \u{201c}{word}\u{201d}, is not one Gypaete knows"),
        }),
    }
    if let Some(stage) = topic.once_merged {
        facts.push(format!(
            "{} once it is merged",
            stage_in_words(stage).to_lowercase()
        ));
    }
    facts.extend(
        topic
            .topic
            .kind()
            .map(|kind| kind_in_words(kind).to_owned()),
    );
    facts.extend(match topic.topic.lasting() {
        Some(true) => Some("meant to last".to_owned()),
        Some(false) => Some("not meant to last".to_owned()),
        None => None,
    });
    if let Some(branch) = &topic.from {
        facts.push(if topic.only_on_a_branch {
            format!("only on the branch {branch} yet")
        } else {
            format!("as the branch {branch} has it")
        });
    }
    facts.join(" · ")
}

/// What is under the title of the project, in one sentence. Nothing when there
/// is nothing to say.
pub(super) fn summary_in_words(at_work: usize, waits: &str, roadmap: &Roadmap) -> String {
    let ready = |starts: bool| {
        let topics = roadmap.topics.iter();
        let ready = topics.filter(|topic| topic.state == State::Ready);
        ready
            .filter(|topic| matches!(topic.stage, None | Some(Stage::Idea)) == starts)
            .count()
    };
    let mut parts = Vec::new();
    if at_work > 0 {
        parts.push(things(at_work, "agent at work", "agents at work"));
    }
    let (starts, goes_on) = (ready(true), ready(false));
    if starts > 0 {
        parts.push(things(starts, "topic can start", "topics can start"));
    }
    if goes_on > 0 {
        parts.push(match starts {
            0 => things(goes_on, "topic can go on", "topics can go on"),
            _ => format!("{goes_on} can go on"),
        });
    }
    let sentences = [waits.to_owned(), parts.join(", ")];
    let sentences = sentences.into_iter().filter(|words| !words.is_empty());
    let sentences: Vec<String> = sentences.map(|words| format!("{words}.")).collect();
    sentences.join(" ")
}

/// The columns of the board, each with the topics that are there.
pub(super) fn board_columns(picture: &Picture, unfolded: bool) -> Vec<(Stage, Vec<usize>)> {
    let stages = [
        Stage::Idea,
        Stage::Design,
        Stage::Prototype,
        Stage::Development,
        Stage::Trial,
        Stage::Shipped,
        Stage::Paused,
        Stage::Dropped,
    ];
    let topics = &picture.roadmap.topics;
    let columns = stages.into_iter().map(|stage| {
        // What has no stage that is known has everything ahead of it.
        let there = |at: &usize| topics[*at].stage.unwrap_or(Stage::Idea) == stage;
        (stage, (0..topics.len()).filter(there).collect::<Vec<_>>())
    });
    columns
        .filter(|(stage, there)| match stage {
            Stage::Shipped | Stage::Paused | Stage::Dropped => unfolded && !there.is_empty(),
            // A step that few projects take.
            Stage::Prototype => !there.is_empty(),
            _ => true,
        })
        .collect()
}

/// What of the topics is not shown, in words. Nothing when all are.
pub(super) fn folded_in_words(picture: &Picture, shown: &[usize]) -> Option<String> {
    let count = |stage: Stage| {
        let topics = picture.roadmap.topics.iter().enumerate();
        let theirs = topics.filter(|(at, topic)| topic.stage == Some(stage) && !shown.contains(at));
        theirs.count()
    };
    let parts: Vec<String> = [
        (Stage::Shipped, "shipped"),
        (Stage::Paused, "put aside"),
        (Stage::Dropped, "dropped"),
    ]
    .into_iter()
    .map(|(stage, word)| (count(stage), word))
    .filter(|(count, _)| *count > 0)
    .map(|(count, word)| format!("{count} {word}"))
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What a topic is for.
pub(super) fn goal_of(topic: &Standing) -> Vec<Block> {
    prose::readme("goal.md", topic.topic.goal())
}

/// The text of a topic below what it is for, without its steps.
pub(super) fn text_of(topic: &Standing) -> Vec<Block> {
    prose::readme("topic.md", &topic.topic.rest())
}

impl Workspace {
    /// The agents that are on each topic of a project, by the name of the
    /// topic, on every computer.
    pub(super) fn agents_on_topics(
        &self,
        project: &str,
        topics: &Topics,
    ) -> HashMap<String, Vec<&SessionInfo>> {
        let mut found: HashMap<String, Vec<&SessionInfo>> = HashMap::new();
        for tab in self.agents_of_project(project) {
            let worktree = self.worktree(&Place::of(tab));
            if let Some(topic) = worktree.and_then(|known| topics.of_worktree(known)) {
                found.entry(topic.name.clone()).or_default().push(tab);
            }
        }
        found
    }

    /// The tabs of a project, on every computer, that run an agent.
    pub(in crate::workspace) fn agents_of_project(
        &self,
        project: &str,
    ) -> impl Iterator<Item = &SessionInfo> {
        let shown = self.others.shown_as(project).to_owned();
        self.sessions.iter().filter(move |tab| {
            self.others.shown_as(&tab.repository) == shown
                && tab.status != gypaete_client::Status::None
        })
    }

    /// Where the topics of a project stand now. `None` when it has none.
    pub(super) fn picture_of(&self, project: &str, told: &Told, room: f32) -> Option<Rc<Picture>> {
        let topics = &told.topics;
        let known = topics.known.as_ref().filter(|known| !known.is_empty())?;
        let mut live = HashMap::new();
        for (name, tabs) in self.agents_on_topics(project, topics) {
            let of_tab = |tab: &&SessionInfo| match self.mark_of_tab(tab) {
                Mark::Waiting => Live::Waiting,
                Mark::Working => Live::Working,
                _ => Live::Nobody,
            };
            live.insert(name, tabs.iter().map(of_tab).max().unwrap_or_default());
        }
        let asked = Asked {
            live,
            unfolded: topics.unfolded,
            columns: columns_in(room),
        };
        let mut drawn = topics.drawn.borrow_mut();
        if let Some((for_what, picture)) = &*drawn
            && *for_what == asked
        {
            return Some(Rc::clone(picture));
        }
        let roadmap = Roadmap::new(known, &asked.live);
        let shown = if asked.unfolded {
            (0..roadmap.topics.len()).collect()
        } else {
            roadmap.open()
        };
        let layout = Layout::new(&roadmap, &shown, asked.columns);
        let picture = Rc::new(Picture {
            roadmap,
            shown,
            layout,
        });
        *drawn = Some((asked, Rc::clone(&picture)));
        Some(picture)
    }

    /// The topic that is looked at: the one the user chose, or else the one
    /// that matters the most. It is settled when the topics are told, so as
    /// not to change under the eyes of the user.
    pub(super) fn chosen_topic(told: &Told, picture: &Picture) -> Option<usize> {
        let chosen = told.topics.chosen.as_deref();
        chosen
            .and_then(|name| picture.roadmap.find(name))
            .or_else(|| first_to_look_at(picture))
    }

    /// Settles which topic is looked at, once they are told.
    pub(super) fn settle_the_topic(&mut self, project: &str) {
        let Some(told) = self.projects.told.get(project) else {
            return;
        };
        let room = self.room_of_topics();
        let chosen = self.picture_of(project, told, room).and_then(|picture| {
            let at = Self::chosen_topic(told, &picture)?;
            Some(picture.roadmap.topics[at].name.clone())
        });
        if let Some(told) = self.projects.told.get_mut(project) {
            told.topics.chosen = chosen;
        }
    }

    pub(crate) fn choose_topic(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if let Some(told) = self.projects.told.get_mut(&project) {
            told.topics.chosen = Some(name.to_owned());
            told.topics.more = false;
            // What is said of it can be longer or shorter.
            told.remeasure(Section::Topic);
        }
        cx.notify();
    }

    /// The page was told of its topics, of which one may be `added`. The one
    /// the user had their agent write is looked at, and scrolled to. What the
    /// agent did can be heard of after the page was told for another reason.
    pub(super) fn look_for_a_new_topic(
        &mut self,
        added: Option<String>,
        again: bool,
        cx: &mut Context<Self>,
    ) {
        let conversation = &mut self.projects.conversation;
        if added.is_some() {
            conversation.added = added;
        }
        if !conversation.looks_for_topics {
            return;
        }
        conversation.looks_for_topics = again;
        let added = conversation.added.take();
        let (Some(name), Some(project)) = (added, self.project_open().map(str::to_owned)) else {
            return;
        };
        let name = name.as_str();
        self.choose_topic(name, cx);
        let told = self.projects.told.get(&project);
        let picture = told.and_then(|told| self.picture_of(&project, told, self.room_of_topics()));
        if let Some(picture) = picture
            && let Some(at) = picture.roadmap.find(name)
        {
            self.reveal_topic(&project, &picture, at);
        }
    }

    pub(super) fn unfold_topics(&mut self, unfolded: bool, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if let Some(told) = self.projects.told.get_mut(&project) {
            told.topics.unfolded = unfolded;
            told.remeasure(Section::Topics);
        }
        cx.notify();
    }

    /// Shows the topics as a board, or as a graph.
    pub(super) fn show_board(&mut self, board: bool, cx: &mut Context<Self>) {
        self.projects.board = board;
        if let Some(project) = self.project_open().map(str::to_owned)
            && let Some(told) = self.projects.told.get_mut(&project)
        {
            told.topics.across.set_offset(point(px(0.), px(0.)));
            told.remeasure(Section::Topics);
        }
        cx.notify();
    }

    /// The agent of a topic to go to: one that waits for the user, then one
    /// that works, then the one that did something last.
    pub(super) fn agent_on_topic(
        &self,
        project: &str,
        told: &Told,
        name: &str,
    ) -> Option<&SessionInfo> {
        let mut on = self.agents_on_topics(project, &told.topics);
        on.remove(name)?.into_iter().max_by_key(|tab| {
            let matters = match self.mark_of_tab(tab) {
                Mark::Waiting => 2,
                Mark::Working => 1,
                _ => 0,
            };
            (matters, tab.status_unix_ms)
        })
    }

    /// What the agents on each topic are doing, by the name of the topic, for
    /// those that tell.
    pub(super) fn doing_on_topics(&self, project: &str, told: &Told) -> HashMap<String, String> {
        let on = self.agents_on_topics(project, &told.topics).into_iter();
        on.filter_map(|(name, tabs)| {
            let last = tabs.iter().filter_map(|tab| self.doing(tab)).next();
            Some((name, last?.to_owned()))
        })
        .collect()
    }

    /// The title of the topic a working tree is about.
    pub(super) fn topic_of(&self, told: &Told, place: &Place) -> Option<String> {
        let worktree = self.worktree(place).filter(|_| place.is_attached())?;
        let known = told.topics.of_worktree(worktree)?;
        let topic = known.branches.first().map(|(_, topic)| topic);
        let title = topic.or(known.main.as_ref())?.title();
        Some(if title.is_empty() {
            known.name.clone()
        } else {
            title.to_owned()
        })
    }

    /// The name of the topic a working tree is about. Where the topics were
    /// not read, a branch works on the one of its name.
    pub(in crate::workspace) fn name_of_topic_at(
        &self,
        project: &str,
        place: &Place,
    ) -> Option<String> {
        let worktree = self.worktree(place).filter(|_| place.is_attached())?;
        let told = self.projects.told.get(project);
        match told.filter(|told| told.topics.known.is_some()) {
            Some(told) => Some(told.topics.of_worktree(worktree)?.name.clone()),
            None if !worktree.topic.is_empty() => Some(worktree.topic.clone()),
            None => Some(worktree.branch.replace('/', "-")),
        }
    }

    /// The agent that would be started on a topic, if one can be with a first
    /// request.
    pub(in crate::workspace) fn agent_to_start(&self, project: &str) -> Option<Runs> {
        let agents = self.agents_of(project);
        let Action::NewWorktree { runs, .. } = menu::new_worktree(project, agents) else {
            return None;
        };
        let program = runs.program();
        let known = agents
            .iter()
            .find(|agent| Some(&agent.program) == program.first())?;
        known.takes_a_request.then_some(runs)
    }

    /// The branch whose text of a topic is the one that is shown. `None` for
    /// the one of main.
    pub(in crate::workspace) fn branch_shown_of(
        &self,
        project: &str,
        topic: &str,
    ) -> Option<String> {
        let mut known = self
            .projects
            .told
            .get(project)?
            .topics
            .known
            .iter()
            .flatten();
        let known = known.find(|known| known.name == topic)?;
        known.branches.first().map(|(branch, _)| branch.clone())
    }

    /// Whether the computer of a project is known not to have a topic. One that
    /// was not asked, or that does not tell of topics, is not.
    pub(crate) fn lacks_topic(&self, repository: &str, name: &str) -> bool {
        let told = self.projects.told.get(repository);
        let known = told.and_then(|told| told.topics.known.as_ref());
        known.is_some_and(|known| known.iter().all(|topic| topic.name != name))
    }

    /// Whether the computer of a project was asked for its topics, and did not
    /// answer yet.
    pub(in crate::workspace) fn reads_topics(&self, repository: &str) -> bool {
        let told = self.projects.told.get(repository);
        told.is_some_and(|told| told.listing.is_busy())
    }

    /// Whether it is not known yet if the computer of a project has a topic:
    /// it is being asked for the first time. Nothing is started on a topic
    /// there before. Once it answered, it is asked again behind what is known.
    pub(in crate::workspace) fn waits_for_topics(&self, repository: &str) -> bool {
        let told = self.projects.told.get(repository);
        told.is_some_and(|told| told.topics.known.is_none() && told.listing.is_busy())
    }

    /// Asks what to call the worktree for a topic, with its name and what its
    /// agent will be asked first: nothing starts until the user agrees.
    pub(super) fn ask_to_start(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        // On this computer, unless no agent can be asked there.
        let Some(there) = self.where_to_start(&project) else {
            return;
        };
        let Some(runs) = self.agent_to_start(&there) else {
            return;
        };
        let known = self.projects.told.get(&project).and_then(|told| {
            let mut known = told.topics.known.iter().flatten();
            known.find(|topic| topic.name == name)
        });
        let Some(known) = known else {
            return;
        };
        let topic = known.branches.first().map(|(_, topic)| topic);
        let topic = topic.or(known.main.as_ref());
        // The branch that is on it already goes on with it.
        let branch = known.branches.first().map(|(branch, _)| branch.as_str());
        let title = topic
            .map(|topic| topic.title())
            .filter(|title| !title.is_empty());
        let request = first_request(name, title.unwrap_or(name), false);
        let goes_on_with = branch.map(|branch| (project.clone(), branch.to_owned()));
        let mut prompt = WorktreePrompt::new(there.clone(), runs, branch.unwrap_or(name))
            .asking(request)
            .on_topic(name.to_owned());
        prompt.goes_on_with = goes_on_with;
        if there != project {
            self.read_project(there, window, cx);
        }
        self.ask_for_a_worktree(prompt, window, cx);
    }

    /// Asks what to call the worktree of an agent that is asked something as
    /// it starts.
    pub(super) fn ask_for_a_worktree(
        &mut self,
        prompt: WorktreePrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.naming = Some(prompt);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Takes a key for the topics: the arrows go from one to another, and
    /// Enter does what the button of the chosen one does. Returns whether it
    /// was one.
    pub(in crate::workspace) fn topics_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(project) = self.project_shown().map(str::to_owned) else {
            return false;
        };
        let Some(told) = self.projects.told.get(&project) else {
            return false;
        };
        let Some(picture) = self.picture_of(&project, told, self.room_of_topics()) else {
            return false;
        };
        let chosen = Self::chosen_topic(told, &picture);
        let way = match key {
            "left" => Way::Left,
            "right" => Way::Right,
            "up" => Way::Up,
            "down" => Way::Down,
            "enter" => {
                let Some(topic) = chosen.map(|at| &picture.roadmap.topics[at]) else {
                    return false;
                };
                let agent = self.agent_on_topic(&project, told, &topic.name);
                if let Some(session) = agent.map(|tab| tab.id.clone()) {
                    self.select(session, window, cx);
                } else if topic.state == State::Ready {
                    self.ask_to_start(&topic.name, window, cx);
                }
                return true;
            }
            _ => return false,
        };
        let next = if self.projects.board {
            let columns = board_columns(&picture, told.topics.unfolded);
            next_on_board(&columns, chosen, way)
        } else {
            picture.layout.next(chosen, way)
        };
        if let Some(next) = next {
            self.choose_topic(&picture.roadmap.topics[next].name, cx);
            self.reveal_topic(&project, &picture, next);
        }
        true
    }

    /// Scrolls to a topic that is not seen whole.
    fn reveal_topic(&self, project: &str, picture: &Picture, at: usize) {
        let Some(told) = self.projects.told.get(project) else {
            return;
        };
        let across = &told.topics.across;
        let row = SECTIONS.iter().position(|it| *it == Section::Topics);
        let card = picture.layout.cards.iter().find(|card| card.topic == at);
        if self.projects.board {
            let columns = board_columns(picture, told.topics.unfolded);
            if let Some(column) = columns.iter().position(|(_, there)| there.contains(&at)) {
                across.scroll_to_item(column);
            }
            return;
        }
        let Some(card) = card else {
            return;
        };
        let seen = across.bounds();
        let offset = across.offset();
        let (left, right) = (px(card.left) + offset.x, px(card.left + CARD.0) + offset.x);
        let to = if left < px(0.) {
            -px(card.left)
        } else if right > seen.size.width {
            seen.size.width - px(card.left + CARD.0)
        } else {
            offset.x
        };
        across.set_offset(point(to, offset.y));
        // The graph is higher than what is seen of it, on a small screen.
        let viewport = told.rows.viewport_bounds();
        let place = row.and_then(|row| told.rows.bounds_for_item(row));
        if place.is_some() && viewport.size.height > px(0.) {
            let top = seen.top() + px(card.top);
            let bottom = top + px(CARD.1);
            let margin = px(12.);
            if top < viewport.top() + margin {
                told.rows.scroll_by(top - viewport.top() - margin);
            } else if bottom > viewport.bottom() - margin {
                told.rows.scroll_by(bottom - viewport.bottom() + margin);
            }
        }
    }

    /// The session a line of "At work now" goes to, and those there are: each
    /// agent that works or waits for the user, on every computer.
    pub(super) fn at_work(&self, project: &str) -> Vec<&SessionInfo> {
        let mut tabs: Vec<&SessionInfo> = self
            .agents_of_project(project)
            .filter(|tab| matches!(self.mark_of_tab(tab), Mark::Working | Mark::Waiting))
            .collect();
        tabs.sort_by_key(|tab| (self.mark_of_tab(tab) != Mark::Waiting, tab.created_unix_ms));
        tabs
    }

    /// The name of the topic that is looked at.
    #[cfg(test)]
    pub(crate) fn topic_shown(&self) -> Option<String> {
        let project = self.project_shown()?;
        let told = self.projects.told.get(project)?;
        let picture = self.picture_of(project, told, self.room_of_topics())?;
        let at = Self::chosen_topic(told, &picture)?;
        Some(picture.roadmap.topics[at].name.clone())
    }

    /// What the card of a topic says.
    #[cfg(test)]
    pub(crate) fn topic_says(&self, name: &str) -> Option<String> {
        let project = self.project_shown()?;
        let told = self.projects.told.get(project)?;
        let picture = self.picture_of(project, told, self.room_of_topics())?;
        let topic = &picture.roadmap.topics[picture.roadmap.find(name)?];
        let doing = self.doing_on_topics(project, told);
        let tried = self.tried_on_topics(project, &picture.roadmap.topics);
        if let (State::Trial, Some((all, tried))) = (topic.state, tried.get(name)) {
            return Some(super::tries::card_in_words(*all, *tried));
        }
        Some(state_in_words(topic, doing.get(name).map(String::as_str)))
    }
}

/// The topic to look at when nobody chose one.
pub(super) fn is_idea(topic: &Standing) -> bool {
    topic.stage.is_none_or(|stage| stage == Stage::Idea)
}

pub(super) fn first_to_look_at(picture: &Picture) -> Option<usize> {
    let rank = |at: &usize| match picture.roadmap.topics[*at].state {
        State::Waiting => 0,
        State::Working => 1,
        // What was begun, before what is only an idea.
        State::Ready if !is_idea(&picture.roadmap.topics[*at]) => 2,
        State::Ready => 3,
        State::Missing(_) => 4,
        _ => 5,
    };
    // The first one of the picture, among those that matter as much.
    let order = |at: &usize| {
        let cards = picture.layout.cards.iter();
        let card = cards.clone().find(|card| card.topic == *at);
        card.map_or((f32::MAX, f32::MAX), |card| (card.top, card.left))
    };
    let shown = picture.shown.iter().copied();
    shown.min_by(|a, b| {
        let (a, b) = ((rank(a), order(a)), (rank(b), order(b)));
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// The card next to that of a topic on the board.
fn next_on_board(columns: &[(Stage, Vec<usize>)], from: Option<usize>, way: Way) -> Option<usize> {
    let mut places = columns.iter().enumerate().flat_map(|(column, (_, there))| {
        there
            .iter()
            .enumerate()
            .map(move |(row, at)| (column, row, *at))
    });
    let first = columns.iter().find_map(|(_, there)| there.first().copied());
    let Some((column, row, _)) = places.find(|(_, _, at)| Some(*at) == from) else {
        return first;
    };
    let beside = |columns: &mut dyn Iterator<Item = &(Stage, Vec<usize>)>| {
        let there = columns
            .map(|(_, there)| there)
            .find(|there| !there.is_empty())?;
        there.get(row.min(there.len() - 1)).copied()
    };
    match way {
        Way::Up => columns[column].1.get(row.checked_sub(1)?).copied(),
        Way::Down => columns[column].1.get(row + 1).copied(),
        Way::Left => beside(&mut columns[..column].iter().rev()),
        Way::Right => beside(&mut columns[column + 1..].iter()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gypaete_topics::Topic;

    fn picture(topics: &[(&str, &str)], live: &[(&str, Live)]) -> Picture {
        let known: Vec<Known> = (topics.iter())
            .map(|(name, text)| Known::in_main(*name, Topic::read(*text)))
            .collect();
        let live = live.iter().map(|(name, live)| ((*name).to_owned(), *live));
        let roadmap = Roadmap::new(&known, &live.collect());
        let shown = roadmap.open();
        let layout = Layout::new(&roadmap, &shown, 4);
        Picture {
            roadmap,
            shown,
            layout,
        }
    }

    fn some() -> Picture {
        picture(
            &[
                ("a", "# A\n\n- Stage: trial\n\n- [x] Made\n- [ ] Used\n"),
                ("b", "# B\n\n- Stage: development\n- Needs: a\n"),
                ("c", "# C\n\n- Stage: idea\n- Needs: b\n"),
                ("d", "# D\n\n- Stage: idea\n"),
                ("e", "# E\n\n- Stage: shipped\n"),
                ("f", "# F\n\n- Stage: paused\n"),
            ],
            &[],
        )
    }

    #[test]
    fn an_agent_that_waits_is_not_told_by_what_it_asks() {
        assert_eq!(
            agent_in_words(Mark::Waiting, Some("Runs ls")),
            "Waits for you"
        );
        assert_eq!(agent_in_words(Mark::Waiting, None), "Waits for you");
        assert_eq!(agent_in_words(Mark::Working, Some("Runs ls")), "Runs ls");
        assert_eq!(agent_in_words(Mark::Working, None), "At work");
    }

    #[test]
    fn a_topic_whose_agent_is_at_rest_is_not_said_to_have_none() {
        let picture = some();
        for at in picture.shown.iter().map(|at| &picture.roadmap.topics[*at]) {
            assert!(!head_in_words(at, true).contains("no agent"), "{}", at.name);
        }
        let begun = picture.roadmap.find("b").expect("it is there");
        let begun = &picture.roadmap.topics[begun];
        assert!(head_in_words(begun, true).contains("its agent is at rest"));
        assert!(head_in_words(begun, false).contains("no agent is on it"));
    }

    #[test]
    fn a_card_says_where_its_topic_stands() {
        let picture = some();
        let says = |name: &str| {
            let at = picture.roadmap.find(name).expect("it is there");
            state_in_words(&picture.roadmap.topics[at], Some("Edits view.rs"))
        };
        // Being tried is not finished.
        assert_eq!(says("a"), "Being tried · 1 of 2");
        assert_eq!(says("b"), "Can go on");
        assert_eq!(says("c"), "1 thing missing");
        assert_eq!(says("d"), "Can start");
        assert_eq!(says("e"), "Shipped");
        assert_eq!(says("f"), "Put aside");
        assert_eq!(
            summary_in_words(1, "", &picture.roadmap),
            "1 agent at work, 1 topic can start, 1 can go on."
        );
        assert_eq!(
            summary_in_words(0, "1 decision is yours", &picture.roadmap),
            "1 decision is yours. 1 topic can start, 1 can go on."
        );
        assert_eq!(summary_in_words(0, "", &Roadmap::default()), "");
    }

    #[test]
    fn what_an_agent_does_is_said_only_while_it_works() {
        let text = "# A\n\n- Stage: development\n";
        let says = |live: Live, doing: Option<&str>| {
            let picture = picture(&[("a", text)], &[("a", live)]);
            state_in_words(&picture.roadmap.topics[0], doing)
        };
        assert_eq!(says(Live::Working, Some("Edits a.rs")), "Edits a.rs");
        assert_eq!(says(Live::Working, None), "An agent is on it");
        assert_eq!(says(Live::Waiting, Some("Edits a.rs")), "Waits for you");
    }

    #[test]
    fn the_board_has_a_column_for_each_stage_and_folds_what_is_over() {
        let picture = some();
        let stages = |unfolded| -> Vec<Stage> {
            let columns = board_columns(&picture, unfolded).into_iter();
            columns.map(|(stage, _)| stage).collect()
        };
        let open = [Stage::Idea, Stage::Design, Stage::Development, Stage::Trial];
        assert_eq!(stages(false), open);
        assert_eq!(stages(true)[4..], [Stage::Shipped, Stage::Paused]);
        let shown: Vec<usize> = (board_columns(&picture, false).into_iter())
            .flat_map(|(_, there)| there)
            .collect();
        let folded = folded_in_words(&picture, &shown);
        assert_eq!(folded.as_deref(), Some("1 shipped, 1 put aside"));
        // The graph shows what is put aside: it is not over.
        let folded = folded_in_words(&picture, &picture.shown);
        assert_eq!(folded.as_deref(), Some("1 shipped"));
    }

    #[test]
    fn the_arrows_go_from_card_to_card_of_the_board() {
        let columns = [
            (Stage::Idea, vec![4, 7]),
            (Stage::Design, vec![]),
            (Stage::Trial, vec![2]),
        ];
        let next = |from, way| next_on_board(&columns, from, way);
        assert_eq!(next(None, Way::Down), Some(4));
        assert_eq!(next(Some(4), Way::Down), Some(7));
        assert_eq!(next(Some(7), Way::Down), None);
        assert_eq!(next(Some(4), Way::Up), None);
        // Past a column that has none, as far down as there are cards.
        assert_eq!(next(Some(7), Way::Right), Some(2));
        assert_eq!(next(Some(2), Way::Left), Some(4));
        assert_eq!(next(Some(2), Way::Right), None);
    }

    #[test]
    fn what_matters_the_most_is_looked_at_first() {
        let name = |picture: &Picture| {
            let at = first_to_look_at(picture).expect("there is one");
            picture.roadmap.topics[at].name.clone()
        };
        assert_eq!(name(&some()), "b");
        let texts = [
            ("a", "# A\n\n- Stage: idea\n"),
            ("b", "# B\n\n- Stage: idea\n"),
        ];
        assert_eq!(name(&picture(&texts, &[("b", Live::Waiting)])), "b");
        assert!(first_to_look_at(&picture(&[], &[])).is_none());
    }

    #[test]
    fn as_many_columns_as_there_is_room_for() {
        assert_eq!(columns_in(0.), 1);
        assert_eq!(columns_in(CARD.0 + 1.), 1);
        assert_eq!(columns_in(2. * CARD.0 + GUTTER), 2);
        assert_eq!(columns_in(1104.), 5);
        assert_eq!(columns_in(1103.), 4);
    }
}
