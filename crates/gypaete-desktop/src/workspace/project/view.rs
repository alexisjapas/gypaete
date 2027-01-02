//! How the page of a project is drawn: each section by a function of its
//! own, in the order [`SECTIONS`](super::SECTIONS) gives.

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, SharedString, Stateful, Window,
    div, list, prelude::*, relative,
};
use gypaete_client::{Apart, BranchOverview, Overview, SessionInfo, Status};

use super::topics::agent_in_words;
use super::{Part, SECTIONS, Section, Told, Trouble, part_at};
use crate::computers::{bare, computer_of};
use crate::drawn::Named as _;
use crate::marks::MARK;
use crate::places::{self, Line, Row};
use crate::prose;
use crate::status::{self, Mark, commits_in_words};
use crate::theme::{PAGE_TITLE_SIZE, TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::workspace::Workspace;
use crate::workspace::list::{name_of_line, name_of_part};
use crate::workspace::look::{Look, SECTION_TITLE_SIZE, TITLE_SIZE, Tip, small, small_said};
use crate::workspace::remotes;
use crate::workspace::usage::{now, span};
use crate::zoom::{self, Px, px};

/// How wide what the page says is at most, as the settings are, and how wide
/// all of it is where there are topics: a graph takes the room there is.
const WIDTH: Px = Px(760.);
pub(in crate::workspace) const WIDE: Px = Px(1560.);
/// What is on both sides of the page.
pub(in crate::workspace) const AROUND: Px = Px(32.);
/// How high the highest day of the last weeks is.
const DAYS_HEIGHT: f32 = 40.;
/// How many of the branches that are merged are named.
const MERGED_NAMED: usize = 12;

/// How long ago something was, in a sentence that goes on.
fn ago(then: i64, now: i64) -> String {
    match now.saturating_sub(then) {
        ..60 => "just now".to_owned(),
        since => format!("{} ago", span(since)),
    }
}

/// The day that is so many before today.
fn day_in_words(before: usize) -> String {
    match before {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        before => format!("{before} days ago"),
    }
}

/// How far a branch is from the main working tree: what it has that this one
/// does not, and what it lacks. Nothing for one that is at the same commit.
fn apart_in_words(branch: &BranchOverview) -> Option<String> {
    let Some(Apart { ahead, behind }) = branch.apart else {
        return Some("not known how far".to_owned());
    };
    match (ahead, behind) {
        (0, 0) => None,
        (0, behind) => Some(format!("{behind} behind")),
        (ahead, 0) => Some(format!("{ahead} ahead")),
        (ahead, behind) => Some(format!("{ahead} ahead · {behind} behind")),
    }
}

/// Whether a session is that of an agent: one Gypaete has a color for, or
/// one that says what it does.
fn is_agent(tab: &SessionInfo, look: Look) -> bool {
    look.colors.agent(status::agent(tab)).is_some()
        || !tab.agent.is_empty()
        || tab.status != Status::None
}

/// A title, and a box with a line for each thing that goes under it.
pub(super) fn group(title: Voices, lines: Vec<AnyElement>, look: Look) -> Div {
    let colors = look.colors;
    let lines = lines.into_iter().enumerate().map(|(index, line)| {
        div()
            .when(index > 0, |line| {
                line.border_t_1().border_color(colors.line)
            })
            .child(line)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(section_title(title))
        .child(
            div()
                .rounded(px(6.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.raised)
                .children(lines),
        )
}

fn section_title(title: Voices) -> Div {
    div()
        .font_family(TITLE_FONT)
        .text_size(SECTION_TITLE_SIZE)
        .child(title)
}

impl Workspace {
    /// The page of the project that is open, in the place of the terminals.
    pub(in crate::workspace) fn project_page(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let told = self
            .project_open()
            .and_then(|project| self.projects.told.get(project));
        let Some(told) = told else {
            return div().size_full().into_any_element();
        };
        told.zoom.again_if_zoomed(&told.rows);
        // The rows are drawn after it is told whether something turns.
        let project = self.others.shown_as(&self.place.repository).to_owned();
        if self.sessions.iter().any(|tab| {
            self.others.shown_as(&tab.repository) == project && status::mark(tab) == Mark::Working
        }) {
            self.turns.set(look.moves);
        }
        div()
            .id("project-page")
            .named(&self.drawn, || "project-page".to_owned())
            .relative()
            .size_full()
            .child(
                list(
                    told.rows.clone(),
                    cx.processor(move |this, row: usize, window, cx| {
                        this.project_row(row, look, window, cx)
                    }),
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// One row of the page, in the middle of the room there is.
    fn project_row(
        &self,
        row: usize,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((project, told)) = self
            .project_open()
            .and_then(|project| Some((project, self.projects.told.get(project)?)))
        else {
            return div().into_any_element();
        };
        let blocks = told.blocks();
        let rows = SECTIONS.len() + blocks.len();
        let Some(part) = part_at(row, blocks.len()) else {
            return div().into_any_element();
        };
        let drawn = match part {
            Part::Section(section) => self
                .project_section(section, project, told, look, window, cx)
                // What parts it from what is above it.
                .map(|drawn| {
                    let above = if look.compact { px(14.) } else { px(24.) };
                    let drawn = div().child(drawn);
                    drawn.when(row > 0, |drawn| drawn.pt(above))
                }),
            Part::Block(_) if self.projects.setup => None,
            Part::Block(at) => blocks
                .get(at)
                .map(|block| div().child(prose::block(at, block, self.prose_inks(look)))),
        };
        let around = if look.compact { Px(14.) } else { AROUND };
        // Lines of text are as long as they can be read.
        let text = matches!(part, Part::Block(_));
        let width = if told.topics.are_there() { WIDE } else { WIDTH };
        div()
            .w_full()
            .px(around)
            .when(row == 0, |line| line.pt(around))
            .when(row + 1 == rows, |line| line.pb(around))
            .flex()
            .justify_center()
            .children(drawn.map(|drawn| {
                let drawn = drawn.w_full().when(text, |drawn| drawn.max_w(WIDTH));
                div().w_full().max_w(width).child(drawn)
            }))
            .into_any_element()
    }

    /// A section of the page, or nothing where it has nothing to say.
    fn project_section(
        &self,
        section: Section,
        project: &str,
        told: &Told,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        match section {
            Section::Head => Some(self.project_head(project, told, look, cx)),
            Section::Setup if self.projects.setup => {
                Some(self.project_setup(project, told, look, cx))
            }
            // What is set up is a page of its own.
            Section::Setup => None,
            _ if self.projects.setup => None,
            Section::Waiting => self.project_waiting(project, told, look, cx),
            Section::Topics if told.topics.are_none() => Some(how_topics_begin(look)),
            Section::Topics => {
                let picture = self.picture_of(project, told, self.room_of_topics())?;
                Some(self.project_topics(project, told, &picture, look, cx))
            }
            Section::Topic => {
                let picture = self.picture_of(project, told, self.room_of_topics())?;
                Some(self.project_topic(project, told, &picture, look, window, cx))
            }
            Section::Work => Some(self.project_work(project, told, look, cx)),
            Section::Activity if told.topics.are_there() => {
                Some(self.project_activity(project, told, look))
            }
            Section::Activity => None,
            Section::Branches => project_branches(told.overview.as_ref()?, look),
            Section::Readme => project_readme(told, look),
        }
    }

    // ---------------------------------------------------------------- Head

    /// What it is called, when it was last worked on, and a few numbers.
    fn project_head(&self, project: &str, told: &Told, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let title = div()
            .flex()
            .items_baseline()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(PAGE_TITLE_SIZE)
                    .child(SharedString::from(bare(project).to_owned())),
            )
            .children(self.computer_label(project).map(|computer| {
                small(computer)
                    .flex_shrink_0()
                    .text_color(colors.dim)
                    .when(self.others.is_away(project), |label| label.italic())
            }));
        let quiet = |words: Voices| small_said(words).text_color(colors.dim);
        let trouble = match (&told.trouble, &told.overview) {
            (Some(Trouble::TooOld), _) => Some(quiet(Voices::theirs(format!(
                "{} Until then it does not tell of the branches, of what was committed lately \
                 nor of the README.",
                self.older_gypaete(computer_of(project)),
            )))),
            (Some(Trouble::Failed(why)), _) => Some(
                small(format!("What git knows of it cannot be read: {why}"))
                    .text_color(colors.failed),
            ),
            (None, None) if self.answers(project) => Some(quiet(Voices::ours("Reading…"))),
            (None, None) => Some(quiet(Voices::ours("Its computer does not answer"))),
            (None, Some(_)) => None,
        };
        let words = div().flex_1().min_w(px(200.)).flex().flex_col().gap(px(2.));
        // With topics, where they stand is what matters the most.
        if let Some(picture) = self.picture_of(project, told, self.room_of_topics()) {
            let summary = self.topics_summary(project, &picture);
            let head = div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(px(12.))
                .child(
                    words
                        .child(title)
                        .children((!summary.is_empty()).then(|| {
                            div()
                                .text_color(colors.dim)
                                .child(SharedString::from(summary))
                        }))
                        .children(trouble),
                )
                .children(self.several_button(project, look, cx))
                .children(self.auto_button(project, look, cx))
                .child(self.views_switch(true, look, cx));
            return div()
                .flex()
                .flex_col()
                .gap(if look.compact { px(8.) } else { px(14.) })
                .child(head)
                .children(self.auto_strip(project, look, cx));
        }
        let words = words.child(title);
        if self.projects.setup {
            return div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(px(12.))
                .child(words)
                .child(self.views_switch(false, look, cx));
        }
        let overview = told.overview.as_ref();
        div()
            .flex()
            .flex_col()
            .gap(if look.compact { px(8.) } else { px(14.) })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(12.))
                    .child(
                        words
                            .children(overview.map(|overview| last_commit(overview, look)))
                            .children(trouble),
                    )
                    .child(self.views_switch(false, look, cx)),
            )
            .children(overview.and_then(|overview| days_strip(&overview.days, look)))
            .child(self.project_numbers(project, overview, look))
    }

    /// What was committed lately and a few numbers, under the topics.
    fn project_activity(&self, project: &str, told: &Told, look: Look) -> Div {
        let overview = told.overview.as_ref();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_title(Voices::ours("Activity")))
            .children(overview.map(|overview| last_commit(overview, look)))
            .children(overview.and_then(|overview| days_strip(&overview.days, look)))
            .child(self.project_numbers(project, overview, look))
    }

    /// How wide the graph of the topics can be, without zoom: it is drawn with
    /// it.
    pub(super) fn room_of_topics(&self) -> f32 {
        let room = (self.room_of_page() - AROUND * 2.).min(WIDE.on_screen());
        zoom::without(room).as_f32()
    }

    fn project_numbers(&self, project: &str, overview: Option<&Overview>, look: Look) -> Div {
        let lines = self.lines_of_project(project);
        let worktrees = lines.iter().filter(|line| line.place.is_attached()).count();
        let tabs = lines
            .iter()
            .flat_map(|line| places::tabs(&self.sessions, &line.place));
        let working = tabs
            .filter(|tab| status::mark(tab) == Mark::Working)
            .count();
        let one_or = |count: u64, one: &'static str, several: &'static str| {
            if count == 1 { one } else { several }
        };
        let mut numbers: Vec<(u64, Voices)> = Vec::new();
        if let Some(overview) = overview {
            let week: u32 = overview.days.iter().rev().take(7).sum();
            // Those of the last days are of every branch.
            let commits = one_or(overview.commits, "commit", "commits");
            let commits = Voices::ours(commits);
            numbers.push((
                overview.commits,
                if overview.branch.is_empty() {
                    commits
                } else {
                    commits.and_ours(" on ").and_theirs(&overview.branch)
                },
            ));
            numbers.push((week.into(), Voices::ours("in the last 7 days")));
            let branches = overview.branches.len() as u64 + overview.left_out;
            numbers.push((
                branches,
                Voices::ours(one_or(branches, "branch", "branches")),
            ));
        }
        let worktrees = worktrees as u64;
        numbers.push((
            worktrees,
            Voices::ours(one_or(worktrees, "worktree", "worktrees")),
        ));
        let working = working as u64;
        numbers.push((
            working,
            Voices::ours(one_or(working, "agent at work", "agents at work")),
        ));
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(28.))
            .gap_y(px(6.))
            // What there is none of is not told: its number would be a ring.
            .children(numbers.into_iter().filter(|(number, _)| *number > 0).map(
                |(number, of_what)| {
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_family(TITLE_FONT)
                                .text_size(TITLE_SIZE)
                                .child(SharedString::from(number.to_string())),
                        )
                        .child(small_said(of_what).pb(px(3.)).text_color(look.colors.dim))
                },
            ))
    }

    // ------------------------------------------------------------- Waiting

    /// What waits for the user there: what they have to decide in gold, what
    /// can be merged and the agents that cannot go on. Nothing when nothing
    /// does.
    fn project_waiting(
        &self,
        project: &str,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let around = if look.compact { Px(14.) } else { AROUND };
        let width = if told.topics.are_there() { WIDE } else { WIDTH };
        let room = (self.room_of_page() - around * 2.).min(width.on_screen());
        let blocks = self.blocks_of_what_waits(Some(project), room, look, cx)?;
        Some(
            div()
                .named(&self.drawn, || "project-waiting".to_owned())
                .relative()
                .child(blocks),
        )
    }

    // ---------------------------------------------------------------- Work

    /// The lines of the list under a repository, those of the other
    /// computers that have it as well.
    fn lines_of_project(&self, project: &str) -> Vec<Line> {
        let shown = self.others.shown_as(project);
        let rows = self.rows().into_iter();
        rows.filter_map(|row| match row {
            Row::Worktree(line) if self.others.shown_as(&line.place.repository) == shown => {
                Some(line)
            }
            _ => None,
        })
        .collect()
    }

    /// The working trees, with who works in each. Where there are topics, what
    /// is on none of them is apart.
    fn project_work(&self, project: &str, told: &Told, look: Look, cx: &mut Context<Self>) -> Div {
        let mut on_topics = Vec::new();
        let mut others = Vec::new();
        let are_topics = told.topics.are_there();
        for (index, line) in self.lines_of_project(project).iter().enumerate() {
            let topic = self.topic_of(told, &line.place);
            let is_apart = are_topics && line.place.is_attached() && topic.is_none();
            let drawn = {
                let place = &line.place;
                // The branches are those of the repository that was asked.
                let branch = told
                    .overview
                    .as_ref()
                    .filter(|_| place.repository == project && place.is_attached())
                    .and_then(|overview| {
                        let mut branches = overview.branches.iter();
                        branches.find(|branch| branch.worktree.as_ref() == Some(&place.worktree))
                    });
                self.project_place(index, line, branch, topic, look, cx)
            };
            if is_apart {
                others.push(drawn);
            } else {
                on_topics.push(drawn);
            }
        }
        let apart =
            (!others.is_empty()).then(|| group(Voices::ours("Without a topic"), others, look));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(group(Voices::ours("Work under way"), on_topics, look))
            .children(apart)
    }

    /// One working tree: its branch, how far it is, what is said of it and
    /// its agents. A click goes there.
    fn project_place(
        &self,
        index: usize,
        line: &Line,
        branch: Option<&BranchOverview>,
        topic: Option<String>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let place = &line.place;
        let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let away = self.others.is_away(&place.repository);
        // As wide where there is none: the names are in one column.
        let mark = match self.mark_of(place, &tabs) {
            Some(mark) => self.mark_of_line(MARK, Some(mark), false, colors.dim, look),
            None => div().size(MARK).into_any_element(),
        };
        let mut aside: Vec<String> = Vec::new();
        if !place.is_attached() {
            aside.push("main working tree".to_owned());
        }
        aside.extend(topic);
        aside.extend(branch.and_then(apart_in_words));
        aside.extend(remotes::on_the_line(worktree));
        aside.extend(branch.map(|branch| ago(branch.committed_at, now())));
        let on = computer_of(&place.repository).map(|computer| {
            small(computer.to_owned())
                .flex_shrink_0()
                .text_color(colors.dim)
                .when(away, |label| label.italic())
        });
        let end = self.end_button(
            ("project-end", index),
            format!("project-end:{}", name_of_part(place)),
            place,
            false,
            look,
            cx,
        );
        let (agents, others): (Vec<&SessionInfo>, Vec<&SessionInfo>) =
            tabs.iter().copied().partition(|tab| is_agent(tab, look));
        let agents: Vec<AnyElement> = agents
            .into_iter()
            .map(|tab| self.project_agent(tab, look, cx))
            .collect();
        let terminals = match others.len() {
            0 => None,
            1 => Some("1 terminal".to_owned()),
            count => Some(format!("{count} terminals")),
        };
        // What its only agent says is on the line of that one.
        let words = self
            .words_of_place(place, &tabs)
            .filter(|_| agents.is_empty() || self.end_of(place).is_some())
            .or_else(|| {
                // The last thing that was done there, where nobody is.
                let branch = branch.filter(|branch| tabs.is_empty() && !branch.is_merged())?;
                Some(Voices::theirs(&branch.subject))
            });
        let to_show = place.clone();
        let first = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(name_of_line(place, worktree))),
            )
            .child(small(aside.join(" · ")).text_color(colors.dim));
        let first = div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(first.flex_1().min_w_0())
            .children(on)
            .children(end);
        div()
            .id(("project-place", index))
            .named(&self.drawn, || format!("project-{}", name_of_part(place)))
            .relative()
            .px(px(14.))
            .py(px(9.))
            .flex()
            .items_start()
            .gap(px(10.))
            .cursor_pointer()
            .hover(move |style| style.bg(colors.accent.opacity(0.06)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.reach_again(&to_show.repository, window, cx);
                this.visit(to_show.clone(), window, cx);
            }))
            .child(div().flex_shrink_0().pt(px(2.)).child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(first)
                    .children(words.map(|words| {
                        small_said(words)
                            .overflow_hidden()
                            .text_ellipsis()
                            .line_clamp(2)
                            .text_color(colors.dim)
                    }))
                    .children(agents)
                    .children(
                        terminals.map(|terminals| small(terminals).ours().text_color(colors.dim)),
                    ),
            )
            .into_any_element()
    }

    /// An agent of a working tree: its state, what it is about and the model
    /// it runs. A click goes to its terminal.
    fn project_agent(&self, tab: &SessionInfo, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let id = tab.id.clone();
        let state = self.mark_of_tab(tab);
        let mark = self.mark_of_line(MARK, Some(state), false, colors.dim, look);
        let said = match state {
            Mark::Waiting | Mark::Working => {
                Some(Voices::ours(agent_in_words(state, self.doing(tab))))
            }
            _ => status::badge(tab).map(|badge| badge.text),
        };
        let edge = colors.agent(status::agent(tab)).map(|agent| {
            div()
                .flex_shrink_0()
                .w(px(3.))
                .h(px(15.))
                .rounded(px(2.))
                .bg(agent.full)
        });
        let model = status::model_name(tab);
        let title = Voices::theirs(status::label_without_sign(tab));
        div()
            .id(ElementId::Name(format!("project-agent:{id}").into()))
            .named(&self.drawn, || format!("project-agent:{id}"))
            .relative()
            .mt(px(4.))
            .mx(px(-6.))
            .px(px(6.))
            .py(px(2.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(5.))
            .when(tab.stopped, |line| line.text_color(colors.dim))
            .hover(move |style| style.bg(colors.accent.opacity(0.1)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                // The line it is in goes to the working tree.
                cx.stop_propagation();
                this.select(id.clone(), window, cx);
            }))
            .children(edge)
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(10.))
                    .child(div().min_w_0().truncate().child(title))
                    .children(
                        said.map(|said| {
                            small_said(said).min_w_0().truncate().text_color(colors.dim)
                        }),
                    ),
            )
            .children(model.map(|model| small(model).flex_shrink_0().text_color(colors.dim)))
            .into_any_element()
    }
}

/// How the topics of a project begin, where it has none.
fn how_topics_begin(look: Look) -> Div {
    small(
        "No topics yet. Ask an agent to write down what this project works on: \
         \u{201c}gypaete topic new\u{201d} makes a small file for each topic, and they are shown \
         here as a graph.",
    )
    .text_color(look.colors.dim)
}

/// When something was committed last, and where.
fn last_commit(overview: &Overview, look: Look) -> Div {
    // The branches come with the last one that was committed to first.
    let words = match overview.branches.first() {
        None => Voices::ours("Nothing is committed yet"),
        Some(last) => {
            let when = ago(last.committed_at, now());
            Voices::ours(format!("Last commit {when} on "))
                .and_theirs(&last.name)
                .then_theirs(&last.subject)
        }
    };
    small_said(words).truncate().text_color(look.colors.dim)
}

/// How much was committed each day, the last one today: a bar for each, and
/// a line where nothing was. Nothing without a day to tell of.
fn days_strip(days: &[u32], look: Look) -> Option<Div> {
    if days.is_empty() {
        return None;
    }
    let colors = look.colors;
    let most = days.iter().copied().max().unwrap_or(0).max(1);
    let last = days.len() - 1;
    let bars = days.iter().enumerate().map(|(index, count)| {
        let bar = match count {
            0 => div().h(px(1.)).bg(colors.line),
            // The least is told from nothing.
            count => div()
                .h(px((DAYS_HEIGHT * *count as f32 / most as f32).max(4.)))
                .rounded_t(px(1.))
                .bg(colors.title_on_stone),
        };
        let tip = format!(
            "{} {}",
            commits_in_words((*count).into()),
            day_in_words(last - index)
        );
        // The pointer finds it over its whole height.
        div()
            .id(("project-day", index))
            .flex_1()
            .h_full()
            .pr(px(1.))
            .flex()
            .flex_col()
            .justify_end()
            .tooltip(Tip::ours(tip, look))
            .child(bar.w_full())
    });
    let weeks = days.len().div_ceil(7);
    let total: u64 = days.iter().map(|count| u64::from(*count)).sum();
    let under = |words: String| small(words).ours().text_color(colors.dim);
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .w_full()
                    .h(px(DAYS_HEIGHT))
                    .flex()
                    .items_end()
                    .children(bars),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(12.))
                    .child(under(format!(
                        "{} in {weeks} weeks",
                        commits_in_words(total)
                    )))
                    .child(under("today".to_owned())),
            ),
    )
}

/// The branches no working tree has: those that have something the main one
/// lacks, a line each, and the names of the others.
fn project_branches(overview: &Overview, look: Look) -> Option<Div> {
    let colors = look.colors;
    let now = now();
    let elsewhere = overview.branches.iter();
    let (merged, others): (Vec<&BranchOverview>, Vec<&BranchOverview>) = elsewhere
        .filter(|branch| branch.worktree.is_none())
        .partition(|branch| branch.is_merged());
    if merged.is_empty() && others.is_empty() {
        return None;
    }
    let mut lines: Vec<AnyElement> = others
        .into_iter()
        .map(|branch| {
            let mut aside: Vec<String> = apart_in_words(branch).into_iter().collect();
            aside.push(ago(branch.committed_at, now));
            div()
                .px(px(14.))
                .py(px(7.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(12.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(branch.name.clone())),
                        )
                        .child(small(aside.join(" · ")).text_color(colors.dim)),
                )
                .child(
                    small(branch.subject.clone())
                        .truncate()
                        .text_color(colors.dim),
                )
                .into_any_element()
        })
        .collect();
    let quiet = |words: Voices| {
        small_said(words)
            .px(px(14.))
            .py(px(7.))
            .line_height(relative(1.4))
            .text_color(colors.dim)
            .into_any_element()
    };
    if !merged.is_empty() {
        let names: Vec<&str> = merged
            .iter()
            .take(MERGED_NAMED)
            .map(|branch| branch.name.as_str())
            .collect();
        let words = Voices::ours("Merged").then_theirs(names.join(", "));
        lines.push(quiet(match merged.len().saturating_sub(MERGED_NAMED) {
            0 => words,
            more => words.and_ours(format!(" and {more} more")),
        }));
    }
    if overview.left_out > 0 {
        let words = match overview.left_out {
            1 => "One older branch is not shown".to_owned(),
            count => format!("{count} older branches are not shown"),
        };
        lines.push(quiet(Voices::ours(words)));
    }
    Some(group(Voices::ours("Other branches"), lines, look))
}

/// What is above the text of the README: what the file is called.
fn project_readme(told: &Told, look: Look) -> Option<Div> {
    let colors = look.colors;
    let readme = told.readme.as_ref()?;
    if readme.blocks.is_empty() {
        return None;
    }
    let name = Voices::theirs(&readme.name);
    let name = if readme.cut {
        name.and_ours(" · only its beginning")
    } else {
        name
    };
    Some(
        div().pb(px(10.)).child(
            div()
                .pt(px(8.))
                .border_t_1()
                .border_color(colors.line)
                .child(small_said(name).text_color(colors.dim)),
        ),
    )
}

/// What is on both sides of the name of a project in the list.
pub(in crate::workspace) const NAME_PADDING: Px = Px(5.);

/// The name of a project in the list, which opens its page.
pub(in crate::workspace) fn name_shown(
    name: Stateful<Div>,
    shown: bool,
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    let name = name
        .mr(px(4.))
        .px(NAME_PADDING)
        .rounded(px(6.))
        .cursor_pointer();
    if shown {
        name.bg(colors.accent).text_color(colors.on_accent)
    } else {
        name.hover(move |style| style.bg(crate::workspace::look::touched(&colors)))
    }
}
