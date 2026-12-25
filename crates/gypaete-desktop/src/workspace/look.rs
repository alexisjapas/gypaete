//! How the window is drawn: the list on marble, the tabs of the place that
//! is shown over their terminals, and what is asked over all of it.
//!
//! What a click does is in the parent module. Here is where things are,
//! and how they give way when the window is small.

use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, CursorStyle, Div, DragMoveEvent,
    ElementId, EmptyView, FontWeight, Hsla, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Stateful, Window, div, font, img, point, prelude::*, px, relative, size,
};
use gypaete_client::{SessionInfo, Status, WorktreeInfo};

use super::beside::SideEdge;
use super::bones::GROUND;
use super::dialogs::removed_in_words;
use super::folded::FOLDED_FOOTER_GAP;
use super::frame::{Around, to_the_last_pixel};
use super::order;
use super::remotes;
use super::tabs::TAB_WIDTH;
use super::together::{self, Thread};
use super::{DaemonBuild, End, ListEdge, Said, Selection, Workspace};
use crate::drawn::Named as _;
use crate::gaze::Gaze;
use crate::marble::{LIST, PAGE, marble};
use crate::marks::{self, Eye, LARGE_EYE, MARK, SMALL_EYE, WORDMARK};
use crate::menu::{self, Action, Runs};
use crate::places::{self, Line, Place, Row};
use crate::settings;
use crate::status::{self, Mark};
use crate::theme::{self, Colors, PAGE_TITLE_SIZE, TEXT_FONT, TITLE_FONT, Theme, Words};
use crate::voices::Voices;

pub(super) const TEXT_SIZE: Pixels = px(15.);
/// What a session says of itself, under its name.
pub(super) const SMALL_TEXT_SIZE: Pixels = px(13.);
pub(super) const HEADING_SIZE: Pixels = px(16.);
pub(super) const TITLE_SIZE: Pixels = px(21.);
/// The title of what goes together on a page that has its own title.
pub(super) const SECTION_TITLE_SIZE: Pixels = px(19.);
/// The room the number of agents that wait takes next to the name of the
/// window, with what is around it.
const WAITING_WIDTH: Pixels = px(96.);
/// What is being made is said in the place of its terminal from here on:
/// most of the time it is there before.
const LONG_START: Duration = Duration::from_millis(400);

/// What the place of what is in no repository is called.
pub(super) const TERMINALS: &str = "Terminals";
/// What is under the list.
const ADD_A_REPOSITORY: &str = "+ Add a repository";
const SETTINGS: &str = "Settings";
/// What leads to the changes of a worktree that is ready, and to the last
/// words of its agent.
pub(super) const REVIEW: &str = "Review";
/// What merges it once they were seen.
pub(super) const MERGE: &str = "Merge";

/// The height of what is above the list and above the terminal: their lower
/// edges are one line.
pub(super) const HEADER_HEIGHT: Pixels = px(54.);
/// How far the eye is from the side of the window: in the middle of a folded
/// list.
const EYE_LEFT: Pixels = px(22.);
/// A window that is less high than this keeps its room for the list and the
/// terminal: its name is not above the list, and the tabs are less high.
const COMPACT_HEIGHT: Pixels = px(360.);
const COMPACT_TABS_HEIGHT: Pixels = px(32.);
/// How high a `+` is.
pub(super) const PLUS: Pixels = px(20.);
/// How wide what is between two terminals is for the pointer, and between
/// the list and them. What is drawn is one line.
pub(super) const DIVIDER_WIDTH: Pixels = px(7.);
/// What the list has besides its words: the line between it and the
/// terminal, and what is lost by rounding.
const AROUND_WORDS: Pixels = px(3.);

/// What every part of the window is drawn with.
#[derive(Clone, Copy)]
pub(super) struct Look {
    pub(super) theme: Theme,
    pub(super) colors: Colors,
    pub(super) compact: bool,
    /// What the window draws around itself.
    pub(super) around: Around,
    /// What goes on is shown by something that moves.
    pub(super) moves: bool,
    /// The list only has its marks.
    pub(super) folded: bool,
    /// How far what turns is, from 0 to 1.
    pub(super) turn: f32,
}

/// What is said of something while the pointer rests on it.
pub(super) struct Tip {
    words: Voices,
    colors: Colors,
}

impl Tip {
    /// What makes one, for an element to show: a sentence, or names.
    pub(super) fn of(
        words: String,
        look: Look,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        Self::said(Voices::theirs(words), look)
    }

    /// The same for what names a part of the window, in the words of the
    /// application.
    pub(super) fn ours(
        words: String,
        look: Look,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        Self::said(Voices::ours(words), look)
    }

    fn said(words: Voices, look: Look) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let colors = look.colors;
        move |_, cx| {
            let words = words.clone();
            cx.new(|_| Self { words, colors }).into()
        }
    }
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors;
        // Away from the pointer.
        div().pl(px(12.)).pt(px(8.)).child(
            div()
                .max_w(px(320.))
                .px(px(10.))
                .py(px(5.))
                .bg(colors.raised)
                .border_1()
                .border_color(colors.line)
                .rounded(px(6.))
                .shadow_md()
                .font_family(TEXT_FONT)
                .text_size(SMALL_TEXT_SIZE)
                .text_color(colors.text)
                .child(self.words.clone()),
        )
    }
}

/// What follows the pointer while a tab, a repository or a worktree is
/// dragged: its name.
pub(super) struct Dragged {
    pub(super) label: SharedString,
    pub(super) colors: Colors,
    /// How far it is from where it would be, as what is dragged is under the
    /// pointer.
    pub(super) aside: Point<Pixels>,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors;
        let name = div()
            .relative()
            .left(self.aside.x)
            .top(self.aside.y)
            .max_w(TAB_WIDTH)
            .px(px(14.))
            .py(px(6.))
            .truncate()
            .bg(colors.raised)
            .border_1()
            .border_color(colors.accent)
            .rounded(px(6.))
            .shadow_md()
            .opacity(0.9)
            .font_family(TEXT_FONT)
            .text_size(TEXT_SIZE)
            .text_color(colors.text)
            .child(self.label.clone());
        div().flex().items_start().child(name)
    }
}

impl Look {
    /// How high what is above the terminal is.
    pub(super) fn tabs_height(self) -> Pixels {
        if self.compact {
            COMPACT_TABS_HEIGHT
        } else {
            HEADER_HEIGHT
        }
    }

    /// The room above and under the lines of the list.
    pub(super) fn around_the_list(self) -> (Pixels, Pixels) {
        (if self.compact { px(6.) } else { px(2.) }, px(8.))
    }

    /// The room above and under what is under the list.
    pub(super) fn around_the_footer(self) -> Pixels {
        if self.compact { px(4.) } else { px(10.) }
    }
}

/// A box that is ticked, or not.
pub(super) fn tick_box(ticked: bool, look: Look) -> Div {
    let colors = look.colors;
    div()
        .flex_shrink_0()
        .size(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(colors.accent)
        .when(ticked, |tick| {
            tick.bg(colors.accent).child(marks::mark(
                MARK,
                Mark::Done,
                colors.on_accent,
                colors.accent,
                0.,
            ))
        })
}

/// So many tabs, in words.
pub(super) fn tabs_in_words(count: usize, state: &str) -> String {
    match count {
        1 => format!("1 {state} tab"),
        _ => format!("{count} {state} tabs"),
    }
}

/// A button. `main` is the one Enter stands for.
pub(super) fn button(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    main: bool,
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    let button = face(id, words, main, look).cursor_pointer();
    if main {
        button.hover(move |style| style.bg(colors.accent.opacity(0.88)))
    } else {
        button.hover(move |style| style.border_color(colors.accent))
    }
}

/// The main button of what is asked, which is red when it takes something
/// away. Until the user can agree it stands back, and nothing about it
/// changes under the pointer.
pub(super) fn main_button(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    can_agree: bool,
    takes_away: bool,
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    let (ground, text) = if takes_away && !can_agree {
        // The red of the dark theme is too light to be read on once it
        // stands back.
        return face(id, words, false, look)
            .border_color(colors.failed)
            .text_color(colors.failed)
            .opacity(0.6);
    } else if takes_away {
        (colors.failed, colors.raised)
    } else {
        (colors.accent, colors.on_accent)
    };
    let button = face(id, words, true, look)
        .bg(ground)
        .border_color(ground)
        .text_color(text);
    if can_agree {
        button
            .cursor_pointer()
            .hover(move |style| style.bg(ground.opacity(0.88)))
    } else {
        button.opacity(0.5)
    }
}

/// What a button looks like while it is left alone.
pub(super) fn face(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    main: bool,
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    let (ground, border, text) = if main {
        (colors.accent, colors.accent, colors.on_accent)
    } else {
        (colors.raised, colors.line, colors.text)
    };
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(14.))
        .py(px(5.))
        .rounded(px(6.))
        .border_1()
        .bg(ground)
        .border_color(border)
        .text_color(text)
        .ours()
        .child(words.into())
}

/// One of several things to choose from, of which one is.
pub(super) fn chip(id: impl Into<ElementId>, chosen: bool, look: Look) -> Stateful<Div> {
    let colors = look.colors;
    let chip = div()
        .id(id)
        .px(px(10.))
        .rounded_full()
        .border_1()
        .cursor_pointer()
        .ours();
    if chosen {
        chip.bg(colors.accent)
            .border_color(colors.accent)
            .text_color(colors.on_accent)
    } else {
        chip.border_color(colors.line)
            .text_color(colors.dim)
            .hover(move |style| style.border_color(colors.accent).text_color(colors.text))
    }
}

/// What is under the pointer where a sign alone is what is clicked.
pub(super) fn touched(colors: &Colors) -> Hsla {
    colors.accent.opacity(0.28)
}

/// How wide words are on one line, in the voices they are said in.
fn width_of(
    words: &Voices,
    family: &'static str,
    weight: FontWeight,
    size: Pixels,
    window: &Window,
) -> Pixels {
    let font = gpui::Font {
        weight,
        ..font(family)
    };
    words.width(&font, size, window)
}

/// How wide what is under the list is when all of it is in words. The
/// numbers are the room around them, as it is laid out below.
fn footer_in_words(window: &Window) -> Pixels {
    let text = |words: &str| {
        let words = Voices::ours(words);
        width_of(&words, TEXT_FONT, FontWeight::NORMAL, TEXT_SIZE, window)
    };
    text(ADD_A_REPOSITORY) + text(SETTINGS) + marks::SIGN + px(18. + 30. + 6. + 15.)
}

/// What is in the box of what is asked, one thing under the other.
pub(super) fn asked(look: Look) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(if look.compact { px(6.) } else { px(12.) })
}

/// How many questions wait for the user.
pub(super) fn gold_count(count: usize, look: Look) -> Div {
    small(count.to_string())
        .flex_shrink_0()
        .min_w(px(20.))
        .px(px(6.))
        .rounded_full()
        .text_center()
        .font_weight(FontWeight::BOLD)
        .bg(look.colors.gold)
        .text_color(look.colors.on_gold)
}

/// Words that are said besides others.
pub(super) fn small(words: impl Into<SharedString>) -> Div {
    div().text_size(SMALL_TEXT_SIZE).child(words.into())
}

/// What a small button takes under the pointer: its ground, and what is
/// written on it. On the line that is shown, which has the color of the
/// others under the pointer, only the ground gets lighter: GPUI gives words
/// their color under the pointer once it moves, and a line can change under
/// one that does not. They would not be seen on a ground of their color.
pub(super) fn under_the_pointer(selected: bool, colors: &Colors) -> (Hsla, Hsla) {
    if selected {
        (colors.on_accent.opacity(0.22), colors.on_accent)
    } else {
        (colors.accent, colors.on_accent)
    }
}

/// The button that starts something where it is, on the line that is shown
/// or elsewhere. `tip` is what it starts: the sign does not say it.
pub(super) fn plus(
    id: impl Into<ElementId>,
    selected: bool,
    tip: String,
    look: Look,
) -> Stateful<Div> {
    let (ground, sign) = under_the_pointer(selected, &look.colors);
    div()
        .id(id)
        .flex_shrink_0()
        .size(PLUS)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .font_family(TEXT_FONT)
        .text_size(px(18.))
        // The same wherever it is on the stone.
        .when(!selected, |plus| plus.text_color(look.colors.dim_on_stone))
        .cursor_pointer()
        .hover(move |style| style.bg(ground).text_color(sign))
        .tooltip(Tip::ours(tip, look))
        .child("+")
}

/// What ties a worktree to the main working tree above it, as `tree` draws
/// it: a line that comes down to the middle of its name, and goes on to the
/// next one if there is one.
pub(super) fn tie(last: bool, color: Hsla) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .ml(px(16.))
        .w(px(12.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_shrink_0()
                .h(px(15.))
                .border_l_1()
                .border_b_1()
                .border_color(color),
        )
        .child(
            div()
                .flex_1()
                .when(!last, |below| below.border_l_1().border_color(color)),
        )
}

/// Whether a place can be dragged among those of its repository. Where some
/// are put together has no place of its own in the order, and they are not
/// shown at theirs while it lasts.
pub(super) fn can_be_dragged(line: &Line) -> bool {
    line.place.is_attached() && line.merge.is_none()
}

/// The green of what is merged at once, in the tree and around its button.
pub(super) fn tree_line(colors: &Colors, selected: bool) -> Hsla {
    if selected {
        colors.on_accent
    } else {
        colors.done
    }
}

/// The same line as [`tie`], over it, from the button of the main working
/// tree down to each worktree that is merged with others.
fn thread(thread: Thread, colors: &Colors) -> impl IntoElement + use<> {
    let color = colors.done;
    let down = div().absolute().left(px(23.)).top_0().w(px(3.)).bg(color);
    let (down, across) = match thread {
        Thread::Goes { last: true } => (down.h(px(16.)), true),
        Thread::Goes { last: false } => (down.bottom_0(), true),
        Thread::Passes => (down.bottom_0(), false),
    };
    let across = across.then(|| {
        div()
            .absolute()
            .left(px(23.))
            .top(px(13.))
            .w(px(13.))
            .h(px(3.))
            .bg(color)
    });
    div().absolute().inset_0().child(down).children(across)
}

/// What marks the tab that has the keys: a line along the top of it and,
/// among several that share the screen, of its terminal. Laid over what it
/// is the child of, which has to be `relative`.
pub(super) fn focus_mark(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(2.))
        .bg(color)
}

/// The stone of a page, by what the page is of.
fn stone_of(name: &str) -> u32 {
    name.bytes().fold(2, |stone: u32, byte| {
        stone.wrapping_mul(31).wrapping_add(byte.into())
    })
}

/// What follows the name of a worktree whose folder is gone.
const MISSING: &str = " (missing)";

/// The name of a line, as it is drawn: that of a worktree as git has it,
/// that of the terminals and what says that a folder is gone in the words
/// of the application.
fn line_in_voices(place: &Place, name: String) -> Voices {
    if place.is_loose() {
        return Voices::ours(name);
    }
    match name.strip_suffix(MISSING) {
        Some(name) => Voices::theirs(name).and_ours(MISSING),
        None => Voices::theirs(name),
    }
}

/// What the line of a place is called.
pub(super) fn name_of_line(place: &Place, worktree: Option<&WorktreeInfo>) -> String {
    if place.is_loose() {
        return TERMINALS.to_owned();
    }
    let name = places::name(place, worktree);
    match worktree {
        Some(worktree) if worktree.missing => name + MISSING,
        _ => name,
    }
}

/// How the tests ask for the line of a place.
pub(super) fn name_of_part(place: &Place) -> String {
    format!("place:{}/{}", place.repository, place.worktree)
}

/// What the line of a place is drawn with: the one that is shown and those
/// where an agent waits stand out from the stone.
pub(super) struct Ground {
    pub(super) background: Option<Hsla>,
    pub(super) border: Hsla,
    pub(super) text: Hsla,
    /// What is said besides, and the mark of what has no color.
    pub(super) dim: Hsla,
}

impl Ground {
    pub(super) fn of(selected: bool, waiting: bool, colors: &Colors) -> Self {
        match (selected, waiting) {
            (true, _) => Self {
                background: Some(colors.accent),
                border: colors.accent,
                text: colors.on_accent,
                dim: colors.dim_on_accent,
            },
            (false, true) => Self {
                background: Some(colors.wash),
                border: colors.wash_line,
                text: colors.text,
                dim: colors.gold_text,
            },
            (false, false) => Self {
                background: None,
                border: colors.accent.opacity(0.),
                text: colors.text,
                dim: colors.dim_on_stone,
            },
        }
    }
}

pub(super) fn mark_color(mark: Mark, colors: &Colors, otherwise: Hsla) -> Hsla {
    match mark {
        Mark::Waiting => colors.gold,
        Mark::Working => colors.working,
        Mark::Over | Mark::Done => colors.done,
        Mark::Failed => colors.failed,
        Mark::Program | Mark::Idle | Mark::Ended | Mark::Stopped => otherwise,
    }
}

impl Workspace {
    /// The mark of a state. The one of what works turns: the window is then
    /// drawn again for its next step.
    pub(super) fn mark(&self, mark: Mark, color: Hsla, look: Look) -> impl IntoElement + use<> {
        self.sized_mark(MARK, mark, color, look)
    }

    fn sized_mark(
        &self,
        side: Pixels,
        mark: Mark,
        color: Hsla,
        look: Look,
    ) -> impl IntoElement + use<> {
        if mark == Mark::Working {
            self.turns.set(look.moves);
        }
        marks::mark(side, mark, color, look.colors.on_gold, look.turn)
    }

    /// What the line of a place says under its name.
    pub(super) fn words_of_place(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Voices> {
        if self.end_of(place) == Some(End::Removed) {
            let badge = status::of_place(tabs.iter().copied());
            return Some(removed_in_words(badge.as_ref().map(|badge| &*badge.text)));
        }
        if let Some(asks) = status::asking(tabs, &self.questions_of(place)) {
            return Some(asks);
        }
        // One that is merged with others, or that could be if it were not for
        // one of them.
        if let Some(words) = self.together_in_words(place) {
            return Some(words);
        }
        // Where it is shown, the proposal or the request itself is.
        if self.place != *place
            && let Some(proposed) = status::proposed(tabs).or_else(|| status::lost(tabs))
        {
            return Some(proposed);
        }
        // An agent that waits for the user comes first, whatever it is about.
        if status::mark_of_place(tabs) != Some(Mark::Waiting)
            && let Some(update) = self.update_in_words(place)
        {
            return Some(update);
        }
        let readiness = self
            .worktree(place)
            .and_then(|known| known.readiness.as_ref());
        status::of_line(tabs, readiness).map(|badge| badge.text)
    }

    /// The mark of a place. A question that is open there comes first: what
    /// is ready stays so meanwhile. One that came to its end has that of what
    /// is done, whatever its tabs are.
    pub(super) fn mark_of(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Mark> {
        if let Some(mark) = self.mark_of_merge(place) {
            return Some(mark);
        }
        match self.end_of(place) {
            Some(End::Removed) => Some(Mark::Done),
            _ if !self.questions_of(place).is_empty() => Some(Mark::Waiting),
            Some(_) => Some(Mark::Done),
            None => status::mark_of_place(tabs),
        }
    }

    /// The mark of a place and the words of its line.
    #[cfg(test)]
    pub(crate) fn told_of(&self, place: &Place) -> (Option<Mark>, Option<String>) {
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        (
            self.mark_of(place, &tabs),
            self.words_of_place(place, &tabs)
                .map(|words| words.to_string()),
        )
    }

    /// The mark of a tab: that of its session, unless its agent asks
    /// something, or said that the work is ready.
    pub(super) fn mark_of_tab(&self, tab: &SessionInfo) -> Mark {
        let asks = |question: &gypaete_client::Question| question.session.as_ref() == Some(&tab.id);
        match status::mark(tab) {
            _ if self.open_questions_where(asks) > 0 => Mark::Waiting,
            Mark::Over if self.end_of(&Place::of(tab)).is_some() => Mark::Done,
            mark => mark,
        }
    }

    // ---------------------------------------------------------------- List

    /// How wide the list has to be for the eye, the name of the window and,
    /// when an agent waits, how many do.
    fn brand_width(waits: bool) -> Pixels {
        let name = EYE_LEFT + SMALL_EYE + px(10.) + WORDMARK.width + px(12.);
        if waits { name + WAITING_WIDTH } else { name }
    }

    /// The name of the window, with the eye that says at a glance how much
    /// goes on and whether an agent waits, and how many do. A click on the
    /// eye folds the list, and unfolds it. The name goes away where it would
    /// be cut.
    fn brand(&self, width: Pixels, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let with = |status: Status| {
            self.sessions
                .iter()
                .filter(|session| !session.stopped && session.exit.is_none())
                .filter(move |session| session.status == status)
        };
        let eye = if self.client.is_none() {
            Eye::Asleep
        } else {
            Eye::open(self.how_many_wait(), with(Status::Working).count())
        };
        let pill = self.pill(look, cx);
        // It is only drawn by the window while it is not at rest.
        let now = cx.background_executor().now();
        let pose = self.gaze.pose(now).filter(|_| look.moves);
        let drawn = match pose.and_then(|pose| marks::moving_eye(eye, pose)) {
            Some(moving) => moving.into_any_element(),
            None => img(self.eyes.small(eye)).size(SMALL_EYE).into_any_element(),
        };
        let eye = div()
            .id("eye")
            .named(&self.drawn, || "eye".to_owned())
            .flex_shrink_0()
            .rounded_full()
            .cursor_pointer()
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.gaze.watch(*over, cx.background_executor().now());
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.gaze.blink(cx.background_executor().now());
                this.toggle_list(cx);
            }))
            .child(drawn);
        if look.folded {
            return div()
                .h(HEADER_HEIGHT)
                .flex_shrink_0()
                .flex()
                .items_center()
                // Where it is in the wide list: it stays under the pointer
                // that clicked on it.
                .pl(EYE_LEFT)
                .child(eye);
        }
        let name = (Self::brand_width(pill.is_some()) <= width).then(|| {
            img(self.wordmark.of(look.theme))
                .flex_shrink_0()
                .w(WORDMARK.width)
                .h(WORDMARK.height)
        });
        div()
            .h(HEADER_HEIGHT)
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(EYE_LEFT)
            .pr(px(12.))
            .child(eye)
            .child(
                self.moves_the_window(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .children(name),
                    look,
                    cx,
                ),
            )
            .children(pill)
    }

    /// The list: the place of what is in no repository, then every
    /// repository with its working trees under its name.
    fn list(
        &self,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let (above, under) = look.around_the_list();
        let mut list = div()
            .id("places")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pt(above)
            .pb(under);
        list = Self::takes_places(list, cx);
        let rows = places::rows(&self.sessions, &self.worktrees);
        if look.folded {
            return list
                .children(self.folded_list(rows, look, window, cx))
                .child(self.empty_part_of_the_list(look, cx));
        }
        for (index, row) in rows.into_iter().enumerate() {
            let onto = self.repository_at(&row).map(str::to_owned);
            let ends = match &row {
                Row::Terminals | Row::Separator => (false, false),
                Row::Repository { .. } => (true, false),
                Row::Worktree(line) => (false, line.last),
            };
            let onto_worktree = self.worktree_at(&row);
            let own = match &row {
                Row::Worktree(line) if line.place.is_attached() => Some(line.place.clone()),
                _ => None,
            };
            let line = match row {
                // What is in no repository: a place like the others, which
                // is always there.
                Row::Terminals => {
                    let line = Line {
                        place: Place::default(),
                        listed: None,
                        last: true,
                        merge: None,
                    };
                    self.place_row(index, &line, look, cx).into_any_element()
                }
                Row::Separator => div()
                    .flex_shrink_0()
                    .mx(px(18.))
                    .mt(px(8.))
                    .border_t_1()
                    .border_color(colors.line_on_stone)
                    .into_any_element(),
                Row::Repository { name, listed } => self
                    .repository_row(index, name, listed, look, cx)
                    .into_any_element(),
                Row::Worktree(line) => self.place_row(index, &line, look, cx).into_any_element(),
            };
            let line = div().flex_shrink_0().child(line);
            let line = self.gives_its_place(line, onto.as_deref(), ends, look, cx);
            let line = self.gives_its_place_among(line, onto_worktree, cx);
            let shown = own.and_then(|own| self.landing_beside(&own, false, look));
            list = list.child(line.children(shown));
        }
        list.child(self.empty_part_of_the_list(look, cx))
    }

    /// The repository whose place one that is dragged over a line takes. The
    /// daemon has an order for those it listed: what is above them is the
    /// place of the first, and what is under them that of the last.
    pub(super) fn repository_at<'a>(&'a self, row: &'a Row) -> Option<&'a str> {
        let order = places::repositories(&self.worktrees);
        let name = match row {
            Row::Terminals | Row::Separator => return order.first().copied(),
            Row::Repository { name, .. } => name.as_str(),
            Row::Worktree(line) => line.place.repository.as_str(),
        };
        let known = order.iter().find(|known| **known == name);
        known.or(order.last()).copied()
    }

    /// The worktree whose place one of the same repository that is dragged
    /// over a line takes. The main working tree stays the first: what is
    /// over it, or over the name of the repository, is the place of the
    /// first worktree. The daemon has an order for those it listed.
    pub(super) fn worktree_at(&self, row: &Row) -> Option<Place> {
        let (repository, name) = match row {
            Row::Terminals | Row::Separator => (self.repository_at(row)?, ""),
            Row::Repository { name, .. } => (name.as_str(), ""),
            Row::Worktree(Line { place, .. }) => {
                (place.repository.as_str(), place.worktree.as_str())
            }
        };
        // Those that are being merged are not at their place meanwhile: what
        // is over their lines or that of the merge is the place of the first
        // of the others.
        let order = self.in_their_place(repository);
        let is_merge = self.merge_at(&Place::new(repository, name)).is_some();
        let onto = if name.is_empty() || is_merge {
            order.first()
        } else {
            let known = order.iter().find(|known| **known == name);
            known
                .or(order.first().filter(|_| self.is_merging(repository)))
                .or(order.last())
        };
        onto.map(|onto| Place::new(repository, onto))
    }

    /// Where one goes that is dragged under all the worktrees of its
    /// repository.
    pub(super) fn last_worktree_of(&self, repository: &str) -> Option<Place> {
        let order = self.in_their_place(repository);
        order.last().map(|last| Place::new(repository, last))
    }

    /// The marble under the last line: two clicks there do what they do on
    /// the edge of the list.
    fn empty_part_of_the_list(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let empty = div()
            .id("under-the-list")
            .named(&self.drawn, || "under-the-list".to_owned())
            .relative()
            .flex_1()
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.fit_list(window, cx);
                }
            }));
        let last = places::repositories(&self.worktrees).last().copied();
        let empty = self.gives_its_place(empty, last, (false, false), look, cx);
        let last = last.and_then(|repository| self.last_worktree_of(repository));
        self.gives_its_place_among(empty, last, cx)
    }

    /// The mark of a place on its line. A place without a tab has a ring as
    /// large as the others: the names are in one column.
    pub(super) fn mark_of_line(
        &self,
        side: Pixels,
        mark: Option<Mark>,
        selected: bool,
        dim: Hsla,
        look: Look,
    ) -> AnyElement {
        let Some(mark) = mark else {
            return div()
                .flex_shrink_0()
                .size(side)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size((side * 0.4).round())
                        .rounded_full()
                        .border_1()
                        .border_color(dim),
                )
                .into_any_element();
        };
        let color = match mark {
            // The eye keeps its gold wherever it is.
            Mark::Waiting => look.colors.gold,
            _ if selected => look.colors.on_accent,
            _ => mark_color(mark, &look.colors, dim),
        };
        self.sized_mark(side, mark, color, look).into_any_element()
    }

    /// How wide the list has to be for all that is written in it to be
    /// read. What an agent says takes two lines when it is long.
    fn width_of_words(&self, window: &Window) -> Pixels {
        let wide = |words: &Voices, family: &'static str, weight: FontWeight, size: Pixels| {
            width_of(words, family, weight, size, window)
        };
        let small = |words: &Voices| wide(words, TEXT_FONT, FontWeight::NORMAL, SMALL_TEXT_SIZE);
        // The line that is shown is bold: its width is that of any line, so
        // that the list does not have to change when another one is.
        let bold = |words: &Voices| wide(words, TEXT_FONT, FontWeight::BOLD, TEXT_SIZE);
        let title = |words: &Voices, size| wide(words, TITLE_FONT, FontWeight::NORMAL, size);

        // The numbers are the room around the words, as they are laid out
        // above and below.
        let brand = Self::brand_width(self.has_pill());
        let footer = footer_in_words(window);
        let rows = places::rows(&self.sessions, &self.worktrees);
        let lines = rows.iter().map(|row| {
            let (place, listed) = match row {
                Row::Separator => return Pixels::ZERO,
                Row::Repository { name, .. } => {
                    return title(&Voices::theirs(name), HEADING_SIZE) + px(18. + 20. + 18.);
                }
                Row::Terminals => (Place::default(), None),
                Row::Worktree(line) => (line.place.clone(), line.listed),
            };
            let further = match row {
                Row::Worktree(line) => together::further(line),
                _ => Pixels::ZERO,
            };
            let worktree = listed.and_then(|listed| self.worktrees.get(listed));
            let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, &place).collect();
            let name = name_of_line(&place, worktree);
            let name = bold(&line_in_voices(&place, name));
            let badge = self
                .words_of_place(&place, &tabs)
                .map(|words| small(&words));
            // Lines are cut between words: half of it is not enough.
            let badge = badge.map_or(Pixels::ZERO, |wide| wide.min(wide / 2. + px(36.)));
            let count = match tabs.len() {
                0 | 1 => Pixels::ZERO,
                count => small(&Voices::theirs(count.to_string())) + px(9.),
            };
            let distance = remotes::on_the_line(worktree).map_or(Pixels::ZERO, |distance| {
                small(&Voices::theirs(distance)) + px(9.)
            });
            let tie = if place.is_attached() {
                px(28.) + further
            } else {
                px(0.)
            };
            let plus = if place.is_loose() { px(29.) } else { px(0.) };
            // As wide before the last words were read as after.
            let end = match self.end_of(&place) {
                Some(_) => {
                    small(&Voices::ours(REVIEW)).max(small(&Voices::ours(MERGE))) + px(16. + 9.)
                }
                None => Pixels::ZERO,
            };
            let together = self.words_of_group(&place).map_or(Pixels::ZERO, |words| {
                wide(
                    &Voices::ours(words),
                    TEXT_FONT,
                    FontWeight::BOLD,
                    SMALL_TEXT_SIZE,
                ) + px(18. + 9.)
            });
            name.max(badge)
                + distance
                + count
                + tie
                + plus
                + end
                + together
                + px(16. + 20. + 16. + 9.)
        });
        lines.fold(brand.max(footer), Pixels::max) + AROUND_WORDS
    }

    /// Makes the list as wide as its words, or gives it back its standard
    /// width when it is.
    fn fit_list(&mut self, window: &Window, cx: &mut Context<Self>) {
        let words = self.width_of_words(window);
        self.panel.fit(words, window.viewport_size().width);
        self.panel.keep(cx);
        cx.notify();
    }

    /// The edge of the list: it is dragged to give the list another width,
    /// and two clicks fit it to its words. Laid over the line that is
    /// `at` the right of the list.
    fn list_edge(
        &self,
        at: Pixels,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = look.colors.accent;
        div()
            .id("list-edge")
            .named(&self.drawn, || "list-edge".to_owned())
            .absolute()
            .occlude()
            .top_0()
            .left(at - (DIVIDER_WIDTH / 2.).round())
            .h_full()
            .w(DIVIDER_WIDTH)
            .cursor_col_resize()
            .hover(move |style| style.bg(accent.opacity(0.35)))
            .on_drag(ListEdge, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.fit_list(window, cx);
                }
            }))
    }

    /// The name of a repository, above its working trees. A worktree is
    /// made from here: what ends something is only in the menu of a right
    /// click, where a stray click does not reach it.
    fn repository_row(
        &self,
        index: usize,
        name: String,
        listed: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let line = div()
            .id(("repository", index))
            .named(&self.drawn, || format!("repository:{name}"))
            // The list scrolls when it is too long: its lines are not
            // squeezed.
            .flex_shrink_0()
            .flex()
            .items_center()
            .pt(px(10.))
            .pb(px(3.))
            .font_family(TITLE_FONT)
            .text_size(HEADING_SIZE)
            .text_color(look.colors.title_on_stone)
            // Its button ends where what is at the end of a line does.
            .px(px(18.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name.clone())),
            );
        if !listed {
            return line;
        }
        let missing = self.is_missing(&Place::new(&name, ""));
        let actions = menu::of_repository(&name, missing, &self.agents);
        let new = menu::new_worktree(&name, &self.agents);
        let tip = new.label();
        // Its name is what it is dragged by, to give it another place.
        let dragged = Place::new(&name, "");
        let line = order::dragged_by(line.cursor_grab(), dragged, &name, look).on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_menu(event.position, actions.clone(), window, cx);
            }),
        );
        let asked = self.asked_in(&name);
        let line = line.children((asked > 0).then(|| {
            div()
                .id(("asked", index))
                .named(&self.drawn, || format!("asked:{name}"))
                .relative()
                .flex_shrink_0()
                .mr(px(6.))
                .font_family(TEXT_FONT)
                .cursor_pointer()
                .tooltip(Tip::of("Show what its agents ask you".to_owned(), look))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_overview(window, cx);
                }))
                .child(gold_count(asked, look))
        }));
        if missing {
            return line;
        }
        line.child(
            plus(("new-worktree", index), false, tip, look)
                .named(&self.drawn, || format!("new-worktree:{name}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.choose(new.clone(), window, cx);
                })),
        )
    }

    /// The line of a place: what ties a worktree to the main working tree
    /// of its repository, its name, what its tabs say together, and how
    /// many they are when there are several. The one that is shown and
    /// those where an agent waits stand out from the stone.
    fn place_row(
        &self,
        index: usize,
        line: &Line,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let place = &line.place;
        let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
        let name = name_of_line(place, worktree);
        let missing = worktree.is_some_and(|worktree| worktree.missing);
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let mark = self.mark_of(place, &tabs);
        let selected = self.place == *place;
        let waiting = mark == Some(Mark::Waiting);
        let Ground {
            background,
            border,
            text,
            dim,
        } = Ground::of(selected, waiting, &colors);
        let badge = self.words_of_place(place, &tabs);
        let noted = self.note_line(place, &name, badge.as_ref(), mark);
        let label = name.clone();
        // In the middle of the first line, whatever follows.
        let mark = div()
            .flex_shrink_0()
            .pt(px(2.))
            .child(self.mark_of_line(MARK, mark, selected, dim, look));
        let end = self.end_button(
            ("end", index),
            format!("end:{}", name_of_part(place)),
            place,
            selected,
            look,
            cx,
        );
        let together = self.group_button(index, place, selected, look, cx);
        let thread_of_place = self.thread_of(place);
        let lit = self.is_lit(place);
        let bold = selected || waiting;
        let mut words = div().flex_1().min_w_0().flex().flex_col().child(
            div()
                .truncate()
                .when(bold, |name| name.font_weight(FontWeight::BOLD))
                .child(line_in_voices(place, name)),
        );
        if let Some(badge) = badge {
            words = words.child(
                small_said(badge)
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_color(dim),
            );
        }

        // How far it is from where it is pushed.
        let distance = remotes::on_the_line(worktree).map(|distance| {
            let there = worktree.and_then(|worktree| worktree.remote.as_ref());
            let tip = there.map_or_else(String::new, |there| {
                format!("{}: {}", there.remote, remotes::in_a_sentence(there))
            });
            div()
                .id(("distance", index))
                .flex_shrink_0()
                .tooltip(Tip::of(tip, look))
                .child(small(distance).text_color(dim))
        });
        let actions = match worktree {
            Some(worktree) => menu::of_worktree(worktree, &self.agents),
            None => menu::to_start(place, &self.agents),
        };
        let to_show = place.clone();
        // Nothing runs there: it stands back from where something does.
        let runs = tabs.iter().any(|tab| !tab.stopped);
        let row = div()
            .id(("place", index))
            .named(&self.drawn, || name_of_part(place))
            .flex_1()
            .min_w_0()
            .mb(px(2.))
            .flex()
            .items_start()
            .gap(px(9.))
            .px(px(9.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(if lit { colors.done } else { border })
            .when_some(background, |row, background| row.bg(background))
            .text_color(if selected || (runs && !missing) {
                text
            } else {
                dim
            })
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(move |style| style.border_color(colors.accent.opacity(0.45)))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.visit(to_show.clone(), window, cx);
            }))
            .when(can_be_dragged(line), |row| {
                order::dragged_by(row, place.clone(), &label, look)
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, actions.clone(), window, cx);
                }),
            )
            .child(mark)
            .child(words)
            .children(distance)
            .when(tabs.len() > 1, |row| {
                row.child(
                    small(tabs.len().to_string())
                        .flex_shrink_0()
                        .text_color(dim),
                )
            })
            .children(end)
            .children(together)
            .children(noted)
            // A terminal outside of the repositories is opened from its
            // line.
            .when(place.is_loose(), |row| {
                row.child(
                    plus("new-terminal", selected, "New terminal".to_owned(), look)
                        .named(&self.drawn, || "new-terminal".to_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            // The line under the button is not what was
                            // clicked.
                            cx.stop_propagation();
                            this.open_tab(&Place::default(), &Runs::Terminal, window, cx);
                        })),
                )
            });
        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .px(px(8.))
            .when(place.is_attached(), |line_of_place| {
                match together::ties(line, &colors) {
                    Some(ties) => line_of_place.children(ties),
                    None => line_of_place.child(tie(line.last, colors.title_on_stone)),
                }
            })
            .children(thread_of_place.map(|going| thread(going, &colors)))
            .child(row)
    }

    /// What is under the list: what adds to it, what changes the theme and,
    /// only when there is something to say, that the daemon is not the one
    /// this window would have started.
    ///
    /// When the list is too narrow for all the words, the settings are the
    /// first to have only their sign. Then what adds a repository is cut.
    fn footer(
        &self,
        width: Pixels,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let other_theme = match look.theme.other() {
            Theme::Light => "Light theme",
            Theme::Dark => "Dark theme",
        };
        let sign = div()
            .id("theme")
            .named(&self.drawn, || "theme".to_owned())
            .relative()
            .flex_shrink_0()
            .p(px(3.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(move |style| style.bg(touched(&colors)))
            .tooltip(Tip::ours(other_theme.to_owned(), look))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.switch_theme(cx);
            }))
            // The same color as the sign of the settings and the words beside it.
            .child(marks::sign(look.theme, colors.dim_on_stone));
        let settings = div()
            .id("settings")
            .named(&self.drawn, || "settings".to_owned())
            .relative()
            .flex_shrink_0()
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_settings(window, cx);
            }));
        let in_words = !look.folded && footer_in_words(window) + AROUND_WORDS <= width;
        let settings = if in_words {
            settings
                .hover(move |style| style.text_color(colors.title_on_stone))
                .ours()
                .child(SETTINGS)
        } else {
            settings
                .p(px(3.))
                .rounded(px(5.))
                .hover(move |style| style.bg(touched(&colors)))
                .tooltip(Tip::ours("Settings".to_owned(), look))
                .child(marks::sliders(colors.dim_on_stone))
        };
        if look.folded {
            // What there is to say takes room: it is said once the list is
            // unfolded, which a click here does.
            let said = (self.daemon != DaemonBuild::Same).then(|| {
                div()
                    .id("daemon-differs")
                    .px(px(8.))
                    .cursor_pointer()
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.title_on_stone)
                    .tooltip(Tip::of(
                        "The daemon is another build of Gypaete than this window.".to_owned(),
                        look,
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_list(cx)))
                    .child("!")
            });
            return div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(FOLDED_FOOTER_GAP)
                .py(look.around_the_footer())
                .text_color(colors.dim_on_stone)
                .children(said)
                .child(
                    plus("add-repository", false, "Add a repository".to_owned(), look)
                        .named(&self.drawn, || "add-repository".to_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask_for_repository(window, cx);
                        })),
                )
                .child(settings)
                .child(sign);
        }
        let build = match self.daemon {
            DaemonBuild::Same => None,
            DaemonBuild::Successor => Some(
                div()
                    .child(small("This build of Gypaete was replaced."))
                    .child(small("Close this window and open Gypaete again.")),
            ),
            DaemonBuild::Other => Some(
                div()
                    .child(small(
                        "The daemon is another build of Gypaete than this window.",
                    ))
                    .child(
                        div()
                            .id("restart-daemon")
                            .cursor_pointer()
                            .text_color(colors.title_on_stone)
                            .hover(|style| style.underline())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.restart_daemon(window, cx);
                            }))
                            .ours()
                            .child("Restart the daemon"),
                    )
                    .child(small("Its sessions keep running.")),
            ),
        };
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pl(px(18.))
            // The sign has its own room around it.
            .pr(px(15.))
            .py(look.around_the_footer())
            .text_color(colors.dim_on_stone)
            .children(build)
            .child(
                div()
                    .flex()
                    .items_center()
                    // The signs have their own room around them.
                    .gap(if in_words { px(10.) } else { px(4.) })
                    .child(
                        div()
                            .id("add-repository")
                            .named(&self.drawn, || "add-repository".to_owned())
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .hover(move |style| style.text_color(colors.title_on_stone))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.ask_for_repository(window, cx);
                            }))
                            .child(Voices::ours(ADD_A_REPOSITORY)),
                    )
                    .child(div().flex_1())
                    .child(settings)
                    .child(sign),
            )
    }

    // ---------------------------------------------------------------- Main

    /// A page of marble, for when there is no terminal to show. Each has
    /// its own stone, and none that of the list.
    fn page(&self, stone: u32, eye: Eye, content: impl IntoElement, look: Look) -> Div {
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(look.colors.background)
            .child(marble(
                self.page_surface.clone(),
                self.stone.wrapping_add(stone),
                PAGE,
                look.theme,
                Vec::new(),
            ))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .p(px(16.))
                    .when(!look.compact, |page| {
                        page.child(img(self.eyes.large(eye)).flex_shrink_0().size(LARGE_EYE))
                    })
                    .child(content),
            )
    }

    /// What is shown to the right of the list. A tab that is dropped on what
    /// one alone shows shares the screen with it.
    fn shown(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let content = self.shown_content(look, window, cx);
        let alone = self
            .selected()
            .filter(|_| !self.is_covered() && !self.layouts.contains_key(&self.place));
        let target = alone.and_then(|tab| self.drop_target(tab, look, cx));
        // Over the terminal that is not there yet, which takes what is
        // typed meanwhile.
        let making = match &self.selection {
            Selection::Starting(_, Some(_))
                if !self.is_covered()
                    && self.is_starting(cx)
                    && self.starting_since.elapsed() >= LONG_START =>
            {
                Some(self.making_a_worktree(look))
            }
            _ => None,
        };
        div()
            .named(&self.drawn, || "shown".to_owned())
            .relative()
            .size_full()
            .child(content)
            .children(making)
            .children(target)
            .into_any_element()
    }

    /// The place that is shown when its directory is gone and nothing that
    /// is there to see runs in it.
    fn gone(&self) -> Option<&Place> {
        let nothing_to_see = match &self.selection {
            Selection::Nothing => true,
            Selection::Session(session) => self.session(session).is_some_and(|tab| tab.stopped),
            Selection::Starting(..) => false,
        };
        (nothing_to_see && self.is_missing(&self.place)).then_some(&self.place)
    }

    /// What can be opened in a place that has no tab, one line under the
    /// other. The agents share theirs, and go on under it when they are too
    /// many for it. All share one in a window that is too low for several.
    fn to_open_first(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let mut lines = menu::of_empty_place(&self.place, &self.agents);
        if look.compact {
            lines = vec![lines.concat()];
        }
        let mut index = 0_usize;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w(px(260.))
            .max_w(px(560.))
            // One line has all the room there is, not what its words take.
            .when(look.compact, |lines| lines.w(px(560.)))
            .children(lines.into_iter().map(|line| {
                let buttons: Vec<_> = line
                    .into_iter()
                    .map(|action| {
                        let (words, name) = match &action {
                            Action::NewTab {
                                runs: Runs::Terminal,
                                ..
                            } => ("Open a terminal".to_owned(), "first-terminal".to_owned()),
                            Action::NewWorktree { .. } => {
                                ("New worktree".to_owned(), "first-worktree".to_owned())
                            }
                            // An agent, by its name.
                            _ => (action.label(), format!("first:{}", action.label())),
                        };
                        let main = index == 0;
                        index += 1;
                        button(("open-first", index), words, main, look)
                            .flex_grow(1.)
                            .flex_basis(px(120.))
                            .text_center()
                            .named(&self.drawn, || name)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.choose(action.clone(), window, cx);
                            }))
                    })
                    .collect();
                div().flex().flex_wrap().gap(px(8.)).children(buttons)
            }))
    }

    fn shown_content(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let gone = self.gone();
        let without_marble = if self.in_settings {
            // In the place of the terminal, until the user has chosen.
            Some(self.settings_page(look, cx))
        } else if self.is_side_whole() {
            self.side_page(look, window, cx)
        } else if gone.is_some() {
            None
        } else {
            let view = || Some(self.shown_view()?.clone().into_any_element());
            self.shared(look, cx).or_else(view)
        };
        if let Some(shown) = without_marble {
            // The stone of a page is not kept for the next one.
            self.page_surface
                .update(cx, |surface, _| surface.clear(window));
            return shown;
        }
        let stopped = self
            .selected()
            .and_then(|selected| self.session(selected))
            .filter(|session| session.stopped);
        let content = |title: String, words: String| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .text_center()
                .child(
                    div()
                        .font_family(TITLE_FONT)
                        .text_size(PAGE_TITLE_SIZE)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .max_w(px(560.))
                        .text_color(colors.dim_on_stone)
                        .child(SharedString::from(words)),
                )
        };
        let stone_of_place =
            |place: &Place| stone_of(&places::heading(&place.repository, &place.worktree));
        if let Some(place) = gone {
            let path = self.worktree(place).map_or("", |known| known.path.as_str());
            let heading = self.heading_of(place);
            let content = if place.is_attached() {
                content(
                    format!("{heading} is gone"),
                    format!(
                        "There is nothing at {path} any more. \u{201c}Remove worktree\u{201d}, in \
                         the menu of its line, takes it out of the list. Its branch stays."
                    ),
                )
            } else {
                let repository = place.repository.clone();
                let find = button("find-repository", "Find its new location", true, look)
                    .named(&self.drawn, || "find-repository".to_owned())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.ask_for_location(repository.clone(), window, cx);
                    }));
                content(
                    format!("{heading} is not where it was"),
                    format!(
                        "There is no repository at {path} any more. If its folder was moved, show \
                         where it is now: it keeps its name, its worktrees and its tabs."
                    ),
                )
                .child(find)
            };
            return self
                .page(stone_of_place(place), Eye::Asleep, content, look)
                .into_any_element();
        }
        match stopped {
            // In the place of its terminal, until it is started again: a
            // click anywhere here does it too.
            Some(session) => {
                let stone = stone_of(session.id.as_str());
                let label = status::label(session).to_owned();
                let content = content(label, status::WHEN_STOPPED.to_owned()).child(button(
                    "start-again",
                    "Start it again",
                    true,
                    look,
                ));
                self.page(stone, Eye::Asleep, content, look)
                    .id("stopped-session")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_shown(window, cx);
                    }))
                    .into_any_element()
            }
            None => {
                let place = &self.place;
                let words = if place.is_loose() {
                    "What you open here runs in your home directory."
                } else if place.is_attached() {
                    "What you open here runs in this worktree."
                } else {
                    "A terminal or an agent opened here works in the folder of the repository. A new \
                     worktree is a folder and a branch of its own, to work in parallel."
                };
                let content = content("No tab here".to_owned(), words.to_owned())
                    .child(self.to_open_first(look, cx));
                self.page(stone_of_place(&self.place), Eye::Awake, content, look)
                    .into_any_element()
            }
        }
    }
}

impl Workspace {
    /// The colors and the room there is, for the window as it is now.
    pub(super) fn look(&self, window: &Window, cx: &App) -> Look {
        let theme = theme::current(cx);
        let settings = settings::current(cx);
        Look {
            theme,
            colors: theme.colors(),
            compact: window.viewport_size().height < COMPACT_HEIGHT,
            folded: self.panel.folded,
            around: Around::of(window, settings, cx),
            moves: settings.animations,
            turn: if settings.animations {
                self.turn(cx)
            } else {
                0.
            },
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.clear();
        self.turns.set(false);
        self.note_what_is_read(window);
        self.say_what_is_looked_at(window);
        self.note_what_is_reviewed(window, cx);
        self.try_groups(cx);
        // Let go of where it goes nowhere: it is no longer over anything.
        if !cx.has_active_drag() {
            self.dropping = None;
            self.landing = None;
            self.went_elsewhere = false;
            if std::mem::take(&mut self.resizing) {
                self.panel.keep(cx);
            }
        }
        let look = self.look(window, cx);
        let colors = look.colors;
        self.drop_what_left(look, cx);
        let has_eye = !look.compact || look.folded;
        if !has_eye {
            // Nothing says that the pointer left what is not drawn.
            self.gaze = Gaze::default();
        } else if look.moves && self.gaze.is_moving(cx.background_executor().now()) {
            window.request_animation_frame();
        }

        let list_width = self.panel.width(window.viewport_size().width);
        let main_width = window.viewport_size().width - list_width;
        self.note_the_room(main_width, window, cx);
        self.follow_the_tab(main_width);
        let list = div()
            .relative()
            .w(list_width)
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .border_r_1()
            .border_color(colors.line_on_stone)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    // Folded, the eye is there whatever the room: it is what
                    // unfolds the list.
                    .when(has_eye, |list| list.child(self.brand(list_width, look, cx)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(self.list(look, window, cx))
                            // What parts it from what is under it. What falls
                            // lies on it.
                            .child(div().flex_shrink_0().h(GROUND).bg(colors.line_on_stone))
                            .child(self.draw_bones(look, cx)),
                    )
                    .child(self.footer(list_width, look, window, cx)),
            );

        let disconnected = self.client.is_none().then(|| {
            let notice = match &self.disconnected {
                Some(reason) => format!(
                    "No connection to the daemon: {reason}. Press a key or click here to try again."
                ),
                None => "Connecting to the daemon again…".to_owned(),
            };
            div()
                .id("disconnected")
                .flex_shrink_0()
                .px(px(20.))
                .py(px(6.))
                .bg(colors.wash)
                .border_b_1()
                .border_color(colors.wash_line)
                .text_color(colors.gold_text)
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.reconnect(window, cx);
                }))
                .child(SharedString::from(notice))
        });
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.tab_bar(main_width, look, window, cx))
            // Under the tabs, which stay on their marble.
            .children(disconnected)
            .children(self.company_shown(look, cx))
            .children(self.together_shown(look, cx))
            .children(self.update_shown(look, cx))
            .children(self.question_gone(look, cx))
            .children(self.handed_over(look, cx))
            .children(self.proposed(look, window.viewport_size().height, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .on_drag_move(cx.listener(
                        |this, event: &DragMoveEvent<SideEdge>, window, cx| {
                            this.drag_side_edge(event, cx);
                            cx.set_active_drag_cursor_style(CursorStyle::ResizeColumn, window);
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.shown(look, window, cx)),
                    )
                    .children(self.side_beside(look, window, cx)),
            );
        // Under the terminal, as wide as it.
        let main = main.children(self.usage_bar(look));

        // One stone behind the list and the tabs.
        let room = to_the_last_pixel(window.viewport_size(), window.scale_factor());
        let stone = marble(
            self.list_surface.clone(),
            self.stone,
            LIST,
            look.theme,
            vec![
                Bounds::new(point(px(0.), px(0.)), size(list_width, room.height)),
                Bounds::new(
                    point(list_width, px(0.)),
                    size((room.width - list_width).max(px(0.)), look.tabs_height()),
                ),
            ],
        );

        // Over everything else.
        let asked = if let Some(said) = &self.said {
            Some(match said {
                Said::Together(picks) => self.together_dialog(picks, look, cx),
                said => self.said_dialog(said, look, cx),
            })
        } else if let Some(prompt) = &self.prompt {
            Some(self.task_dialog(prompt, look, cx))
        } else if let Some(prompt) = &self.naming {
            Some(self.worktree_dialog(prompt, look, cx))
        } else {
            let renaming = self.renaming.as_ref();
            renaming.map(|prompt| self.rename_dialog(prompt, look, cx))
        };
        let asked = asked.map(|content| self.dialog(content, look, cx));
        let menu = self.open_menu_box(look, cx);
        let overview = self.overview_box(look, window, cx);
        if self.turns.get() {
            self.keep_turning(cx);
        }
        self.note_how_it_is(window, cx);

        div()
            .relative()
            .w(room.width)
            .h(room.height)
            .flex()
            .bg(colors.background)
            .text_color(colors.text)
            .text_size(TEXT_SIZE)
            .line_height(relative(1.3))
            .font_family(TEXT_FONT)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ListEdge>, window, cx| {
                    let at = event.event.position.x - event.bounds.left();
                    this.panel.drag(at, window.viewport_size().width);
                    this.resizing = true;
                    cx.set_active_drag_cursor_style(CursorStyle::ResizeColumn, window);
                    cx.notify();
                }),
            )
            .child(stone)
            .child(list)
            .child(main)
            .child(self.list_edge(list_width, look, cx))
            .children(overview)
            .children(asked)
            .children(menu)
            .children(self.window_edges(look))
    }
}

/// Words in two voices, said besides others.
pub(super) fn small_said(said: Voices) -> Div {
    div().text_size(SMALL_TEXT_SIZE).child(said)
}
