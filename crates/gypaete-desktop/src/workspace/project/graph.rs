//! How the topics of a project are drawn (ADR 0066): the graph, a lane for
//! each theme with the links between the topics; the board, a column for each
//! stage; and under both, the topic that is looked at beside the agents that
//! are at work.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, ElementId, Hsla, PathBuilder, Pixels,
    SharedString, Stateful, Window, canvas, div, point, prelude::*, relative,
};
use gypaete_client::SessionInfo;
use gypaete_topics::layout::{CARD, LANE_HEAD, Stroke};
use gypaete_topics::roadmap::{Standing, State};

use super::Told;
use super::home::Group;
use super::home::waits_in_words;
use super::light::light;
use super::topics::{
    Picture, agent_in_words, board_columns, facts_in_words, folded_in_words, goal_of,
    head_in_words, stage_in_words, state_in_words, summary_in_words, text_of, to_decide_in_words,
};
use super::tries::card_in_words;
use crate::computers::computer_of;
use crate::drawn::Named as _;
use crate::marks::{self, MARK, Sign};
use crate::places::Place;
use crate::prose;
use crate::status::{self, Mark};
use crate::theme::{Colors, TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::workspace::Workspace;
use crate::workspace::list::name_of_line;
use crate::workspace::look::{
    HEADING_SIZE, Look, SECTION_TITLE_SIZE, SMALL_TEXT_SIZE, TITLE_SIZE, button, small, small_said,
};
use crate::workspace::usage::{now, span};
use crate::zoom::{self, Px, px};

/// How wide a column of the board is at least.
const BOARD_COLUMN: Px = Px(190.);

/// How round the corners of a card are, and how wide its border is: this one
/// stays as thin whatever the zoom.
const ROUND: Px = Px(7.);
const BORDER: Pixels = gpui::px(2.);

/// The colors of a card: of its few words, of its border and under it.
struct Tone {
    ink: Hsla,
    border: Hsla,
    ground: Hsla,
}

/// What is said on the cards besides where each topic stands, by its name.
struct Notes {
    /// What its agent does.
    doing: HashMap<String, String>,
    /// What the user has to decide on it: it is said rather than anything
    /// else, in gold.
    to_decide: HashMap<String, String>,
    /// How many things there are to try, and how many of them were.
    tried: HashMap<String, (usize, usize)>,
}

impl Notes {
    /// How a topic stands on its card, and in which words.
    fn of(&self, topic: &Standing) -> (State, String) {
        match self.to_decide.get(&topic.name) {
            Some(decision) => (State::Waiting, to_decide_in_words(decision)),
            None if topic.state == State::Trial && self.tried.contains_key(&topic.name) => {
                let (all, tried) = self.tried[&topic.name];
                (State::Trial, card_in_words(all, tried))
            }
            None => {
                let doing = self.doing.get(&topic.name).map(String::as_str);
                (topic.state, state_in_words(topic, doing))
            }
        }
    }
}

fn tone(state: State, chosen: bool, lit: bool, moves: bool, colors: &Colors) -> Tone {
    let (ink, border) = match state {
        // Without the light that goes round it, all of its border is lit.
        State::Working if !moves => (colors.working, colors.working),
        // Faint, for the light to be seen on it.
        State::Working => (colors.working, colors.working_line.opacity(0.5)),
        State::Waiting => (colors.gold_text, colors.gold),
        State::Ready => (colors.text, colors.link),
        State::Trial | State::Shipped => (colors.done, colors.quiet_line),
        State::Missing(_) | State::Paused | State::Dropped => (colors.dim, colors.quiet_line),
    };
    let ground = match state {
        _ if chosen => colors.chosen,
        State::Waiting => colors.wash,
        State::Missing(_) | State::Paused | State::Dropped => colors.background,
        _ => colors.raised,
    };
    Tone {
        ink,
        border: if chosen || lit { colors.lit } else { border },
        ground,
    }
}

/// How a link is drawn: solid once what it comes from is there, dotted while
/// it is missing.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Line {
    is_met: bool,
    kind: LineKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum LineKind {
    Quiet,
    /// Into a topic an agent is on.
    Working,
    /// On the way to the topic that is looked at.
    Lit,
}

impl Line {
    /// In the order they are drawn: the last ones are over the others.
    const ALL: [Self; 6] = {
        const fn line(is_met: bool, kind: LineKind) -> Line {
            Line { is_met, kind }
        }
        [
            line(false, LineKind::Quiet),
            line(true, LineKind::Quiet),
            line(false, LineKind::Working),
            line(true, LineKind::Working),
            line(false, LineKind::Lit),
            line(true, LineKind::Lit),
        ]
    };

    fn color(self, colors: &Colors) -> Hsla {
        match self.kind {
            LineKind::Quiet if self.is_met => colors.link,
            LineKind::Quiet => colors.open_link,
            LineKind::Working => colors.working,
            LineKind::Lit => colors.lit,
        }
    }

    fn path(self) -> PathBuilder {
        if self.is_met {
            PathBuilder::stroke(px(4.))
        } else {
            let width = if self.kind == LineKind::Quiet { 2. } else { 3. };
            PathBuilder::stroke(px(width)).dash_array(&[px(4.), px(5.)])
        }
    }
}

/// The links of the graph, under its cards.
fn draw_links(picture: Rc<Picture>, lit: Rc<HashSet<usize>>, colors: Colors) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let topics = &picture.roadmap.topics;
            for line in Line::ALL {
                let links = picture.layout.links.iter().filter(|link| {
                    let kind = if lit.contains(&link.to) && lit.contains(&link.from) {
                        LineKind::Lit
                    } else if topics[link.to].state == State::Working {
                        LineKind::Working
                    } else {
                        LineKind::Quiet
                    };
                    let is_met = topics[link.from].is_met;
                    line == Line { is_met, kind }
                });
                let mut links = links.peekable();
                if links.peek().is_none() {
                    continue;
                }
                let at =
                    |(x, y): (f32, f32)| bounds.origin + point(zoom::exactly(x), zoom::exactly(y));
                let mut path = line.path();
                for link in links {
                    let mut from = link.start;
                    path.move_to(at(from));
                    for stroke in &link.strokes {
                        match stroke {
                            Stroke::Line(end) => path.line_to(at(*end)),
                            Stroke::Bend(end) => {
                                let (first, second) = stroke.pulls(from);
                                path.cubic_bezier_to(at(*end), at(first), at(second));
                            }
                        }
                        from = stroke.end();
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, line.color(&colors));
                }
            }
        },
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// One of the things the page can show, side by side. `ends` says whether it
/// is the first one and the last one.
pub(super) fn half(
    id: &'static str,
    words: &'static str,
    shown: bool,
    ends: (bool, bool),
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    let half = div()
        .id(id)
        .relative()
        // What a box holds is not cut at its round corners.
        .when(ends.0, |half| half.rounded_l(px(5.)))
        .when(ends.1, |half| half.rounded_r(px(5.)))
        .px(px(16.))
        .py(px(6.))
        .cursor_pointer()
        .ours()
        .child(words);
    if shown {
        half.bg(colors.accent).text_color(colors.on_accent)
    } else {
        half.hover(move |style| style.bg(colors.accent.opacity(0.1)))
    }
}

/// How many steps are done. The nought of the titles looks like a letter.
fn steps_in_words(done: usize, all: usize) -> String {
    let steps = if all == 1 { "step" } else { "steps" };
    match done {
        0 => format!("No step done of {all}"),
        done if done == all => format!("{all} {steps}, all done"),
        done => format!("{done} {steps} of {all}"),
    }
}

/// A box under the graph.
fn panel(look: Look) -> Div {
    let colors = look.colors;
    div()
        .relative()
        .min_w_0()
        .px(px(18.))
        .py(px(14.))
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(colors.line)
        .bg(colors.raised)
}

impl Workspace {
    /// How the work on the project stands, in a sentence, from its topics and
    /// its agents.
    pub(super) fn topics_summary(&self, project: &str, picture: &Picture) -> String {
        let at_work = self
            .agents_of_project(project)
            .filter(|tab| status::mark(tab) == Mark::Working)
            .count();
        let count = |group: Group| {
            let waits = self.what_waits(Some(project)).into_iter();
            waits.filter(|waits| waits.group() == group).count()
        };
        let waits = waits_in_words(
            count(Group::ToDecide),
            count(Group::ToMerge),
            count(Group::Stopped),
        );
        summary_in_words(at_work, &waits, &picture.roadmap)
    }

    /// The graph or the board, and what of the topics is not on it.
    pub(super) fn project_topics(
        &self,
        project: &str,
        told: &Told,
        picture: &Rc<Picture>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let notes = Notes {
            doing: self.doing_on_topics(project, told),
            to_decide: self.to_decide_on_topics(project),
            tried: self.tried_on_topics(project, &picture.roadmap.topics),
        };
        let chosen = Self::chosen_topic(told, picture);
        let columns = board_columns(picture, told.topics.unfolded);
        let on_board: Vec<usize>;
        let (drawn, shown) = if self.projects.board {
            on_board = columns
                .iter()
                .flat_map(|(_, there)| there)
                .copied()
                .collect();
            let board = self.draw_board(&columns, picture, chosen, &notes, told, look, cx);
            (board, &on_board)
        } else {
            let graph = self.draw_graph(picture, chosen, &notes, told, look, cx);
            (graph, &picture.shown)
        };
        let unfolded = told.topics.unfolded;
        let folded = if unfolded {
            Some("Fold what is finished or put aside".to_owned())
        } else {
            folded_in_words(picture, shown).map(|words| format!("Show also {words}"))
        };
        let folded = folded.map(|words| {
            div().flex().child(
                div()
                    .id("topics-folded")
                    .named(&self.drawn, || "topics-folded".to_owned())
                    .relative()
                    .cursor_pointer()
                    .text_size(SMALL_TEXT_SIZE)
                    .text_color(colors.dim)
                    .hover(move |style| style.text_color(colors.text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.unfold_topics(!unfolded, cx);
                    }))
                    .ours()
                    .child(words),
            )
        });
        let left_out = (told.topics.left_out > 0).then(|| {
            let words = match told.topics.left_out {
                1 => "One file of a topic is not shown".to_owned(),
                count => format!("{count} files of topics are not shown"),
            };
            let words = format!(
                "{words}: there is too much of them, or \u{201c}gypaete topic check\u{201d} says \
                 what is wrong"
            );
            small(words).text_color(colors.dim)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(drawn)
            .children(folded)
            .children(left_out)
    }

    fn draw_graph(
        &self,
        picture: &Rc<Picture>,
        chosen: Option<usize>,
        notes: &Notes,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let topics = &picture.roadmap.topics;
        let mut lit = HashSet::new();
        if let Some(chosen) = chosen {
            lit.extend(topics[chosen].missing.iter().copied());
            lit.insert(chosen);
        }
        let lit = Rc::new(lit);
        let layout = &picture.layout;
        let lanes = layout.lanes.iter().map(|lane| {
            let name = match &lane.theme {
                Some(theme) => theme.clone(),
                None => "Without a theme".to_owned(),
            };
            // Without a theme anywhere, there is nothing to name.
            let is_named = layout.lanes.len() > 1 || lane.theme.is_some();
            div()
                .absolute()
                .left_0()
                .top(px(lane.top))
                .w_full()
                .h(px(lane.height))
                .when(is_named, |lane| lane.border_t_1().border_color(colors.line))
                .children(is_named.then(|| {
                    div()
                        .h(px(LANE_HEAD))
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .font_family(TITLE_FONT)
                        .text_size(HEADING_SIZE)
                        .text_color(colors.title_on_stone)
                        .child(SharedString::from(name))
                }))
        });
        let cards = layout.cards.iter().map(|card| {
            let topic = &topics[card.topic];
            let is_lit = lit.contains(&card.topic);
            self.graph_card(topic, chosen == Some(card.topic), is_lit, notes, look, cx)
                .absolute()
                .left(px(card.left))
                .top(px(card.top))
        });
        div()
            .id("topics-across")
            .w_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&told.topics.across)
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(layout.width))
                    .min_w_full()
                    .h(px(layout.height))
                    .children(lanes)
                    .child(draw_links(Rc::clone(picture), Rc::clone(&lit), colors))
                    .children(cards),
            )
            .into_any_element()
    }

    /// The sign of where a topic stands. That of one an agent is on is the eye
    /// of the list.
    pub(super) fn sign_of_topic(
        &self,
        state: State,
        side: impl Into<Pixels>,
        ink: Hsla,
        look: Look,
    ) -> AnyElement {
        let side = side.into();
        let sign = match state {
            State::Working => {
                return self
                    .sized_mark(side, Mark::Working, ink, look)
                    .into_any_element();
            }
            State::Waiting => {
                let gold = look.colors.gold;
                return self
                    .sized_mark(side, Mark::Waiting, gold, look)
                    .into_any_element();
            }
            State::Shipped => {
                return self
                    .sized_mark(side, Mark::Done, ink, look)
                    .into_any_element();
            }
            State::Ready => Sign::Start,
            State::Missing(_) => Sign::Locked,
            State::Trial => Sign::Tried,
            State::Paused => Sign::Aside,
            State::Dropped => Sign::Dropped,
        };
        marks::topic_sign(side, sign, ink).into_any_element()
    }

    /// What both cards have: a click looks at the topic.
    fn card(
        &self,
        topic: &Standing,
        tone: &Tone,
        dashed: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (name, lit) = (topic.name.clone(), look.colors.lit);
        div()
            .id(ElementId::Name(format!("topic:{name}").into()))
            .named(&self.drawn, || format!("topic:{name}"))
            .rounded(ROUND)
            .border(BORDER)
            .when(dashed, gpui::Styled::border_dashed)
            .border_color(tone.border)
            .bg(tone.ground)
            .cursor_pointer()
            .hover(move |style| style.border_color(lit))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.choose_topic(&name, cx);
            }))
    }

    /// A card, and over it the light that goes round it while an agent is at
    /// work on its topic. It is not in the card, which cuts what is on its
    /// border.
    fn with_its_light(
        &self,
        topic: &Standing,
        state: State,
        card: Stateful<Div>,
        look: Look,
    ) -> Div {
        let light = (state == State::Working && look.moves).then(|| {
            self.turns.set(true);
            div()
                .absolute()
                .inset_0()
                .named(&self.drawn, || format!("light:{}", topic.name))
                .child(light(look.colors.working, BORDER, ROUND.into(), look.round))
        });
        div().relative().child(card).children(light)
    }

    fn graph_card(
        &self,
        topic: &Standing,
        chosen: bool,
        lit: bool,
        notes: &Notes,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let (state, says) = notes.of(topic);
        let tone = tone(state, chosen, lit, look.moves, &colors);
        let (done, steps) = (topic.topic.done(), topic.topic.steps().len());
        let dashed = matches!(state, State::Missing(_)) && !lit;
        // How many of its steps are done, for one that has some.
        let bar = (steps > 0).then(|| {
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .w_full()
                .h(px(4.))
                .rounded_b(px(5.))
                .bg(colors.line)
                .child(
                    div()
                        .h_full()
                        .rounded_bl(px(5.))
                        .when(done == steps, |bar| bar.rounded_br(px(5.)))
                        .w(relative(done as f32 / steps as f32))
                        .bg(tone.ink),
                )
        });
        let card = self
            .card(topic, &tone, dashed, look, cx)
            .w(px(CARD.0))
            .h(px(CARD.1))
            .overflow_hidden()
            .px(px(9.))
            .pt(px(7.))
            .pb(px(9.))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .pt(px(1.))
                            .child(self.sign_of_topic(state, MARK, tone.ink, look)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(px(14.5))
                            .line_height(relative(1.15))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(SharedString::from(topic.title().to_owned())),
                    ),
            )
            .child(small(says).truncate().text_color(tone.ink))
            .children(bar);
        self.with_its_light(topic, state, card, look)
    }

    #[expect(clippy::too_many_arguments, reason = "all that a board is made of")]
    fn draw_board(
        &self,
        columns: &[(gypaete_topics::Stage, Vec<usize>)],
        picture: &Picture,
        chosen: Option<usize>,
        notes: &Notes,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let topics = &picture.roadmap.topics;
        let mut drawn = Vec::new();
        for (stage, there) in columns {
            let cards: Vec<AnyElement> = there
                .iter()
                .map(|at| {
                    let topic = &topics[*at];
                    self.board_card(topic, chosen == Some(*at), notes, look, cx)
                        .into_any_element()
                })
                .collect();
            let head = div()
                .flex()
                .justify_between()
                .pt(px(8.))
                .px(px(4.))
                .border_t(px(4.))
                .border_color(colors.link)
                .font_family(TITLE_FONT)
                .text_size(SECTION_TITLE_SIZE)
                .child(stage_in_words(*stage))
                // The nought of the titles looks like a letter.
                .children((!there.is_empty()).then(|| {
                    let count = there.len().to_string();
                    div()
                        .text_color(colors.dim)
                        .child(SharedString::from(count))
                }));
            drawn.push(
                div()
                    .flex_1()
                    .min_w(BOARD_COLUMN)
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .child(head)
                    .children(cards),
            );
        }
        div()
            .id("topics-across")
            .w_full()
            .flex()
            .items_start()
            .gap(px(14.))
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&told.topics.across)
            .children(drawn)
            .into_any_element()
    }

    fn board_card(
        &self,
        topic: &Standing,
        chosen: bool,
        notes: &Notes,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let (state, says) = notes.of(topic);
        let tone = tone(state, chosen, false, look.moves, &colors);
        let dashed = matches!(state, State::Missing(_)) && !chosen;
        let card = self
            .card(topic, &tone, dashed, look, cx)
            .relative()
            .w_full()
            .px(px(11.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .children(topic.topic.theme().map(|theme| {
                small(theme.to_owned())
                    .truncate()
                    .text_color(colors.title_on_stone)
            }))
            .child(
                div()
                    .line_height(relative(1.2))
                    .child(SharedString::from(topic.title().to_owned())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.sign_of_topic(state, px(14.), tone.ink, look))
                    .child(
                        small(says)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(tone.ink),
                    ),
            );
        self.with_its_light(topic, state, card, look)
    }

    // --------------------------------------------------- What is looked at

    /// The topic that is looked at, and beside it the agents at work.
    pub(super) fn project_topic(
        &self,
        project: &str,
        told: &Told,
        picture: &Picture,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let topic = Self::chosen_topic(told, picture)
            .map(|at| self.topic_panel(project, told, picture, at, look, window, cx));
        // Beside each other where there is room for both.
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(16.))
            .children(topic.map(|topic| topic.flex_grow(3.).flex_basis(px(400.))))
            .child(
                self.at_work_panel(project, look, cx)
                    .flex_grow(2.)
                    .flex_basis(px(280.)),
            )
    }

    #[expect(clippy::too_many_arguments, reason = "all that a topic is drawn with")]
    fn topic_panel(
        &self,
        project: &str,
        told: &Told,
        picture: &Picture,
        at: usize,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let topics = &picture.roadmap.topics;
        let topic = &topics[at];
        let to_decide = self.to_decide_on_topics(project).remove(&topic.name);
        let state = to_decide.as_ref().map_or(topic.state, |_| State::Waiting);
        let ink = tone(state, false, false, look.moves, &colors).ink;
        let has_agent = self.agent_on_topic(project, told, &topic.name).is_some();
        let head = to_decide.map_or_else(
            || {
                let tries = self.head_of_tries(project, topic);
                let tries = tries.filter(|_| topic.state == State::Trial);
                tries.unwrap_or_else(|| head_in_words(topic, has_agent))
            },
            |decision| to_decide_in_words(&decision),
        );
        let dim = |words: String| small(words).text_color(colors.dim);
        let titles = |of: &[usize]| -> String {
            let titles: Vec<&str> = of.iter().map(|at| topics[*at].title()).collect();
            titles.join(", ")
        };
        let missing: Vec<AnyElement> = topic
            .missing
            .iter()
            .map(|at| self.missing_chip(&topics[*at], look, cx).into_any_element())
            .collect();
        let without: Option<Div> = (!topic.without_a_file.is_empty()).then(|| {
            let names = topic.without_a_file.join(", ");
            dim(format!(
                "Needs also what is without a file, and is taken as done: {names}"
            ))
        });
        let opens = dim(match topic.opens.as_slice() {
            [] => "Nothing waits for it.".to_owned(),
            opens => format!("Opens the way to: {}.", titles(opens)),
        });
        let more = Self::shows_more_of(told, topic);
        let steps = if more { topic.topic.steps() } else { &[] };
        let count = (!steps.is_empty()).then(|| {
            let words = steps_in_words(topic.topic.done(), steps.len());
            div()
                .pt(px(4.))
                .font_family(TITLE_FONT)
                .text_size(HEADING_SIZE)
                .child(words)
        });
        let steps = steps.iter().map(|step| {
            let mark = if step.done {
                marks::mark(px(12.), Mark::Done, colors.done, colors.done, 0.).into_any_element()
            } else {
                marks::topic_sign(px(12.), Sign::ToDo, colors.dim).into_any_element()
            };
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().flex_shrink_0().pt(px(3.)).child(mark))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(step.done, |step| step.text_color(colors.dim))
                        .child(SharedString::from(step.text.clone())),
                )
        });
        // The blocks of the README have the numbers from 0.
        let goal = goal_of(topic);
        let goal = goal.iter().enumerate();
        let goal =
            goal.map(|(index, block)| prose::block(9_000 + index, block, self.prose_inks(look)));
        let text = if more { text_of(topic) } else { Vec::new() };
        let text = text.iter().enumerate();
        let text =
            text.map(|(index, block)| prose::block(10_000 + index, block, self.prose_inks(look)));
        panel(look)
            .named(&self.drawn, || "topic-shown".to_owned())
            .gap(px(9.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(
                                div()
                                    .font_family(TITLE_FONT)
                                    .text_size(TITLE_SIZE)
                                    .line_height(relative(1.2))
                                    .child(SharedString::from(topic.title().to_owned())),
                            )
                            .child(div().text_color(ink).child(head)),
                    )
                    .children(self.topic_button(project, told, topic, look, cx)),
            )
            .children(
                (!missing.is_empty())
                    .then(|| div().flex().flex_wrap().gap(px(8.)).children(missing)),
            )
            .children(without)
            .child(opens)
            .children(goal)
            .children(self.tries_of(project, topic, look, window, cx))
            .children(self.fold_of_topic(told, topic, look, cx))
            .children(count)
            .children(steps)
            .children(text)
            .child(dim(facts_in_words(topic)).pt(px(4.)))
    }

    /// Something to do for the topic that is looked at: nothing where nothing
    /// can be done.
    fn topic_button(
        &self,
        project: &str,
        told: &Told,
        topic: &Standing,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if let Some(agent) = self.agent_on_topic(project, told, &topic.name) {
            let id = agent.id.clone();
            let button = button("topic-agent", "Go to its agent", true, look)
                .named(&self.drawn, || "topic-agent".to_owned())
                .relative()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(id.clone(), window, cx);
                }));
            return Some(button);
        }
        if topic.state != State::Ready || self.agent_to_start(project).is_none() {
            return None;
        }
        let name = topic.name.clone();
        let button = button("topic-start", "Start an agent", true, look)
            .named(&self.drawn, || "topic-start".to_owned())
            .relative()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.ask_to_start(&name, window, cx);
            }));
        Some(button)
    }

    /// Something to finish first. A click looks at it.
    fn missing_chip(&self, topic: &Standing, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = look.colors;
        let ink = tone(topic.state, false, false, look.moves, &colors).ink;
        let name = topic.name.clone();
        div()
            .id(ElementId::Name(format!("missing:{name}").into()))
            .named(&self.drawn, || format!("missing:{name}"))
            .relative()
            .max_w_full()
            .px(px(10.))
            .py(px(5.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(ink)
            .bg(colors.background)
            .cursor_pointer()
            .hover(move |style| style.border_color(colors.lit))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.choose_topic(&name, cx);
            }))
            .child(self.sign_of_topic(topic.state, px(14.), ink, look))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(topic.title().to_owned())),
            )
    }

    /// The agents that work or wait for the user, whatever they are on.
    fn at_work_panel(&self, project: &str, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let now = now();
        let tabs = self.at_work(project);
        let quiet = tabs.is_empty().then(|| {
            small_said(Voices::ours("No agent is at work"))
                .pt(px(4.))
                .text_color(colors.dim)
        });
        let lines: Vec<AnyElement> = tabs
            .into_iter()
            .map(|tab| self.at_work_line(tab, now, look, cx))
            .collect();
        panel(look)
            .named(&self.drawn, || "at-work".to_owned())
            .child(
                div()
                    .pb(px(6.))
                    .font_family(TITLE_FONT)
                    .text_size(SECTION_TITLE_SIZE)
                    .child("At work now"),
            )
            .children(quiet)
            .children(lines)
    }

    fn at_work_line(
        &self,
        tab: &SessionInfo,
        now: i64,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let place = Place::of(tab);
        let mark = self.mark_of_tab(tab);
        let ink = if mark == Mark::Waiting {
            colors.gold_text
        } else {
            colors.working
        };
        let says = agent_in_words(mark, self.doing(tab)).to_owned();
        let since = i64::try_from(tab.status_unix_ms / 1000).unwrap_or(now);
        let name = name_of_line(&place, self.worktree(&place));
        let on = computer_of(&place.repository)
            .map(|on| small(format!("on {on}")).text_color(colors.dim));
        let id = tab.id.clone();
        div()
            .id(ElementId::Name(format!("at-work:{id}").into()))
            .named(&self.drawn, || format!("at-work:{id}"))
            .relative()
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_t_1()
            .border_color(colors.line)
            .cursor_pointer()
            .hover(move |style| style.bg(colors.accent.opacity(0.06)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select(id.clone(), window, cx);
            }))
            .child(self.mark_of_line(MARK, Some(mark), false, colors.dim, look))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(6.))
                            .child(div().min_w_0().truncate().child(SharedString::from(name)))
                            .children(on),
                    )
                    .child(small(says).truncate().text_color(ink)),
            )
            .child(
                small(span(now - since))
                    .flex_shrink_0()
                    .text_color(colors.dim),
            )
            .into_any_element()
    }
}
