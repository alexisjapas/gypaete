//! Agents started on several topics at once, from the page of a project: what
//! is asked first, and what is done once the user agreed.

use std::collections::HashSet;

use gpui::{ClickEvent, Context, Div, SharedString, Window, div, prelude::*};
use gypaete_client::{
    AgentChoice, AgentInfo, AutoRequest, CreateSession, ForeseeTopics, Foresight, InWorktree,
    SessionInfo, TopicForesight, WorktreeInfo,
};
use gypaete_topics::Stage;
use gypaete_topics::first_request;
use gypaete_topics::roadmap::{Standing, State};

use super::topics::stage_in_words;
use crate::choice::{self, Entry, Part};
use crate::computers::computer_of;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::workspace::elsewhere::Can;
use crate::workspace::look::{Look, asked, button, chip, main_button, small, tick_box};
use crate::workspace::together::start;
use crate::workspace::{Said, Workspace, session_to_create};
use crate::zoom::px;
use crate::{describe, settings};

/// How auto-mode goes through the topics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Batches {
    /// Batch after batch. Otherwise one.
    pub(super) keep_going: bool,
    /// The most topics of a batch.
    pub(super) most: u32,
}

/// What is known of which topics should merge without a conflict (ADR 0070).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Together {
    /// It was not asked: auto-mode looks at it by itself, and a daemon of
    /// before does not know how.
    NotAsked,
    /// An agent looks at it. The daemon says so once it `is_heard`.
    Looking {
        is_heard: bool,
    },
    Known(Vec<TopicForesight>),
    Failed(String),
}

/// Topics to start at once, while the user is asked which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Several {
    project: String,
    /// The same project on the computer they are started on.
    on: String,
    rows: Vec<Row>,
    /// What they all run with, and what they would without another choice.
    choice: AgentChoice,
    usual: AgentChoice,
    /// The box the arrows are at: that of a row, or past them that of all.
    at: Option<usize>,
    /// The most that are ticked: what is started at once. Auto-mode takes
    /// any number.
    limit: usize,
    /// It is auto-mode that goes through them.
    batches: Option<Batches>,
    together: Together,
    /// What tells the answer to this question from that to another.
    mark: u64,
    /// The user ticked a box or unticked it: the boxes are theirs from then
    /// on.
    is_changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    name: String,
    title: String,
    /// The branch that is on it already, or the one it gets.
    branch: String,
    stage: Option<Stage>,
    /// What it needs first, by title: only auto-mode takes it then.
    needs: Vec<String>,
    /// Its work is on a branch, which is on the computer of the page.
    has_a_branch: bool,
    /// The computer that is chosen does not have it yet.
    is_not_there: bool,
    wanted: bool,
}

impl Row {
    fn of(topic: &Standing, all: &[Standing]) -> Self {
        Self {
            name: topic.name.clone(),
            title: topic.title().to_owned(),
            branch: topic.from.clone().unwrap_or_else(|| topic.name.clone()),
            stage: topic.stage,
            needs: (topic.missing.iter())
                .map(|at| all[*at].title().to_owned())
                .collect(),
            has_a_branch: topic.from.is_some(),
            is_not_there: false,
            wanted: false,
        }
    }

    /// It is ticked, and can be started where it would be.
    fn is_wanted(&self) -> bool {
        self.wanted && !self.is_not_there
    }

    fn is_idea(&self) -> bool {
        self.stage.is_none_or(|stage| stage == Stage::Idea)
    }

    /// What its agent is asked first. On an idea, what is to be decided comes
    /// before any work.
    fn request(&self) -> String {
        first_request(&self.name, &self.title, self.is_idea())
    }
}

impl Several {
    /// What is not an idea any more is ticked, as far as there is room:
    /// whether an idea is to be worked on is for the user to say.
    fn new(
        project: String,
        mut rows: Vec<Row>,
        usual: AgentChoice,
        limit: usize,
        batches: Option<Batches>,
    ) -> Self {
        let decided = rows.iter_mut().filter(|row| !row.is_idea());
        decided.take(limit).for_each(|row| row.wanted = true);
        Self {
            on: project.clone(),
            project,
            rows,
            choice: usual.clone(),
            usual,
            at: None,
            limit,
            batches,
            together: Together::NotAsked,
            mark: 0,
            is_changed: false,
        }
    }

    /// Takes in what the daemon says of the topics that should merge without
    /// a conflict, and ticks those unless the user chose by then. Returns
    /// whether anything changed.
    fn take_foresight(&mut self, foresight: Option<&Foresight>) -> bool {
        let Together::Looking { is_heard } = self.together else {
            return false;
        };
        let ours = foresight.filter(|foresight| foresight.marks.contains(&self.mark));
        self.together = match ours {
            Some(foresight) if foresight.looking => Together::Looking { is_heard: true },
            Some(foresight) if !foresight.failure.is_empty() => {
                Together::Failed(foresight.failure.clone())
            }
            Some(foresight) => Together::Known(foresight.topics.clone()),
            // Another daemon is there, which knows nothing of it.
            None if is_heard => Together::Failed("Gypaete was restarted".to_owned()),
            None => return false,
        };
        if !self.is_changed {
            self.tick_together();
        }
        true
    }

    fn foreseen(&self, name: &str) -> Option<&TopicForesight> {
        match &self.together {
            Together::Known(topics) => topics.iter().find(|topic| topic.name == name),
            _ => None,
        }
    }

    /// Whether those that should merge without a conflict are not those that
    /// are ticked, and there are any.
    fn can_tick_together(&self) -> bool {
        let goes = |row: &&Row| self.foreseen(&row.name).is_some_and(|one| one.together);
        let together: Vec<&str> = (self.there().filter(goes).take(self.limit))
            .map(|row| row.name.as_str())
            .collect();
        let ticked = self.wanted().map(|row| row.name.as_str());
        !together.is_empty() && !ticked.eq(together)
    }

    /// Ticks those that should merge without a conflict, and no other.
    fn tick_together(&mut self) {
        let Together::Known(topics) = &self.together else {
            return;
        };
        for row in &mut self.rows {
            let mut all = topics.iter();
            row.wanted = all.any(|topic| topic.together && topic.name == row.name);
        }
        self.untick_what_is_too_many();
    }

    /// What could make a topic conflict with what is ticked, in a few words.
    fn may_conflict(&self, row: &Row) -> Option<String> {
        let known = self.foreseen(&row.name)?;
        if known.taken {
            return Some("changes the same files as work under way".to_owned());
        }
        let others = self.wanted().filter(|other| other.name != row.name);
        let others: Vec<&str> = others
            .filter(|other| known.shares_with.contains(&other.name))
            .map(|other| other.title.as_str())
            .collect();
        match &others[..] {
            [] if known.unknown => Some("nobody can tell which files it changes".to_owned()),
            [] => None,
            others => Some(format!("changes the same files as {}", others.join(", "))),
        }
    }

    /// The project where they are started.
    pub(super) fn on(&self) -> &str {
        &self.on
    }

    /// Makes them start on another computer, with what it has: `usual` is
    /// the agent there, and `limit` the most it starts at once.
    fn go_to(&mut self, on: String, choice: AgentChoice, usual: AgentChoice, limit: usize) {
        self.on = on;
        self.choice = choice;
        self.usual = usual;
        self.limit = limit;
        self.untick_what_is_too_many();
    }

    /// Takes in which topics that computer does not have.
    fn settle(&mut self, is_not_there: impl Fn(&str) -> bool) {
        for row in &mut self.rows {
            row.is_not_there = is_not_there(&row.name);
        }
        self.untick_what_is_too_many();
    }

    fn untick_what_is_too_many(&mut self) {
        let wanted = self.rows.iter_mut().filter(|row| row.is_wanted());
        wanted.skip(self.limit).for_each(|row| row.wanted = false);
    }

    pub(super) fn choice(&self) -> &AgentChoice {
        &self.choice
    }

    pub(super) fn batches_mut(&mut self) -> Option<&mut Batches> {
        self.batches.as_mut()
    }

    /// The names of those that are ticked, in the order they are shown in.
    pub(crate) fn names(&self) -> Vec<String> {
        self.wanted().map(|row| row.name.clone()).collect()
    }

    fn wanted(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|row| row.is_wanted())
    }

    pub(crate) fn can_start(&self) -> bool {
        self.wanted().next().is_some()
    }

    /// Those the computer has.
    fn there(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|row| !row.is_not_there)
    }

    /// Whether as many are ticked as can be.
    fn is_full(&self) -> bool {
        self.wanted().count() >= self.limit.min(self.there().count())
    }

    /// Goes to the next box, or to the one before.
    pub(crate) fn step(&mut self, down: bool) {
        let boxes = self.rows.len() + 1;
        self.at = Some(match (self.at, down) {
            (None, true) => 0,
            (None, false) => boxes - 1,
            (Some(at), true) => (at + 1) % boxes,
            (Some(at), false) => (at + boxes - 1) % boxes,
        });
    }

    /// Ticks the box of a row or unticks it, or past them that of all. One
    /// too many is not ticked.
    fn toggle(&mut self, at: usize) {
        self.is_changed = true;
        let full = self.is_full();
        match self.rows.get_mut(at) {
            Some(row) if row.is_not_there => {}
            Some(row) if row.wanted => row.wanted = false,
            Some(row) => row.wanted = !full,
            None => {
                let there = self.rows.iter_mut().filter(|row| !row.is_not_there);
                for (at, row) in there.enumerate() {
                    row.wanted = !full && at < self.limit;
                }
            }
        }
    }
}

impl Workspace {
    /// The topics of a project that an agent can be started on now: they lack
    /// nothing, and no agent is there, be it at rest.
    fn can_be_started(&self, project: &str) -> Vec<Row> {
        let rows = self.can_be_ticked(project).into_iter();
        rows.filter(|row| row.needs.is_empty()).collect()
    }

    /// Those that auto-mode can take: with what has to wait for others.
    pub(super) fn can_be_ticked(&self, project: &str) -> Vec<Row> {
        let told = self.projects.told.get(project);
        let Some((told, picture)) = told
            .and_then(|told| Some((told, self.picture_of(project, told, self.room_of_topics())?)))
        else {
            return Vec::new();
        };
        // One that was just started is there before it says what it does.
        let shown = self.others.shown_as(project);
        let is_there = |tab: &&SessionInfo| {
            !tab.agent.is_empty()
                && tab.exit.is_none()
                && self.others.shown_as(&tab.repository) == shown
        };
        let mut taken: HashSet<String> = (self.sessions.iter().filter(is_there))
            .filter_map(|tab| {
                let known = self.worktree(&Place::of(tab)).cloned();
                // It is not listed yet: its branch has its name.
                let known = known.unwrap_or_else(|| WorktreeInfo {
                    branch: tab.worktree.clone(),
                    ..WorktreeInfo::default()
                });
                Some(told.topics.of_worktree(&known)?.name.clone())
            })
            .collect();
        taken.extend(self.agents_on_topics(project, &told.topics).into_keys());
        let topics = picture.roadmap.topics.iter();
        topics
            .filter(|topic| matches!(topic.state, State::Ready | State::Missing(_)))
            .filter(|topic| !taken.contains(&topic.name))
            .map(|topic| Row::of(topic, &picture.roadmap.topics))
            .collect()
    }

    /// What starts several topics at once, where there are several.
    pub(super) fn several_button(
        &self,
        project: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        if self.projects.starting {
            return Some(
                main_button("topics-starting", "Starting…", false, false, look)
                    .named(&self.drawn, || "topics-starting".to_owned()),
            );
        }
        if self.where_to_start(project).is_none() || self.can_be_started(project).len() < 2 {
            return None;
        }
        let button = button("topics-several", "Start several", false, look)
            .named(&self.drawn, || "topics-several".to_owned())
            .flex_shrink_0()
            .relative()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.ask_to_start_several(window, cx);
            }));
        Some(button)
    }

    /// Asks which topics to start: nothing starts until the user agrees.
    fn ask_to_start_several(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        let rows = self.can_be_started(&project);
        self.ask_which_topics(project, rows, None, window, cx);
    }

    /// Asks which of these topics, for auto-mode when it has `batches`.
    pub(super) fn ask_which_topics(
        &mut self,
        project: String,
        rows: Vec<Row>,
        batches: Option<Batches>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // On this computer, unless no agent can be asked there.
        let Some(there) = self.where_to_start(&project) else {
            return;
        };
        let Some(usual) = self.usual_choice(&there) else {
            return;
        };
        let limit = self.most_ticked(&there, batches.is_some());
        let mut several = Several::new(project, rows, usual, limit, batches);
        if there != several.on {
            several.on.clone_from(&there);
            self.read_project(there, window, cx);
        } else if batches.is_none() {
            self.ask_which_go_together(&mut several, cx);
        }
        self.say(Said::Several(Box::new(several)), window, cx);
    }

    /// What an agent of a project is started with unless the user chooses:
    /// its model and its effort are those they set for it on that computer.
    pub(in crate::workspace) fn usual_choice(&self, project: &str) -> Option<AgentChoice> {
        let program = self.agent_to_start(project)?.program();
        let mut agents = self.agents_of(project).iter();
        let agent = agents.find(|agent| Some(&agent.program) == program.first())?;
        Some(AgentChoice {
            agent: agent.name.clone(),
            ..AgentChoice::default()
        })
    }

    /// The most that are ticked: auto-mode takes any number.
    fn most_ticked(&self, project: &str, in_batches: bool) -> usize {
        if in_batches {
            usize::MAX
        } else {
            self.most_at_once(project) as usize
        }
    }

    /// Has the topics that are asked about started on another computer.
    fn start_them_on(&mut self, there: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(Said::Several(several)), Some(usual)) = (&self.said, self.usual_choice(&there))
        else {
            return;
        };
        if several.on == there {
            return;
        }
        let choice = choice::carried(self.agents_of(&there), &several.choice, &usual);
        let limit = self.most_ticked(&there, several.batches.is_some());
        let most = self.most_at_once(&there);
        if let Some(Said::Several(several)) = &mut self.said {
            several.go_to(there.clone(), choice, usual, limit);
            if let Some(batches) = &mut several.batches {
                batches.most = most;
            }
        }
        self.settle_the_topics_asked_about();
        self.read_project(there, window, cx);
        cx.notify();
    }

    /// The same for the next computer that can be chosen.
    pub(in crate::workspace) fn start_them_on_the_next(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Said::Several(several)) = &self.said {
            let candidates = self.candidates_for_an_agent(&several.on);
            let next = self.next_computer(&candidates, &several.on);
            self.start_them_on(next, window, cx);
        }
    }

    /// A computer told its topics, or another one is chosen: what it does not
    /// have cannot be started there.
    pub(super) fn settle_the_topics_asked_about(&mut self) {
        let Some(Said::Several(several)) = &self.said else {
            return;
        };
        let lacking: HashSet<String> = (several.rows.iter())
            .filter(|row| self.lacks_topic(&several.on, &row.name))
            .map(|row| row.name.clone())
            .collect();
        if let Some(Said::Several(several)) = &mut self.said {
            several.settle(|name| lacking.contains(name));
        }
    }

    /// Has the daemon of a project say which of the topics should merge
    /// without a conflict. The answer comes with the worktrees, and the user
    /// does not have to wait for it.
    fn ask_which_go_together(&self, several: &mut Several, cx: &mut Context<Self>) {
        // An older daemon says nothing of it.
        if self.auto_of(&several.project).is_none() {
            return;
        }
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        let mark = u64::try_from(now.as_nanos()).unwrap_or(u64::MAX);
        several.mark = mark;
        several.together = Together::Looking { is_heard: false };
        let asked = AutoRequest::Foresee(ForeseeTopics {
            topics: several.rows.iter().map(|row| row.name.clone()).collect(),
            start: start(),
            mark,
        });
        let daemons = self.daemons();
        let project = several.project.clone();
        let asking = cx.background_spawn(async move { daemons.auto(&project, asked) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = asking.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(Said::Several(several)) = &mut this.said
                        && several.mark == mark
                    {
                        several.together = Together::Failed(describe(&error));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// Takes in which topics should merge without a conflict, when that is
    /// what the user is asked, now that the worktrees were listed again.
    pub(in crate::workspace) fn take_foresight(&mut self, cx: &mut Context<Self>) {
        let Some(Said::Several(several)) = &self.said else {
            return;
        };
        let auto = self.auto_of(&several.project);
        let foresight = auto.and_then(|auto| auto.foresight.clone());
        if let Some(Said::Several(several)) = &mut self.said
            && several.take_foresight(foresight.as_ref())
        {
            cx.notify();
        }
    }

    /// What is known of which of them should merge without a conflict.
    fn together_line(&self, several: &Several, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let words = match &several.together {
            Together::NotAsked => return None,
            Together::Looking { .. } => {
                "An agent looks at which of them should merge without a conflict, to tick those. \
                 You do not have to wait for it."
                    .to_owned()
            }
            Together::Known(_) if several.can_tick_together() => String::new(),
            Together::Known(topics) if topics.iter().any(|topic| topic.together) => {
                "Those that are ticked should merge without a conflict.".to_owned()
            }
            // Whether to work on an idea is for the user to say.
            Together::Known(_) if several.rows.iter().all(Row::is_idea) => return None,
            Together::Known(_) => {
                "Those that are not ideas change the same files as work under way.".to_owned()
            }
            Together::Failed(why) => {
                format!("Which should merge without a conflict is not known: {why}.")
            }
        };
        let tick = several.can_tick_together().then(|| {
            button(
                "tick-together",
                "Tick those that should merge without a conflict",
                false,
                look,
            )
            .named(&self.drawn, || "tick-together".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(Said::Several(several)) = &mut this.said {
                    several.tick_together();
                    cx.notify();
                }
            }))
        });
        let words = (!words.is_empty()).then(|| {
            let words = small(words).flex_1().min_w_0();
            words.text_color(look.colors.dim)
        });
        let line = div()
            .named(&self.drawn, || "together".to_owned())
            .relative();
        Some(line.flex().children(words).children(tick))
    }

    /// Ticks a box of the question, or unticks it.
    fn toggle_topic(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(Said::Several(several)) = &mut self.said {
            several.toggle(at);
            cx.notify();
        }
    }

    /// The same for the box that Space is for.
    pub(in crate::workspace) fn toggle_topic_shown(&mut self, cx: &mut Context<Self>) {
        if let Some(Said::Several(several)) = &self.said {
            self.toggle_topic(several.at.unwrap_or(several.rows.len()), cx);
        }
    }

    /// Starts an agent on each topic that is ticked, in a worktree of its own,
    /// away from the UI thread. The page stays: it shows them come to work.
    /// One after the other, since git makes one worktree at a time.
    pub(in crate::workspace) fn start_several(
        &mut self,
        several: &Several,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(batches) = several.batches {
            self.begin_auto(several, batches, window, cx);
            return;
        }
        let project = &several.project;
        let on = &several.on;
        let agents = self.agents_of(on);
        let agent = agents.iter().find(|one| one.name == several.choice.agent);
        let main = self.worktree(&Place::new(on, ""));
        let (Some(agent), Some(main)) = (agent, main) else {
            return;
        };
        // An agent may have come to one since it was asked.
        let free = self.can_be_started(project);
        let is_free = |row: &&Row| free.iter().any(|free| free.name == row.name);
        let creates: Vec<(String, CreateSession)> = (several.wanted().filter(is_free))
            .map(|row| {
                let create = CreateSession {
                    cwd: main.path.clone(),
                    worktree: Some(InWorktree {
                        repository: on.clone(),
                        branch: row.branch.clone(),
                        base: String::new(),
                    }),
                    choice: Some(several.choice.clone()),
                    topic: row.name.clone(),
                    conversation: agent.converses && settings::current(cx).conversations,
                    ..session_to_create(&[agent.program.clone(), row.request()])
                };
                (row.title.clone(), create)
            })
            .collect();
        let computer = self.computer_of(on);
        let daemons = self.daemons();
        self.projects.starting = true;
        let starting = cx.background_spawn(async move {
            let mut failed = Vec::new();
            for (title, create) in creates {
                if let Err(error) = daemons.create_unattended(&computer, create) {
                    failed.push(format!("{title}: {}", describe(&error)));
                }
            }
            failed
        });
        cx.spawn_in(window, async move |this, cx| {
            let failed = starting.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.projects.starting = false;
                if !failed.is_empty() {
                    let refusal = Said::Refusal {
                        what: match failed.len() {
                            1 => "An agent could not be started".to_owned(),
                            count => format!("{count} agents could not be started"),
                        },
                        why: failed.join("\n"),
                    };
                    this.say(refusal, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether what is ticked can be started now: not before the computer said
    /// which of the topics it has.
    pub(in crate::workspace) fn can_start_several(&self, several: &Several) -> bool {
        several.can_start() && !self.waits_for_topics(&several.on)
    }

    /// Which topics to start, and with what.
    pub(in crate::workspace) fn several_dialog(
        &self,
        several: &Several,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let count = several.wanted().count();
        let title = match count {
            _ if several.batches.is_some() => "Start auto-mode?".to_owned(),
            0 => "Start several topics?".to_owned(),
            1 => "Start 1 topic?".to_owned(),
            count => format!("Start {count} topics?"),
        };
        let line = |at: usize, name: String, ticked: bool, cx: &mut Context<Self>| {
            let is_at = several.at == Some(at);
            div()
                .id(("topic-to-start", at))
                .named(&self.drawn, || name)
                .relative()
                .flex()
                .items_start()
                .gap(px(10.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.accent.opacity(if is_at { 0.6 } else { 0. }))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_topic(at, cx);
                }))
                .child(tick_box(ticked, look))
        };
        let there = computer_of(&several.on).unwrap_or("This computer");
        let candidates = self.candidates_for_an_agent(&several.on);
        let can_change = candidates
            .iter()
            .filter(|one| one.can == Can::Start)
            .count()
            > 1;
        let computers =
            self.computers_line(&candidates, &several.on, Self::start_them_on, look, cx);
        let looks = self.waits_for_topics(&several.on);
        let looks = looks.then(|| self.looking_at_topics_of(&several.on));
        let lacks = self.lacks_there(&several.project, &several.on);
        let lacks = looks.or(lacks).map(small);
        let rows: Vec<_> = (several.rows.iter().enumerate())
            .map(|(at, row)| {
                let stage = row.stage.map_or("", stage_in_words);
                let mut said = match &row.needs[..] {
                    [] => stage.to_owned(),
                    needs => format!("{stage}, after {}", needs.join(", ")),
                };
                if row.is_not_there {
                    said = format!("{there} does not have it yet");
                } else if row.has_a_branch
                    && several.on != several.project
                    && !self.has_branch(&several.on, &row.branch)
                {
                    said.push_str(&format!(", without what its branch {} has", row.branch));
                }
                let stage = match several.may_conflict(row) {
                    _ if row.is_not_there => said,
                    Some(why) if said.is_empty() => why,
                    Some(why) => format!("{said}, {why}"),
                    None => said,
                };
                let line = line(at, format!("start:{}", row.name), row.is_wanted(), cx);
                line.when(row.is_not_there, |line| line.opacity(0.6)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .child(SharedString::from(row.title.clone())),
                        )
                        .child(small(stage).text_color(colors.dim)),
                )
            })
            .collect();
        let all = if several.there().count() > several.limit {
            format!("The first {}, which is the most at once", several.limit)
        } else {
            "All of them".to_owned()
        };
        let all = line(
            several.rows.len(),
            "start-all".to_owned(),
            several.is_full(),
            cx,
        )
        .child(SharedString::from(all));
        let agree = match count {
            _ if several.batches.is_some() => "Start auto-mode".to_owned(),
            0 | 1 => "Start".to_owned(),
            count => format!("Start {count}"),
        };
        let agree = main_button("agree", agree, self.can_start_several(several), false, look)
            .named(&self.drawn, || "agree".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(true, window, cx);
            }));
        let refuse = button("refuse", "Not now", false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        let text = if several.batches.is_some() {
            "Those that should merge without a conflict start together. What passes the tests and \
             the review is merged without you. What is to be decided, and what changes the rules \
             or the check of the project, waits for you."
        } else {
            "Each gets an agent in a worktree of its own. It is asked to work on its topic, to read \
             its file first and to keep it up to date. On an idea, it first asks you what there is \
             to decide."
        };
        // The computers take some of the room.
        let rows_shown = match (&computers, several.batches) {
            (Some(_), _) => px(130.),
            (None, Some(_)) => px(185.),
            (None, None) => px(300.),
        };
        let text = match &computers {
            Some(_) => small(text),
            None => div().child(text),
        };
        let batches = several.batches;
        let batches = batches.map(|batches| self.batches_lines(batches, look, cx));
        Self::dialog_content(
            title,
            asked(look)
                .child(
                    // As many as there are, without the buttons going away.
                    div()
                        .id("topics-to-start")
                        .max_h(rows_shown)
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(rows),
                )
                .child(all)
                .children(self.together_line(several, look, cx))
                .children(computers)
                .children(lacks)
                .children(self.runs_with(several, look, cx))
                .children(batches.unwrap_or_default())
                .child(text.text_color(colors.dim)),
            match (several.batches.is_some(), can_change) {
                (true, false) => "Enter starts it, Space ticks",
                (false, false) => "Enter starts them, Space ticks",
                (_, true) => "Enter starts, Space ticks, Tab: computer",
            },
            [Some(refuse), Some(agree)],
            look,
        )
    }

    /// What there is to choose from for all of them: a line for each part that
    /// leaves a choice.
    fn runs_with(&self, several: &Several, look: Look, cx: &mut Context<Self>) -> Vec<Div> {
        let agents = self.agents_of(&several.on);
        let mut lines = Vec::new();
        for part in Part::ALL {
            let entries = entries(part, agents, &several.choice, &several.usual);
            if entries.len() < 2 {
                continue;
            }
            let chips = entries.into_iter().enumerate().map(|(at, entry)| {
                let then = entry.then;
                let name = format!("start-with-{}:{}", part.label(), entry.label);
                chip((part.label(), at), entry.chosen, look)
                    .named(&self.drawn, || name)
                    .py(px(1.))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(Said::Several(several)) = &mut this.said {
                            several.choice = then.clone();
                            cx.notify();
                        }
                    }))
                    .child(SharedString::from(entry.label))
            });
            let line = div()
                .flex()
                .gap(px(6.))
                .child(small(part.label()).w(px(44.)).text_color(look.colors.dim))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(chips.collect::<Vec<_>>()),
                );
            lines.push(line);
        }
        lines
    }
}

/// What there is to choose from for one part. What it is without a choice comes
/// first and is always there, to come back to.
fn entries(
    part: Part,
    agents: &[AgentInfo],
    choice: &AgentChoice,
    usual: &AgentChoice,
) -> Vec<Entry> {
    let mut entries = choice::entries(part, agents, choice, usual);
    let is_usual = |entry: &Entry| match part {
        Part::Agent => entry.then.agent == usual.agent,
        Part::Model => entry.then.model == usual.model,
        Part::Effort => entry.then.effort == usual.effort,
    };
    if part == Part::Effort && choice.agent == usual.agent && !entries.iter().any(is_usual) {
        entries.push(Entry {
            label: "its usual one".to_owned(),
            chosen: false,
            then: AgentChoice {
                effort: usual.effort.clone(),
                ..choice.clone()
            },
        });
    }
    entries.sort_by_key(|entry| !is_usual(entry));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most at once, unless the user wants less.
    const MOST: usize = gypaete_client::MOST_OF_A_BATCH as usize;

    fn several(stages: &[Stage]) -> Several {
        with_batches(stages, MOST, None)
    }

    fn with_batches(stages: &[Stage], limit: usize, batches: Option<Batches>) -> Several {
        let rows = stages.iter().enumerate().map(|(at, stage)| Row {
            name: format!("t{at}"),
            title: format!("Topic {at}"),
            branch: format!("t{at}"),
            stage: Some(*stage),
            needs: Vec::new(),
            has_a_branch: false,
            is_not_there: false,
            wanted: false,
        });
        let usual = AgentChoice::default();
        Several::new("app".to_owned(), rows.collect(), usual, limit, batches)
    }

    fn ticked(several: &Several) -> Vec<usize> {
        let rows = several.rows.iter().enumerate();
        rows.filter(|(_, row)| row.wanted)
            .map(|(at, _)| at)
            .collect()
    }

    #[test]
    fn what_is_still_an_idea_is_for_the_user_to_tick() {
        let mut asked = several(&[Stage::Idea, Stage::Design, Stage::Development]);
        assert_eq!(ticked(&asked), [1, 2]);
        asked.toggle(0);
        asked.toggle(1);
        assert_eq!(ticked(&asked), [0, 2]);
        let ideas = several(&[Stage::Idea, Stage::Idea]);
        assert!(!ideas.can_start());
    }

    #[test]
    fn no_more_than_nine_are_ticked() {
        let mut asked = several(&[Stage::Development; 11]);
        assert_eq!(ticked(&asked).len(), MOST);
        asked.toggle(10);
        assert_eq!(ticked(&asked).len(), MOST);
        asked.toggle(0);
        asked.toggle(10);
        assert_eq!(ticked(&asked), [1, 2, 3, 4, 5, 6, 7, 8, 10]);
        // The box of all of them: none, then as many as there can be.
        asked.toggle(11);
        assert!(!asked.can_start());
        asked.toggle(11);
        assert_eq!(ticked(&asked), [0, 1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn no_more_than_the_user_wants_are_ticked_and_auto_mode_takes_any_number() {
        let asked = with_batches(&[Stage::Design; 5], 2, None);
        assert_eq!(ticked(&asked), [0, 1]);
        let batches = Batches {
            keep_going: true,
            most: 2,
        };
        let asked = with_batches(&[Stage::Design; 12], usize::MAX, Some(batches));
        assert_eq!(ticked(&asked).len(), 12);
    }

    fn foresight(together: &[usize], shares: &[(usize, usize)], mark: u64) -> Foresight {
        let name = |at: usize| format!("t{at}");
        let topics = (0..4).map(|at| TopicForesight {
            name: name(at),
            together: together.contains(&at),
            shares_with: (shares.iter())
                .filter(|(one, _)| *one == at)
                .map(|(_, other)| name(*other))
                .collect(),
            ..TopicForesight::default()
        });
        Foresight {
            marks: vec![mark],
            topics: topics.collect(),
            ..Foresight::default()
        }
    }

    fn looking(mark: u64) -> Several {
        let mut asked = several(&[Stage::Design; 4]);
        asked.together = Together::Looking { is_heard: false };
        asked.mark = mark;
        asked
    }

    #[test]
    fn what_should_merge_without_a_conflict_is_ticked_once_it_is_known() {
        let mut asked = looking(7);
        assert_eq!(ticked(&asked), [0, 1, 2, 3]);
        // The answer to another question, and one that is not there yet.
        assert!(!asked.take_foresight(Some(&foresight(&[0], &[], 6))));
        let still = Foresight {
            looking: true,
            ..foresight(&[], &[], 7)
        };
        asked.take_foresight(Some(&still));
        assert_eq!(ticked(&asked), [0, 1, 2, 3]);
        let known = foresight(&[0, 2], &[(1, 0), (0, 1)], 7);
        assert!(asked.take_foresight(Some(&known)));
        assert_eq!(ticked(&asked), [0, 2]);
        assert!(!asked.can_tick_together());
        let why = asked.may_conflict(&asked.rows[1]);
        assert_eq!(why.as_deref(), Some("changes the same files as Topic 0"));
        // It is said of what is ticked only.
        assert_eq!(asked.may_conflict(&asked.rows[0]), None);
        asked.toggle(1);
        assert!(asked.may_conflict(&asked.rows[0]).is_some());
        // It is taken once.
        assert!(!asked.take_foresight(Some(&known)));
        assert_eq!(ticked(&asked), [0, 1, 2]);
        asked.tick_together();
        assert_eq!(ticked(&asked), [0, 2]);
    }

    #[test]
    fn the_boxes_that_the_user_ticked_stay_as_they_are() {
        let mut asked = looking(7);
        asked.toggle(3);
        asked.take_foresight(Some(&foresight(&[0, 2], &[], 7)));
        assert_eq!(ticked(&asked), [0, 1, 2]);
        assert!(asked.can_tick_together());
    }

    #[test]
    fn a_daemon_that_knows_nothing_of_it_any_more_is_not_waited_for() {
        let mut asked = looking(7);
        // It may not have said anything of it yet.
        assert!(!asked.take_foresight(None));
        let still = Foresight {
            looking: true,
            ..foresight(&[], &[], 7)
        };
        asked.take_foresight(Some(&still));
        asked.take_foresight(None);
        assert!(matches!(asked.together, Together::Failed(_)));
        assert_eq!(ticked(&asked), [0, 1, 2, 3]);
    }

    #[test]
    fn what_the_other_computer_does_not_have_is_not_started_there() {
        let mut asked = with_batches(&[Stage::Design; 4], 3, None);
        assert_eq!(ticked(&asked), [0, 1, 2]);
        asked.settle(|name| name == "t1");
        assert_eq!(asked.names(), ["t0", "t2"]);
        // It cannot be ticked, and the box of all of them leaves it out.
        asked.toggle(4);
        assert_eq!(asked.names(), ["t0", "t2", "t3"]);
        asked.toggle(1);
        assert_eq!(asked.names(), ["t0", "t2", "t3"]);
        // That one starts fewer at once.
        let choice = AgentChoice::default();
        asked.go_to("desktop/app".to_owned(), choice.clone(), choice, 2);
        assert_eq!((asked.on(), asked.names().len()), ("desktop/app", 2));
    }

    #[test]
    fn what_should_merge_is_ticked_as_far_as_the_other_computer_has_it() {
        let mut asked = looking(7);
        let choice = AgentChoice::default();
        asked.go_to("desktop/app".to_owned(), choice.clone(), choice, 2);
        asked.settle(|name| name == "t0");
        assert!(asked.take_foresight(Some(&foresight(&[0, 1, 2, 3], &[], 7))));
        assert_eq!(asked.names(), ["t1", "t2"]);
        assert!(!asked.can_tick_together());
    }

    #[test]
    fn the_arrows_go_round_the_boxes() {
        let mut asked = several(&[Stage::Design, Stage::Design]);
        for at in [0, 1, 2, 0] {
            asked.step(true);
            assert_eq!(asked.at, Some(at));
        }
        asked.step(false);
        assert_eq!(asked.at, Some(2));
    }

    #[test]
    fn the_agent_of_an_idea_asks_before_it_builds() {
        let asked = several(&[Stage::Idea, Stage::Design]);
        assert!(
            asked.rows[0]
                .request()
                .contains("before you build anything")
        );
        assert!(
            !asked.rows[1]
                .request()
                .contains("before you build anything")
        );
        assert!(asked.rows[1].request().contains(".gypaete/topics/t1.md"));
    }

    #[test]
    fn what_it_runs_with_without_a_choice_can_be_come_back_to() {
        let efforts = ["low", "high"].map(str::to_owned).to_vec();
        let agents = [AgentInfo {
            name: "claude".to_owned(),
            models: vec![gypaete_client::AgentModel {
                name: "opus".to_owned(),
                label: "Opus".to_owned(),
                efforts,
                usual_effort: "high".to_owned(),
                ..Default::default()
            }],
            ..AgentInfo::default()
        }];
        let usual = AgentChoice {
            agent: "claude".to_owned(),
            ..AgentChoice::default()
        };
        let chosen = AgentChoice {
            model: "opus".to_owned(),
            effort: "low".to_owned(),
            ..usual.clone()
        };
        for choice in [&usual, &chosen] {
            for part in [Part::Model, Part::Effort] {
                let entries = entries(part, &agents, choice, &usual);
                assert_eq!(entries[0].label, "its usual one", "{part:?}");
                assert_eq!(entries[0].chosen, choice == &usual);
            }
        }
    }
}
