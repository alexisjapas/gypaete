//! How the page of all projects is drawn: what waits for the user in gold,
//! then a line for each project, whose parts go one under the other where
//! there is no room for them side by side.

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, Pixels, SharedString,
    Stateful, div, list, prelude::*, px,
};
use gypaete_client::{Overview, SessionInfo};
use gypaete_topics::roadmap::{Roadmap, Standing, State};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::{ABOVE, Target, Waits};
use crate::computers::{bare, computer_of};
use crate::drawn::Named as _;
use crate::marks::{self, MARK};
use crate::places::Place;
use crate::status::{self, Mark, commits_in_words};
use crate::theme::{Colors, PAGE_TITLE_SIZE, TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::workspace::Workspace;
use crate::workspace::list::name_of_line;
use crate::workspace::look::{
    ALL_PROJECTS, Look, SMALL_TEXT_SIZE, TERMINALS, TITLE_SIZE, Tip, button, small, small_said,
    touched,
};
use crate::workspace::project::topics::{first_to_look_at, is_idea, state_in_words, things};
use crate::workspace::project::view::{AROUND, WIDE};
use crate::workspace::project::{Told, Trouble};
use crate::workspace::usage::now;

/// How large the title is where there is room, and the name of a project.
const LARGE_TITLE: Pixels = px(42.);
const NAME: Pixels = px(27.);
/// How wide the page is for the parts of a line to be side by side, and for
/// two of them to be.
const FOUR: Pixels = px(780.);
const TWO: Pixels = px(480.);
/// What is between the parts of a line.
const BETWEEN: Pixels = px(26.);
/// How wide the last part of a line is: the others share the rest.
const ACTIVITY: Pixels = px(DAYS as f32 * DAY + (DAYS - 1) as f32 * BETWEEN_DAYS);
/// How wide a card of what waits is at least.
const CARD: Pixels = px(260.);
/// How wide the room of the page is for two of them to be side by side.
pub(super) const CARDS_SIDE_BY_SIDE: Pixels = px(600.);
/// The days that are drawn, the last one today.
const DAYS: usize = 16;
const DAY: f32 = 8.;
const BETWEEN_DAYS: f32 = 3.;
const DAYS_HEIGHT: f32 = 38.;
/// The square of a topic, and the sign in it.
const SQUARE: Pixels = px(14.);
const SIGN: Pixels = px(10.);
/// How many topics have a square: those that are finished are left out first.
const SQUARES: usize = 42;
/// How many agents of a project have a line.
const AGENTS: usize = 3;
/// With more projects than this, their lines are closer.
const FEW: usize = 8;

/// How high the way to the page is in the folded list, with what is around
/// it.
pub(in crate::workspace) const HOME_CELL: Pixels = px(36.);

/// The day something was, here.
fn day_of(seconds: i64) -> Option<Date> {
    let when = Timestamp::from_second(seconds).ok()?;
    Some(when.to_zoned(TimeZone::system()).date())
}

/// How many days are between two days.
fn days_between(then: Date, today: Date) -> i32 {
    then.until(today).map_or(0, |span| span.get_days())
}

/// A day, as one says it `today`.
fn day_in_words(then: Date, today: Date) -> String {
    match days_between(then, today) {
        ..=0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ if then.year() == today.year() => then.strftime("%-d %B").to_string(),
        _ => then.strftime("%-d %B %Y").to_string(),
    }
}

/// How many agents work on how many projects, and how many things wait.
/// `elsewhere` are those that work in no project.
fn summary(working: usize, projects: usize, elsewhere: usize, waits: usize) -> String {
    let work = |count: usize| things(count, "agent works", "agents work");
    let mut work = match (working, elsewhere) {
        (0, 0) => "No agent is at work".to_owned(),
        (0, elsewhere) => format!("{} outside of any project", work(elsewhere)),
        (working, _) => format!(
            "{} on {}",
            work(working),
            things(projects, "project", "projects")
        ),
    };
    if working > 0 && elsewhere > 0 {
        work.push_str(&format!(", and {elsewhere} outside of any"));
    }
    match waits {
        0 => format!("{work}. Nothing waits for you."),
        waits => format!(
            "{work}. {}.",
            things(waits, "thing waits for you", "things wait for you")
        ),
    }
}

/// Where the square of a topic is among those of its project: from what is
/// there to what is far. What will not be done has none.
fn rank(state: State) -> Option<u8> {
    Some(match state {
        State::Shipped => 0,
        State::Trial => 1,
        State::Working => 2,
        State::Waiting => 3,
        State::Ready => 4,
        State::Missing(_) => 5,
        State::Paused => 6,
        State::Dropped => return None,
    })
}

/// The topics that have a square, in their order.
fn in_squares(roadmap: &Roadmap) -> Vec<&Standing> {
    let ranked = roadmap.topics.iter();
    let mut ranked: Vec<(u8, &Standing)> = ranked
        .filter_map(|topic| Some((rank(topic.state)?, topic)))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, topic)| topic).collect()
}

/// What is said under the squares: what can be done and what cannot. Where
/// there is nothing of it, what there is.
fn topics_in_words(roadmap: &Roadmap) -> String {
    let count = |is_one: &dyn Fn(&Standing) -> bool| {
        roadmap.topics.iter().filter(|topic| is_one(topic)).count()
    };
    let of = |state: State| count(&|topic| topic.state == state);
    let ready = |idea: bool| count(&|it| it.state == State::Ready && is_idea(it) == idea);
    let waiting = match of(State::Waiting) {
        1 => "waits for you",
        _ => "wait for you",
    };
    let first = [
        (of(State::Waiting), waiting),
        (ready(false), "can go on"),
        (ready(true), "can start"),
        (
            count(&|it| matches!(it.state, State::Missing(_))),
            "blocked",
        ),
    ];
    let otherwise = [
        (of(State::Working), "under way"),
        (of(State::Trial), "being tried"),
        (of(State::Shipped), "shipped"),
        (of(State::Paused), "put aside"),
        (of(State::Dropped), "dropped"),
    ];
    let words = |counts: &[(usize, &str)]| {
        let some = counts.iter().filter(|(count, _)| *count > 0);
        // A line is not cut between a number and what it counts.
        let some: Vec<String> = some
            .map(|(count, words)| format!("{count} {words}").replace(' ', "\u{a0}"))
            .collect();
        some.join(", ")
    };
    match words(&first) {
        nothing if nothing.is_empty() => words(&otherwise),
        first => first,
    }
}

/// The ground of the square of a topic, and its sign.
fn square_colors(state: State, colors: &Colors) -> (Hsla, Hsla) {
    let on = colors.background;
    match state {
        State::Shipped => (colors.done, on),
        State::Trial => (colors.done.opacity(0.55), on),
        State::Working => (colors.working, on),
        State::Waiting => (colors.gold, on),
        State::Ready => (colors.lit, on),
        State::Missing(_) | State::Paused | State::Dropped => (colors.quiet_line, colors.dim),
    }
}

/// How high the bar of a day is, next to the `most` of any day of any
/// project. A day with a tenth of the commits of another is seen all the
/// same: what is drawn is the square root.
fn bar_height(count: u32, most: u32) -> f32 {
    match count {
        0 => 2.,
        count => (DAYS_HEIGHT * (count as f32 / most.max(1) as f32).sqrt()).max(4.),
    }
}

/// The last days of a project, the last one today.
fn last_days(overview: &Overview) -> &[u32] {
    let days = &overview.days;
    &days[days.len().saturating_sub(DAYS)..]
}

/// What the tests ask a card by.
fn name_of_card(waits: &Waits) -> String {
    match waits {
        Waits::Agent(session) => format!("waits:{session}"),
        Waits::Question(id) => format!("waits:question:{id}"),
        Waits::Ready(place) => format!("waits:{}/{}", place.repository, place.worktree),
    }
}

/// What a line says of a project where one of its parts would be.
fn quiet(words: impl AsRef<str>, look: Look) -> Div {
    small_said(Voices::ours(words)).text_color(look.colors.dim)
}

impl Workspace {
    // ------------------------------------------------------- In the list

    /// The way to the page, above the projects in the list.
    pub(in crate::workspace) fn home_in_the_list(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.way_home(look, cx)
            .mx(px(8.))
            .mt(px(8.))
            .px(px(10.))
            .py(px(5.))
            .ours()
            .child(ALL_PROJECTS)
    }

    /// The same where the list is folded: a sign.
    pub(in crate::workspace) fn home_in_the_folded_list(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let color = if self.home_open() {
            colors.on_accent
        } else {
            colors.dim_on_stone
        };
        div()
            .flex_shrink_0()
            .h(HOME_CELL)
            .px(px(8.))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(colors.line_on_stone)
            .child(
                self.way_home(look, cx)
                    .flex_1()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(Tip::ours(ALL_PROJECTS.to_owned(), look))
                    .child(marks::register(px(16.), color)),
            )
    }

    fn way_home(&self, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = look.colors;
        let way = div()
            .id("all-projects")
            .named(&self.drawn, || "all-projects".to_owned())
            .relative()
            .flex_shrink_0()
            .rounded(px(6.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_home(window, cx)));
        if self.home_open() {
            way.bg(colors.accent).text_color(colors.on_accent)
        } else {
            way.text_color(colors.dim_on_stone)
                .hover(move |style| style.bg(touched(&colors)))
        }
    }

    // ---------------------------------------------------------- The page

    /// The page of all projects, in the place of the terminals.
    pub(in crate::workspace) fn home_page(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let home = &self.projects.home;
        home.hold(self.home_projects().len());
        // The rows are drawn after it is told whether something turns.
        if self
            .sessions
            .iter()
            .any(|tab| status::mark(tab) == Mark::Working)
        {
            self.turns.set(look.moves);
        }
        div()
            .id("home-page")
            .named(&self.drawn, || "home-page".to_owned())
            .relative()
            .size_full()
            .child(
                list(
                    home.rows.clone(),
                    cx.processor(move |this, row: usize, _, cx| this.home_row(row, look, cx)),
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn home_row(&self, row: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let projects = self.home_projects();
        let drawn = match row {
            0 => Some(self.home_head(&projects, look)),
            1 => self.home_waits(look, cx),
            row => match projects.get(row - ABOVE) {
                Some(project) => {
                    let line = self.home_line(project, row == ABOVE, projects.len(), look, cx);
                    Some(line)
                }
                None => Some(self.home_add(look, cx)),
            },
        };
        let around = if look.compact { px(14.) } else { AROUND };
        div()
            .w_full()
            .px(around)
            .when(row == 0, |line| line.pt(around))
            .when(row == ABOVE + projects.len(), |line| line.pb(around))
            .flex()
            .justify_center()
            .children(drawn.map(|drawn| div().w_full().max_w(WIDE).child(drawn)))
            .into_any_element()
    }

    /// The title, and how it goes in one sentence.
    fn home_head(&self, projects: &[String], look: Look) -> Div {
        let colors = look.colors;
        let working = self
            .sessions
            .iter()
            .filter(|tab| self.mark_of_tab(tab) == Mark::Working);
        let mut on: Vec<&str> = Vec::new();
        let (mut in_projects, mut elsewhere) = (0, 0);
        for tab in working {
            let project = self.others.shown_as(&tab.repository);
            if projects.iter().any(|known| known == project) {
                in_projects += 1;
                if !on.contains(&project) {
                    on.push(project);
                }
            } else {
                elsewhere += 1;
            }
        }
        let words = summary(in_projects, on.len(), elsewhere, self.what_waits().len());
        let narrow = self.beside.room < px(520.);
        let size = if look.compact || narrow {
            PAGE_TITLE_SIZE
        } else {
            LARGE_TITLE
        };
        div()
            .pb(px(if look.compact { 10. } else { 20. }))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(size)
                    .line_height(size * 1.15)
                    .child(ALL_PROJECTS),
            )
            .child(
                div()
                    .text_color(colors.dim)
                    .child(SharedString::from(words)),
            )
            .children(self.older_daemons(projects).map(|words| {
                small(words)
                    .named(&self.drawn, || "home-too-old".to_owned())
                    .relative()
                    .pt(px(8.))
                    .text_color(colors.dim)
            }))
    }

    /// Which daemons are older than this window, said once for all of their
    /// projects.
    fn older_daemons(&self, projects: &[String]) -> Option<String> {
        let mut of: Vec<Option<&str>> = Vec::new();
        for project in projects {
            let told = self.projects.told.get(project);
            let computer = computer_of(project);
            if told.is_some_and(|told| told.trouble == Some(Trouble::TooOld))
                && !of.contains(&computer)
            {
                of.push(computer);
            }
        }
        if of.is_empty() {
            return None;
        }
        let names: Vec<&str> = of
            .iter()
            .map(|computer| computer.unwrap_or("this computer"))
            .collect();
        Some(format!(
            "The daemon of {} is older than this window: it does not tell of the topics, of what \
             was committed nor of what a project is. \u{201c}gypaete daemon restart\u{201d} \
             replaces it, and the sessions keep running.",
            names.join(" and that of ")
        ))
    }

    // ------------------------------------------------------- What waits

    fn home_waits(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let (waits, more) = self.cards();
        if waits.is_empty() {
            return None;
        }
        let cards = waits
            .into_iter()
            .map(|waits| self.waiting_card(waits, look, cx));
        let cards: Vec<AnyElement> = cards.flatten().collect();
        let more = (more > 0).then(|| {
            let chosen = self.projects.home.chosen == Some(Target::More);
            self.gold_card("waits-more".into(), "waits:more".to_owned(), chosen, look)
                .flex_none()
                .items_center()
                .text_color(look.colors.gold_text)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.show_all_that_waits(cx)))
                .child(
                    div()
                        .ours()
                        .child(SharedString::from(format!("{more} more"))),
                )
        });
        Some(
            div()
                .named(&self.drawn, || "home-waits".to_owned())
                .relative()
                .pb(px(if look.compact { 12. } else { 28. }))
                .flex()
                .flex_wrap()
                .gap(px(12.))
                .children(cards)
                .children(more),
        )
    }

    fn gold_card(&self, id: ElementId, name: String, chosen: bool, look: Look) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id(id)
            .named(&self.drawn, || name)
            .relative()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(CARD)
            .min_w_0()
            .px(px(16.))
            .py(px(if look.compact { 7. } else { 13. }))
            .flex()
            .items_start()
            .gap(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if chosen { colors.lit } else { colors.wash_line })
            .bg(colors.wash)
            .cursor_pointer()
            .hover(move |style| style.border_color(colors.gold))
    }

    /// One thing that waits: in which project, and what it is.
    fn waiting_card(&self, waits: Waits, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = look.colors;
        // What the agent is about to do is said where it is answered.
        let (repository, words, aside) = match &waits {
            Waits::Agent(session) => {
                let tab = self.session(session)?;
                let label = status::label_without_sign(tab).to_owned();
                (tab.repository.clone(), label, "An agent cannot go on")
            }
            Waits::Question(id) => {
                let question = self.pending().find(|question| question.id == *id)?;
                let what = if question.document.is_empty() {
                    "A question"
                } else {
                    "A question, with a document"
                };
                (question.repository.clone(), question.title.clone(), what)
            }
            Waits::Ready(place) => {
                let title = self.title_of_place(place);
                (
                    place.repository.clone(),
                    format!("{title} is ready to merge"),
                    "Work that is done",
                )
            }
        };
        let project = match self.others.shown_as(&repository) {
            "" => Voices::ours(TERMINALS),
            project => Voices::theirs(bare(project)),
        };
        let project = match computer_of(&repository) {
            Some(computer) => project.and_ours(" on ").and_theirs(computer),
            None => project,
        };
        let chosen = self.projects.home.chosen == Some(Target::Waits(waits.clone()));
        let name = name_of_card(&waits);
        Some(
            self.gold_card(ElementId::Name(name.clone().into()), name, chosen, look)
                .tooltip(Tip::ours(aside.to_owned(), look))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.go_to_what_waits(&waits, window, cx);
                }))
                .child(div().flex_shrink_0().child(self.sized_mark(
                    px(20.),
                    Mark::Waiting,
                    colors.gold,
                    look,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(small_said(project).truncate().text_color(colors.gold_text))
                        .child(
                            div()
                                .overflow_hidden()
                                .text_ellipsis()
                                .line_clamp(3)
                                .child(SharedString::from(words)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// What a worktree is about: its topic when it is on one, or its name.
    fn title_of_place(&self, place: &Place) -> String {
        let told = self
            .projects
            .told
            .get(self.others.shown_as(&place.repository));
        told.and_then(|told| self.topic_of(told, place))
            .unwrap_or_else(|| name_of_line(place, self.worktree(place)))
    }

    // ----------------------------------------------------- One project

    fn home_line(
        &self,
        project: &str,
        first: bool,
        projects: usize,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let at_work = self.at_work(project);
        let told = self.projects.told.get(project);
        let chosen =
            matches!(&self.projects.home.chosen, Some(Target::Project(it)) if it == project);
        let is_missing = self.is_missing(&Place::new(project, ""));
        let closer = look.compact || projects > FEW;
        let to_open = Target::Project(project.to_owned());
        // The ground of what is under the pointer goes past the words.
        let line = div()
            .id(ElementId::Name(format!("home-line:{project}").into()))
            .named(&self.drawn, || format!("home-line:{project}"))
            .relative()
            .mx(px(-10.))
            .px(px(10.))
            .py(px(if closer { 11. } else { 18. }))
            .rounded(px(6.))
            .cursor_pointer()
            .map(|line| {
                if chosen {
                    line.bg(colors.chosen)
                } else {
                    line.hover(move |style| style.bg(colors.accent.opacity(0.06)))
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_target(&to_open, window, cx);
            }))
            .child(self.home_parts(
                self.home_name(project, told, !at_work.is_empty(), look),
                self.home_work(project, told, &at_work, is_missing, look, cx),
                self.home_topics(project, told, is_missing, look),
                self.home_activity(project, told, &at_work, look),
                look,
            ));
        div()
            .when(first, |line| line.border_t_1())
            .border_b_1()
            .border_color(colors.line)
            .py(px(2.))
            .child(line)
    }

    /// How wide what the page says is.
    fn home_room(&self, look: Look) -> Pixels {
        let around = if look.compact { px(14.) } else { AROUND };
        (self.beside.room - around * 2.).min(WIDE)
    }

    /// The parts of a line, side by side where there is room for them, two
    /// by two, or one under the other. Where there is nothing to say in one,
    /// it keeps its place only when others are beside it.
    fn home_parts(
        &self,
        name: Div,
        work: Div,
        topics: Option<Div>,
        activity: Option<Div>,
        look: Look,
    ) -> Div {
        let room = self.home_room(look);
        let share = |part: Div, grow: f32| {
            let part = div().min_w_0().flex_basis(px(0.)).child(part);
            part.flex_grow(grow).flex_shrink(1.)
        };
        if room >= FOUR {
            return div()
                .flex()
                .items_center()
                .gap(BETWEEN)
                .child(share(name, 3.))
                .child(share(work, 3.))
                .child(share(topics.unwrap_or_else(div), 2.4))
                .child(div().flex_shrink_0().w(ACTIVITY).children(activity));
        }
        let lines = div().flex().flex_col().gap(px(10.));
        if room < TWO {
            return lines
                .child(name)
                .child(work)
                .children(topics)
                .children(activity);
        }
        let two = |one: Div, other: Div| {
            let line = div().flex().items_center().gap(BETWEEN);
            line.child(share(one, 1.)).child(share(other, 1.))
        };
        let under = (topics.is_some() || activity.is_some())
            .then(|| two(topics.unwrap_or_else(div), activity.unwrap_or_else(div)));
        lines.child(two(name, work)).children(under)
    }

    /// Its name, where it is when it is not here, and what it is.
    fn home_name(&self, project: &str, told: Option<&Told>, active: bool, look: Look) -> Div {
        let colors = look.colors;
        let about = told.and_then(|told| told.about.clone());
        div()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(TITLE_FONT)
                            .text_size(NAME)
                            .line_height(px(34.))
                            .text_color(if active {
                                colors.lit
                            } else {
                                colors.dim_on_stone
                            })
                            .child(SharedString::from(bare(project).to_owned())),
                    )
                    .children(self.computer_label(project).map(|computer| {
                        let away = self.others.is_away(project);
                        let label = Voices::theirs(computer);
                        // What is known of it stays, as it was then.
                        let label = if away {
                            label.and_ours(" does not answer")
                        } else {
                            label
                        };
                        small_said(label)
                            .flex_shrink_0()
                            .text_color(colors.dim)
                            .when(away, |label| label.italic())
                    })),
            )
            .children(about.map(|about| {
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_color(colors.dim)
                    .child(SharedString::from(about))
            }))
    }

    /// The agents that work or wait there, and on what. Where there is none,
    /// for how long, and what can be begun.
    fn home_work(
        &self,
        project: &str,
        told: Option<&Told>,
        at_work: &[&SessionInfo],
        is_missing: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let part = div().flex().flex_col().gap(px(2.));
        if at_work.is_empty() {
            if is_missing {
                return part.child(
                    quiet("Its folder is not where it was", look).text_color(colors.failed),
                );
            }
            let next = told
                .and_then(|told| self.picture_of(project, told, self.room_of_topics()))
                .and_then(|picture| {
                    let topic = &picture.roadmap.topics[first_to_look_at(&picture)?];
                    let title = topic.topic.title();
                    let title = if title.is_empty() { &topic.name } else { title };
                    (topic.state == State::Ready).then(|| title.to_owned())
                });
            return part
                .child(quiet(idle_in_words(told), look))
                .children(next.map(|next| {
                    div()
                        .truncate()
                        .text_color(colors.dim)
                        .child(SharedString::from(format!("Next: {next}")))
                }));
        }
        let waiting = at_work
            .iter()
            .filter(|tab| self.mark_of_tab(tab) == Mark::Waiting)
            .count();
        let working = at_work.len() - waiting;
        let head = |words: String, color: Hsla| {
            small(words)
                .ours()
                .font_weight(FontWeight::BOLD)
                .text_color(color)
        };
        let heads = div()
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .children((working > 0).then(|| {
                let words = things(working, "agent at work", "agents at work");
                head(words, colors.working)
            }))
            .children((waiting > 0).then(|| {
                let words = things(waiting, "agent waits for you", "agents wait for you");
                head(words, colors.gold_text)
            }));
        let lines = at_work.iter().take(AGENTS);
        let lines: Vec<AnyElement> = lines
            .map(|tab| self.home_agent(told, tab, look, cx))
            .collect();
        let more = at_work.len().saturating_sub(AGENTS);
        part.child(heads)
            .children(lines)
            .children((more > 0).then(|| quiet(format!("and {more} more"), look)))
    }

    /// An agent, by what it is on. A click goes to its terminal.
    fn home_agent(
        &self,
        told: Option<&Told>,
        tab: &SessionInfo,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = tab.id.clone();
        let topic = told.and_then(|told| self.topic_of(told, &Place::of(tab)));
        let title = topic.unwrap_or_else(|| status::label_without_sign(tab).to_owned());
        let mark = self.mark_of_line(MARK, Some(self.mark_of_tab(tab)), false, colors.dim, look);
        div()
            .id(ElementId::Name(format!("home-agent:{id}").into()))
            .named(&self.drawn, || format!("home-agent:{id}"))
            .relative()
            .mx(px(-6.))
            .px(px(6.))
            .py(px(1.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(5.))
            .hover(move |style| style.bg(colors.accent.opacity(0.1)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                // The line it is in opens the page of the project.
                cx.stop_propagation();
                this.select(id.clone(), window, cx);
            }))
            .child(mark)
            .child(div().min_w_0().truncate().child(SharedString::from(title)))
            .into_any_element()
    }

    /// A square for each topic, and what they come to. What is not known
    /// yet, or cannot be, is said there.
    fn home_topics(
        &self,
        project: &str,
        told: Option<&Told>,
        is_missing: bool,
        look: Look,
    ) -> Option<Div> {
        let colors = look.colors;
        let part = div().flex().flex_col().gap(px(5.));
        if is_missing {
            return None;
        }
        let overview = told.and_then(|told| told.overview.as_ref());
        let trouble = told.and_then(|told| told.trouble.as_ref());
        let not_known = match (trouble, overview) {
            (_, None) if !self.answers(project) => {
                Some(quiet("Its computer does not answer", look))
            }
            (Some(Trouble::Failed(why)), _) => Some(
                small(format!("What git knows of it cannot be read: {why}"))
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(3)
                    .text_color(colors.failed),
            ),
            // Said once at the top of the page, for all of its projects.
            (Some(Trouble::TooOld), None) => Some(quiet("Not told by its daemon", look)),
            (None, None) => Some(quiet("Reading…", look)),
            (_, Some(_)) => None,
        };
        if not_known.is_some() {
            return Some(part.children(not_known));
        }
        let picture = told.and_then(|told| self.picture_of(project, told, self.room_of_topics()));
        let Some(picture) = picture else {
            let none = told.is_some_and(|told| told.topics.are_none());
            return Some(part.children(none.then(|| quiet("No topics", look))));
        };
        let topics = in_squares(&picture.roadmap);
        let left_out = topics.len().saturating_sub(SQUARES);
        // What works does not turn in there: it does beside its name.
        let still = Look {
            moves: false,
            turn: 0.,
            ..look
        };
        let squares = topics.iter().skip(left_out).enumerate().map(|(at, topic)| {
            let (ground, ink) = square_colors(topic.state, &colors);
            let title = match topic.topic.title() {
                "" => topic.name.as_str(),
                title => title,
            };
            let tip = Voices::theirs(title).then_theirs(state_in_words(topic, None));
            div()
                .id(("home-topic", at))
                .size(SQUARE)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(2.))
                .bg(ground)
                .tooltip(Tip::of(tip.to_string(), look))
                .child(self.sign_of_topic(topic.state, SIGN, ink, still))
        });
        Some(
            part.child(
                div()
                    .id(ElementId::Name(format!("home-topics:{project}").into()))
                    .named(&self.drawn, || format!("home-topics:{project}"))
                    .relative()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(3.))
                    .children((left_out > 0).then(|| {
                        small(format!("+{left_out}"))
                            .pr(px(3.))
                            .text_color(colors.dim)
                    }))
                    .children(squares),
            )
            .child(small(topics_in_words(&picture.roadmap)).text_color(colors.dim)),
        )
    }

    /// How much was committed each of the last days, and when it was worked
    /// on last.
    fn home_activity(
        &self,
        project: &str,
        told: Option<&Told>,
        at_work: &[&SessionInfo],
        look: Look,
    ) -> Option<Div> {
        let colors = look.colors;
        let overview = told.and_then(|told| told.overview.as_ref())?;
        let works = at_work
            .iter()
            .any(|tab| self.mark_of_tab(tab) == Mark::Working);
        let days = last_days(overview);
        let every = self.projects.told.values();
        let every = every.filter_map(|told| told.overview.as_ref());
        let most = every.flat_map(last_days).copied().max().unwrap_or(0);
        let bars = days.iter().enumerate().map(|(at, count)| {
            let before = days.len() - 1 - at;
            let when = match before {
                0 => "today".to_owned(),
                1 => "yesterday".to_owned(),
                before => format!("{before} days ago"),
            };
            let color = match (before, count) {
                (0, _) if works => colors.working,
                (_, 0) => colors.line,
                _ => colors.link,
            };
            // The pointer finds it over its whole height.
            div()
                .id(("home-day", at))
                .w(px(DAY))
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .tooltip(Tip::ours(
                    format!("{} {when}", commits_in_words((*count).into())),
                    look,
                ))
                .child(div().w_full().h(px(bar_height(*count, most))).bg(color))
        });
        let last = overview.branches.first().map(|branch| branch.committed_at);
        let when = match last.and_then(day_of).zip(day_of(now())) {
            _ if works => "Now".to_owned(),
            Some((then, today)) => day_in_words(then, today),
            None => "Nothing is committed yet".to_owned(),
        };
        // Beside its days where nothing else is: the lines are high enough.
        let alone = self.home_room(look) < TWO;
        let bars = (!days.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .h(px(DAYS_HEIGHT))
                .flex()
                .items_end()
                .gap(px(BETWEEN_DAYS))
                .children(bars)
        });
        Some(
            div()
                .named(&self.drawn, || format!("home-activity:{project}"))
                .relative()
                .flex()
                .map(|part| {
                    if alone {
                        part.items_end().gap(px(12.))
                    } else {
                        part.flex_col().gap(px(5.))
                    }
                })
                .children(bars)
                .child(small(when).text_color(colors.dim)),
        )
    }

    /// What adds a project, and what there is to say where there is none.
    fn home_add(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let is_empty = self.home_projects().is_empty();
        let chosen = self.projects.home.chosen == Some(Target::Add);
        div()
            .pt(px(16.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.))
            .children(is_empty.then(|| {
                div().text_color(colors.dim).child(
                    "No project yet. A project is a git repository whose worktrees your agents \
                     work in.",
                )
            }))
            .child(
                button("home-add", "Add a project", false, look)
                    .named(&self.drawn, || "home-add".to_owned())
                    .relative()
                    .text_size(TITLE_SIZE.min(SMALL_TEXT_SIZE + px(2.)))
                    .when(chosen, |button| {
                        button.border_color(colors.lit).bg(colors.chosen)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.ask_for_repository(window, cx);
                    })),
            )
    }
}

/// What is said of a project where no agent works nor waits. That it sleeps
/// is told by what was committed last: not known, it is not said.
fn idle_in_words(told: Option<&Told>) -> String {
    let last = told
        .and_then(|told| told.overview.as_ref())
        .and_then(|overview| overview.branches.first())
        .and_then(|branch| day_of(branch.committed_at));
    let days = last
        .zip(day_of(now()))
        .map_or(0, |(then, today)| days_between(then, today));
    // As long as nothing is on the days that are drawn.
    if days >= DAYS as i32 {
        format!("Asleep for {days} days")
    } else {
        "Nothing under way".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gypaete_topics::Topic;
    use gypaete_topics::roadmap::{Known, Live};
    use jiff::civil::date;
    use std::collections::HashMap;

    #[test]
    fn a_day_is_said_as_one_would() {
        let today = date(2026, 12, 31);
        let says = |then| day_in_words(then, today);
        assert_eq!(says(today), "Today");
        assert_eq!(says(date(2026, 12, 30)), "Yesterday");
        assert_eq!(says(date(2026, 12, 6)), "6 December");
        assert_eq!(says(date(2025, 12, 31)), "31 December 2025");
        // The clock of another computer can be ahead.
        assert_eq!(says(date(2027, 1, 1)), "Today");
        assert_eq!(days_between(date(2026, 9, 11), today), 111);
    }

    #[test]
    fn one_sentence_says_how_it_goes() {
        assert_eq!(
            summary(4, 2, 0, 3),
            "4 agents work on 2 projects. 3 things wait for you."
        );
        assert_eq!(
            summary(1, 1, 0, 1),
            "1 agent works on 1 project. 1 thing waits for you."
        );
        assert_eq!(
            summary(0, 0, 0, 0),
            "No agent is at work. Nothing waits for you."
        );
        assert_eq!(
            summary(2, 1, 1, 0),
            "2 agents work on 1 project, and 1 outside of any. Nothing waits for you."
        );
        assert_eq!(
            summary(0, 0, 1, 0),
            "1 agent works outside of any project. Nothing waits for you."
        );
    }

    fn roadmap(topics: &[(&str, &str)], live: &[(&str, Live)]) -> Roadmap {
        let known: Vec<Known> = (topics.iter())
            .map(|(name, stage)| {
                let text = format!("# {name}\n\n- Stage: {stage}\n");
                Known::in_main(*name, Topic::read(text))
            })
            .collect();
        let live = live.iter().map(|(name, live)| ((*name).to_owned(), *live));
        Roadmap::new(&known, &live.collect::<HashMap<_, _>>())
    }

    #[test]
    fn topics_are_in_the_order_of_how_far_they_are() {
        let stages = [
            ("a", "idea"),
            ("b", "dropped"),
            ("c", "development"),
            ("d", "trial"),
            ("e", "idea\n- Needs: a"),
            ("f", "shipped"),
            ("g", "development"),
        ];
        let roadmap = roadmap(&stages, &[("c", Live::Waiting), ("g", Live::Working)]);
        let names: Vec<&str> = in_squares(&roadmap)
            .iter()
            .map(|topic| topic.name.as_str())
            .collect();
        assert_eq!(names, ["f", "d", "g", "c", "a", "e"]);
        assert_eq!(
            topics_in_words(&roadmap).replace('\u{a0}', " "),
            "1 waits for you, 1 can start, 1 blocked"
        );
    }

    #[test]
    fn where_nothing_can_be_done_what_there_is_is_said() {
        let over = roadmap(&[("a", "shipped"), ("b", "trial"), ("c", "shipped")], &[]);
        let over = topics_in_words(&over).replace('\u{a0}', " ");
        assert_eq!(over, "1 being tried, 2 shipped");
        let begun = roadmap(&[("a", "development")], &[]);
        assert_eq!(topics_in_words(&begun), "1\u{a0}can\u{a0}go\u{a0}on");
    }

    #[test]
    fn a_day_with_little_is_told_from_one_with_nothing() {
        assert_eq!(bar_height(0, 0), 2.);
        assert_eq!(bar_height(100, 100), DAYS_HEIGHT);
        assert_eq!(bar_height(1, 1000), 4.);
        assert!(bar_height(1, 100) < bar_height(3, 100));
    }
}
