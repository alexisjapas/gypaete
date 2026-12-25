//! How the window is drawn: the list on marble, the tabs of the place that
//! is shown over their terminals, and what is asked over all of it.
//!
//! What a click does is in the parent module. Here is where things are,
//! and how they give way when the window is small.

use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, CursorStyle, Div, DragMoveEvent,
    ElementId, FontWeight, Hsla, Pixels, Point, SharedString, Stateful, Window, div, img, point,
    prelude::*, px, relative, size,
};
use gypaete_client::SessionInfo;

use super::beside::SideEdge;
use super::bones::GROUND;
use super::frame::{Around, to_the_last_pixel};
use super::tabs::TAB_WIDTH;
use super::{ListEdge, Said, Selection, Workspace};
use crate::drawn::Named as _;
use crate::gaze::Gaze;
use crate::marble::{LIST, PAGE, marble};
use crate::marks::{self, Eye, LARGE_EYE, MARK};
use crate::menu::{self, Action, Runs};
use crate::places::{self, Place};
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
/// What is being made is said in the place of its terminal from here on:
/// most of the time it is there before.
const LONG_START: Duration = Duration::from_millis(400);

/// What the place of what is in no repository is called.
pub(super) const TERMINALS: &str = "Terminals";
/// What leads to the changes of a worktree that is ready, and to the last
/// words of its agent.
pub(super) const REVIEW: &str = "Review";
/// What merges it once they were seen.
pub(super) const MERGE: &str = "Merge";

/// The height of what is above the list and above the terminal: their lower
/// edges are one line.
pub(super) const HEADER_HEIGHT: Pixels = px(54.);
/// A window that is less high than this keeps its room for the list and the
/// terminal: its name is not above the list, and the tabs are less high.
const COMPACT_HEIGHT: Pixels = px(360.);
const COMPACT_TABS_HEIGHT: Pixels = px(32.);
/// How high a `+` is.
pub(super) const PLUS: Pixels = px(20.);
/// How wide what is between two terminals is for the pointer, and between
/// the list and them. What is drawn is one line.
pub(super) const DIVIDER_WIDTH: Pixels = px(7.);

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

    pub(super) fn sized_mark(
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
