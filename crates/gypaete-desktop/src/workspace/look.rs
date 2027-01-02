//! How the window is drawn: what every part of it is drawn with, the pieces
//! they share, and how the list, the tabs over their terminals and what is
//! asked over all of it are put together. Each part is drawn in the module
//! of its subject.
//!
//! Here is where things are, and how they give way when the window is small.

use gpui::{
    AnyView, App, Bounds, ClickEvent, Context, CursorStyle, Div, DragMoveEvent, ElementId,
    FontWeight, Hsla, MouseDownEvent, Pixels, Point, SharedString, Stateful, Window, canvas, div,
    point, prelude::*, relative, size,
};
use gypaete_client::SessionInfo;

use super::beside::SideEdge;
use super::bones::GROUND;
use super::frame::{Around, to_the_last_pixel};
use super::tabs::TAB_WIDTH;
use super::{ListEdge, ROUND, Said, TURN, Workspace};
use crate::gaze::Gaze;
use crate::marble::{LIST, marble};
use crate::marks::{self, MARK};
use crate::places::Place;
use crate::settings;
use crate::status::{self, Mark};
use crate::theme::{self, Colors, TEXT_FONT, Theme, Words};
use crate::voices::Voices;
use crate::zoom::{self, Px, px};

pub(super) const TEXT_SIZE: Px = Px(15.);
/// What a session says of itself, under its name.
pub(super) const SMALL_TEXT_SIZE: Px = Px(13.);
pub(super) const HEADING_SIZE: Px = Px(16.);
pub(super) const TITLE_SIZE: Px = Px(21.);
/// The title of what goes together on a page that has its own title.
pub(super) const SECTION_TITLE_SIZE: Px = Px(19.);

/// What the place of what is in no repository is called.
pub(super) const TERMINALS: &str = "Terminals";
/// The page of all projects, above them in the list.
pub(super) const ALL_PROJECTS: &str = "All projects";
/// What leads to the changes of a worktree that is ready, and to the last
/// words of its agent.
pub(super) const REVIEW: &str = "Review";
/// What merges it once they were seen.
pub(super) const MERGE: &str = "Merge";
/// What is said in its place while a second agent reads the change (ADR
/// 0064), and once the user agreed to merge it when that ends well.
pub(super) const BEING_REVIEWED: &str = "Being reviewed";
pub(super) const MERGES_ONCE_REVIEWED: &str = "Will merge";

/// The height of what is above the list and above the terminal: their lower
/// edges are one line.
pub(super) const HEADER_HEIGHT: Px = Px(54.);
/// A window that is less high than this keeps its room for the list and the
/// terminal: its name is not above the list, and the tabs are less high.
const COMPACT_HEIGHT: Px = Px(360.);
const COMPACT_TABS_HEIGHT: Px = Px(32.);
/// How high a `+` is.
pub(super) const PLUS: Px = Px(20.);
/// How wide what is between two terminals is for the pointer, and between
/// the list and them. What is drawn is one line.
pub(super) const DIVIDER_WIDTH: Px = Px(7.);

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
    /// How far round a card its light is, from 0 to 1.
    pub(super) round: f32,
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
    /// Where it is from the corner of what is dragged, which stays as far
    /// from the pointer as it was taken.
    aside: Point<Pixels>,
}

/// Where the pointer is on the name that follows it, at most: near its start,
/// however short it is.
const HELD_BY: Point<Px> = point(Px(20.), Px(15.));

impl Dragged {
    /// What was taken at `held` from its corner, by its name: however wide it
    /// is, the name is under the pointer.
    pub(super) fn new(label: SharedString, colors: Colors, held: Point<Pixels>) -> Self {
        let by = HELD_BY.map(Px::on_screen);
        let aside = held - point(held.x.min(by.x), held.y.min(by.y));
        Self {
            label,
            colors,
            aside,
        }
    }

    /// The same, `away` from the pointer.
    pub(super) fn away(mut self, held: Point<Pixels>, away: Point<Px>) -> Self {
        self.aside = held + away.map(Px::on_screen);
        self
    }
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
    /// For a part of the window that draws itself. `turn` is how far what
    /// turns is, from 0 to 1.
    pub(super) fn of(window: &Window, turn: f32, cx: &App) -> Self {
        let theme = theme::current(cx);
        let settings = settings::current(cx);
        Self {
            theme,
            colors: theme.colors(),
            compact: window.viewport_size().height < COMPACT_HEIGHT,
            folded: false,
            around: Around::of(window, settings.frame, cx),
            moves: settings.animations,
            turn,
            round: 0.,
        }
    }

    /// How high what is above the terminal is.
    pub(super) fn tabs_height(self) -> Pixels {
        if self.compact {
            COMPACT_TABS_HEIGHT.on_screen()
        } else {
            HEADER_HEIGHT.on_screen()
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

/// The arrow beside a "+", that opens the menu of the same on another
/// computer.
pub(super) fn arrow(id: impl Into<ElementId>, tip: String, look: Look) -> Stateful<Div> {
    let (ground, sign) = under_the_pointer(false, &look.colors);
    div()
        .id(id)
        .flex_shrink_0()
        .h(PLUS)
        .w(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .font_family(TEXT_FONT)
        .text_size(px(11.))
        .text_color(look.colors.dim_on_stone)
        .cursor_pointer()
        .hover(move |style| style.bg(ground).text_color(sign))
        .tooltip(Tip::ours(tip, look))
        .child("▾")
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
        self.sized_mark(MARK.on_screen(), mark, color, look)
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
}

impl Workspace {
    /// The colors and the room there is, for the window as it is now.
    pub(super) fn look(&self, window: &Window, cx: &App) -> Look {
        let animations = settings::current(cx).animations;
        let part_of = |round| {
            if animations {
                self.part_of(round, cx)
            } else {
                0.
            }
        };
        Look {
            folded: self.panel.is_folded(),
            round: part_of(ROUND),
            ..Look::of(window, part_of(TURN), cx)
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.clear();
        self.turns.set(false);
        zoom::apply(window, cx);
        self.panel.give_way(window.viewport_size().width);
        self.note_what_is_read(window);
        self.say_what_is_looked_at(window);
        self.note_what_is_reviewed(window, cx);
        self.be_seen_on_the_page(window, cx);
        self.try_groups(cx);
        self.watch_the_microphone(window, cx);
        self.look_at_folds();
        if let Some(project) = self.project_shown().map(str::to_owned) {
            self.ask_what_is_done(&project);
        }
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
        self.attend_main_agent(look, window, cx);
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
            // What sessions closed since proposed: the others are in the
            // terminal of their agent.
            .children(self.proposed_here(look, window.viewport_size().height, cx))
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
                    .children(self.side_beside(look, cx)),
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
        let said = self.said.as_ref();
        // What leaves the keys alone leaves its place to what takes them.
        let said = said.filter(|_| self.prompt.is_none() || !self.leaves_the_keys());
        let asked = if let Some(said) = said {
            Some(match said {
                Said::Together(picks) => self.together_dialog(picks, look, cx),
                Said::Clearing(clearing) => self.clearing_dialog(clearing, look, cx),
                Said::Several(several) => self.several_dialog(several, look, cx),
                said => self.said_dialog(said, look, cx),
            })
        } else if let Some(prompt) = &self.prompt {
            Some(self.task_dialog(prompt, look, cx))
        } else if let Some(prompt) = &self.naming {
            Some(self.worktree_dialog(prompt, room.height, look, window, cx))
        } else if let Some(asked) = self.taking_up_dialog(look, cx) {
            Some(asked)
        } else {
            let renaming = self.renaming.as_ref();
            renaming.map(|prompt| self.rename_dialog(prompt, look, cx))
        };
        let asked = asked.map(|content| self.dialog(content, look, cx));
        let menu = self.open_menu_box(look, window, cx);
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
            .capture_key_up(cx.listener(Self::on_key_up))
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| {
                this.note_an_act();
            }))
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
            .child(
                canvas(
                    |_, _, _| {},
                    |_, (), window, _| zoom::listen_to_the_wheel(window),
                )
                .absolute(),
            )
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
