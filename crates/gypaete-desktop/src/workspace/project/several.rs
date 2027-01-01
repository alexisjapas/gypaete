//! Agents started on several topics at once, from the page of a project: what
//! is asked first, and what is done once the user agreed.

use std::collections::HashSet;

use gpui::{ClickEvent, Context, Div, SharedString, Window, div, prelude::*};
use gypaete_client::{AgentChoice, AgentInfo, CreateSession, InWorktree, SessionInfo};
use gypaete_topics::Stage;
use gypaete_topics::roadmap::{Standing, State};

use super::topics::{first_request, stage_in_words};
use crate::choice::{self, Entry, Part};
use crate::describe;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::workspace::look::{Look, asked, button, chip, main_button, small, tick_box};
use crate::workspace::{Said, Workspace, session_to_create};
use crate::zoom::px;

/// The most agents that are started at once: the owner set it.
pub(crate) const MOST: usize = 9;

/// Topics to start at once, while the user is asked which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Several {
    project: String,
    rows: Vec<Row>,
    /// What they all run with, and what they would without another choice.
    choice: AgentChoice,
    usual: AgentChoice,
    /// The box the arrows are at: that of a row, or past them that of all.
    at: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    name: String,
    title: String,
    /// The branch that is on it already, or the one it gets.
    branch: String,
    stage: Option<Stage>,
    wanted: bool,
}

impl Row {
    fn of(topic: &Standing) -> Self {
        Self {
            name: topic.name.clone(),
            title: topic.title().to_owned(),
            branch: topic.from.clone().unwrap_or_else(|| topic.name.clone()),
            stage: topic.stage,
            wanted: false,
        }
    }

    fn is_idea(&self) -> bool {
        self.stage == Some(Stage::Idea)
    }

    /// What its agent is asked first. On an idea, what is to be decided comes
    /// before any work.
    fn request(&self) -> String {
        let request = first_request(&self.name, &self.title);
        if self.is_idea() {
            format!(
                "{request} It is still an idea: before you build anything, work out what there is \
                 to decide, and ask it."
            )
        } else {
            request
        }
    }
}

impl Several {
    /// What is not an idea any more is ticked, as far as there is room:
    /// whether an idea is to be worked on is for the user to say.
    fn new(project: String, mut rows: Vec<Row>, usual: AgentChoice) -> Self {
        let decided = rows.iter_mut().filter(|row| !row.is_idea());
        decided.take(MOST).for_each(|row| row.wanted = true);
        Self {
            project,
            rows,
            choice: usual.clone(),
            usual,
            at: None,
        }
    }

    fn wanted(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|row| row.wanted)
    }

    pub(crate) fn can_start(&self) -> bool {
        self.wanted().next().is_some()
    }

    /// Whether as many are ticked as can be.
    fn is_full(&self) -> bool {
        self.wanted().count() >= MOST.min(self.rows.len())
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
        let full = self.is_full();
        match self.rows.get_mut(at) {
            Some(row) if row.wanted => row.wanted = false,
            Some(row) => row.wanted = !full,
            None => {
                for (at, row) in self.rows.iter_mut().enumerate() {
                    row.wanted = !full && at < MOST;
                }
            }
        }
    }
}

impl Workspace {
    /// The topics of a project that an agent can be started on now: they lack
    /// nothing, and no agent is there, be it at rest.
    fn can_be_started(&self, project: &str) -> Vec<Row> {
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
                let known = self.worktree(&Place::of(tab));
                let branch = known.map_or(&tab.worktree, |known| &known.branch);
                Some(told.topics.of_branch(branch)?.name.clone())
            })
            .collect();
        taken.extend(self.agents_on_topics(project, &told.topics).into_keys());
        let topics = picture.roadmap.topics.iter();
        topics
            .filter(|topic| topic.state == State::Ready && !taken.contains(&topic.name))
            .map(Row::of)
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
        if self.agent_to_start(project).is_none() || self.can_be_started(project).len() < 2 {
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
        let Some(runs) = self.agent_to_start(&project) else {
            return;
        };
        let program = runs.program();
        let agents = self.agents_of(&project);
        let Some(agent) = (agents.iter()).find(|agent| Some(&agent.program) == program.first())
        else {
            return;
        };
        // Its model and its effort are those the user set for it.
        let usual = AgentChoice {
            agent: agent.name.clone(),
            ..AgentChoice::default()
        };
        let rows = self.can_be_started(&project);
        let several = Several::new(project, rows, usual);
        self.say(Said::Several(Box::new(several)), window, cx);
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
        let project = &several.project;
        let agents = self.agents_of(project);
        let agent = agents.iter().find(|one| one.name == several.choice.agent);
        let main = self.worktree(&Place::new(project, ""));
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
                        repository: project.clone(),
                        branch: row.branch.clone(),
                        base: String::new(),
                    }),
                    choice: Some(several.choice.clone()),
                    ..session_to_create(&[agent.program.clone(), row.request()])
                };
                (row.title.clone(), create)
            })
            .collect();
        let computer = self.computer_of(project);
        let daemons = self.daemons();
        self.projects.starting = true;
        let starting = cx.background_spawn(async move {
            let mut failed = Vec::new();
            for (title, create) in creates {
                if let Err(error) = daemons.create_session(&computer, create) {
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
        let rows: Vec<_> = (several.rows.iter().enumerate())
            .map(|(at, row)| {
                let stage = row.stage.map_or("", stage_in_words);
                line(at, format!("start:{}", row.name), row.wanted, cx).child(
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
        let all = if several.rows.len() > MOST {
            format!("The first {MOST}, which is the most at once")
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
            0 | 1 => "Start".to_owned(),
            count => format!("Start {count}"),
        };
        let agree = main_button("agree", agree, several.can_start(), false, look)
            .named(&self.drawn, || "agree".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(true, window, cx);
            }));
        let refuse = button("refuse", "Not now", false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        let text = "Each gets an agent in a worktree of its own. It is asked to work on its topic, \
                    to read its file first and to keep it up to date. On an idea, it first asks \
                    you what there is to decide.";
        Self::dialog_content(
            title,
            asked(look)
                .child(
                    // As many as there are, without the buttons going away.
                    div()
                        .id("topics-to-start")
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(rows),
                )
                .child(all)
                .children(self.runs_with(several, look, cx))
                .child(div().text_color(colors.dim).child(text)),
            "Enter starts them, Space ticks",
            [Some(refuse), Some(agree)],
            look,
        )
    }

    /// What there is to choose from for all of them: a line for each part that
    /// leaves a choice.
    fn runs_with(&self, several: &Several, look: Look, cx: &mut Context<Self>) -> Vec<Div> {
        let agents = self.agents_of(&several.project);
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

    fn several(stages: &[Stage]) -> Several {
        let rows = stages.iter().enumerate().map(|(at, stage)| Row {
            name: format!("t{at}"),
            title: format!("Topic {at}"),
            branch: format!("t{at}"),
            stage: Some(*stage),
            wanted: false,
        });
        Several::new("app".to_owned(), rows.collect(), AgentChoice::default())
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
