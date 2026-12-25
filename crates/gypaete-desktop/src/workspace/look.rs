//! How the window is drawn: the list on marble, the tabs of the place that
//! is shown over their terminals, and what is asked over all of it.
//!
//! What a click does is in the parent module. Here is where things are,
//! and how they give way when the window is small.

use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, CursorStyle, Div, DragMoveEvent,
    ElementId, EmptyView, Entity, FontWeight, Hsla, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Stateful, Window, anchored, deferred, div, font, img, point, prelude::*, px,
    relative, size,
};
use gypaete_client::{AgentInfo, Comparison, SessionId, SessionInfo, Status, WorktreeInfo};

use super::beside::{Side, SideEdge};
use super::bones::GROUND;
use super::frame::{Around, to_the_last_pixel};
use super::order;
use super::questions::left_open;
use super::remotes;
use super::together::{self, Thread};
use super::{
    Compared, DaemonBuild, Divider, DraggedTab, End, ListEdge, Said, Selection, Workspace,
};
use crate::drawn::Named as _;
use crate::gaze::Gaze;
use crate::marble::{LIST, PAGE, marble};
use crate::marks::{self, EDGE, Eye, LARGE_EYE, MARK, SMALL_EYE, WORDMARK};
use crate::menu::{self, Action, Runs};
use crate::places::{self, Line, Place, Row, Stack};
use crate::settings::{self, Frame};
use crate::spine;
use crate::split::{Axis, Layout, Zone};
use crate::status::{self, Mark};
use crate::task_prompt::{self, Named, RenamePrompt, TaskPrompt, Unfinished, WorktreePrompt};
use crate::terminal_view::TerminalView;
use crate::theme::{self, Colors, PAGE_TITLE_SIZE, TEXT_FONT, TITLE_FONT, Theme, Words};
use crate::voices::Voices;

const TEXT_SIZE: Pixels = px(15.);
/// What a session says of itself, under its name.
const SMALL_TEXT_SIZE: Pixels = px(13.);
const HEADING_SIZE: Pixels = px(16.);
const TITLE_SIZE: Pixels = px(21.);
/// The title of what goes together on a page that has its own title.
const SECTION_TITLE_SIZE: Pixels = px(19.);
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
const REVIEW: &str = "Review";
/// What merges it once they were seen.
const MERGE: &str = "Merge";

/// The height of what is above the list and above the terminal: their lower
/// edges are one line.
const HEADER_HEIGHT: Pixels = px(54.);
/// How far the eye is from the side of the window: in the middle of a folded
/// list.
const EYE_LEFT: Pixels = px(22.);
/// A window that is less high than this keeps its room for the list and the
/// terminal: its name is not above the list, and the tabs are less high.
const COMPACT_HEIGHT: Pixels = px(360.);
const COMPACT_TABS_HEIGHT: Pixels = px(32.);
/// Tabs that have less room than this next to the list keep it for
/// themselves: what the list says already is not said again above them.
const NARROW_TABS: Pixels = px(480.);
/// The cells of a folded list are squares: the one of the main working tree
/// of a repository, and under it those of its worktrees, in rows of
/// [`places::ACROSS`]. What is between two of them is the gap.
const SMALL_SIDE: f32 = 22.;
const GAP: f32 = 2.;
/// The main working tree is as wide as a row of worktrees with the gaps
/// between them, so that their edges are its own.
const SIDE: f32 = SMALL_SIDE * places::ACROSS as f32 + GAP * (places::ACROSS - 1) as f32;
const CELL: Pixels = px(SIDE);
const SMALL_CELL: Pixels = px(SMALL_SIDE);
/// What is between two cells, and what is around those of a repository
/// and around its name.
pub(super) const CELL_GAP: Pixels = px(GAP);
/// The mark of a worktree there, and the one of the main working tree, which
/// is as much larger as its cell is.
const SMALL_MARK_SIDE: f32 = 14.;
pub(super) const SMALL_MARK: Pixels = px(SMALL_MARK_SIDE);
const MAIN_MARK: Pixels = px(SMALL_MARK_SIDE * SIDE / SMALL_SIDE);
const AROUND_CELLS: Pixels = px(7.);
const AROUND_SPINE: Pixels = px(4.);
/// How high a `+` is.
const PLUS: Pixels = px(20.);
/// What is under a folded list: how high the buttons of the settings and of
/// the theme are together, with the room around their signs, and what is
/// between two buttons.
const FOLDED_BUTTONS: Pixels = px(24. + 26.);
const FOLDED_FOOTER_GAP: Pixels = px(6.);
/// How wide what is between two terminals is for the pointer, and between
/// the list and them. What is drawn is one line.
pub(super) const DIVIDER_WIDTH: Pixels = px(7.);
/// The widest a tab gets: the title a program sets can be long.
const TAB_WIDTH: Pixels = px(210.);
const TAB_RADIUS: Pixels = px(6.);
/// What the list has besides its words: the line between it and the
/// terminal, and what is lost by rounding.
const AROUND_WORDS: Pixels = px(3.);
/// As wide as what is asked can be.
const DIALOG_WIDTH: Pixels = px(460.);
/// How many characters of what is typed for a task fit there.
const PROMPT_CHARACTERS: usize = 44;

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
    turn: f32,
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

/// What the terminals that share the screen are drawn from.
#[derive(Clone, Copy)]
struct Panes<'a> {
    /// The tab that is being started, in the place of the one that has the
    /// keys.
    starting: Option<&'a Entity<TerminalView>>,
    /// The tab that has the keys.
    focused: Option<&'a SessionId>,
}

/// What the window asks, or says, once it is put in words.
struct Question {
    title: String,
    /// What matters most to answer, before the rest.
    first: Option<String>,
    text: String,
    /// What is done if the user agrees. Nothing for what is only said.
    agree: Option<&'static str>,
    /// Whether it closes or removes something: its button is red, as it is
    /// in the menu.
    takes_away: bool,
    refuse: &'static str,
    tick: Option<Tick>,
}

impl Question {
    /// Says too that what an agent said last goes away unread.
    fn with_words_to_read(mut self) -> Self {
        let first = self.first.get_or_insert_default();
        if !first.is_empty() {
            first.push(' ');
        }
        first.push_str("You have not read what its agent said last.");
        self
    }

    /// Says too that `base`, which moved on since the worktree was ready, is
    /// tested with it before it moves (ADR 0057).
    fn tested_with_main(mut self, base: &str) -> Self {
        let base = if base.is_empty() { "main" } else { base };
        self.text = format!(
            "{base} moved on since, without a conflict: the two are tested together first, and \
             {base} only moves if the tests pass. {}",
            self.text
        );
        // The same words as for several at once.
        self.agree = Some("Check and merge");
        self
    }
}

/// A box of what the window asks.
struct Tick {
    /// What it is ticked for.
    words: String,
    ticked: bool,
    /// Without it the user cannot agree. Otherwise it is a choice.
    needed: bool,
}

impl Look {
    /// How high what is above the terminal is.
    fn tabs_height(self) -> Pixels {
        if self.compact {
            COMPACT_TABS_HEIGHT
        } else {
            HEADER_HEIGHT
        }
    }

    /// The room above and under the lines of the list.
    fn around_the_list(self) -> (Pixels, Pixels) {
        (if self.compact { px(6.) } else { px(2.) }, px(8.))
    }

    /// The room above and under what is under the list.
    fn around_the_footer(self) -> Pixels {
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

/// Whether the work of a worktree is merged. The branch of the main working
/// tree is called by its name, which need not be `main`.
fn compared_in_words(comparison: &Comparison) -> String {
    let Comparison {
        branch,
        base,
        ahead,
    } = comparison;
    let base = if base.is_empty() {
        "the main working tree"
    } else {
        base
    };
    let commits = match ahead {
        1 => "1 commit".to_owned(),
        _ => format!("{ahead} commits"),
    };
    match (branch.is_empty(), ahead) {
        (false, 0) => format!("Everything committed on {branch} is in {base}."),
        (false, _) => format!("{branch} has {commits} that {base} does not have."),
        (true, 0) => format!("It is on no branch. Everything committed there is in {base}."),
        (true, _) => format!(
            "It is on no branch, and has {commits} that {base} does not have: what no \
             branch has would be lost."
        ),
    }
}

/// So many tabs, in words.
fn tabs_in_words(count: usize, state: &str) -> String {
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

/// The box of a menu. A click elsewhere closes it.
pub(super) fn menu_box(look: Look, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let colors = look.colors;
    div()
        .id("menu")
        .occlude()
        .flex()
        .flex_col()
        .p(px(4.))
        .bg(colors.raised)
        .border_1()
        .border_color(colors.line)
        .rounded(px(8.))
        .shadow_lg()
        .ours()
        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
            this.menu = None;
            this.show_selection(window, cx);
            // The terminal keeps the focus it was just given, even
            // when the click is on nothing.
            window.prevent_default();
        }))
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
fn face(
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

/// Settings that go together: a title, what there is to know of them all,
/// and a box where each is a line.
fn settings_group(
    title: &'static str,
    about: Option<&'static str>,
    lines: Vec<AnyElement>,
    look: Look,
) -> Div {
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
        .gap(px(6.))
        .child(
            div()
                .font_family(TITLE_FONT)
                .text_size(SECTION_TITLE_SIZE)
                .child(title),
        )
        .children(about.map(|about| small(about).text_color(colors.dim)))
        .child(
            div()
                .mt(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.raised)
                .children(lines),
        )
}

/// A line of the settings: what it is called and, under it, what it does.
/// What chooses comes after, at the end of the line, or under the words when
/// both do not fit.
fn setting(name: impl Into<SharedString>, does: impl Into<Voices>, look: Look) -> Div {
    let does = does.into();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(6.))
        .px(px(14.))
        .py(px(9.))
        .child(
            div()
                .flex_grow(1.)
                .flex_basis(px(150.))
                .min_w_0()
                .child(div().ours().child(name.into()))
                .when(!does.is_empty(), |words| {
                    words.child(small_said(does).text_color(look.colors.dim))
                }),
        )
}

/// What chooses, at the end of a line of the settings.
fn chooses() -> Div {
    div()
        .flex_shrink_0()
        .ml_auto()
        .flex()
        .items_center()
        .gap(px(8.))
}

/// A line of the settings that a click anywhere on it ticks.
fn ticked_by_a_click(line: Div, look: Look) -> Div {
    line.cursor_pointer()
        .hover(move |style| style.text_color(look.colors.title_on_stone))
}

/// The color of the name of a repository in a folded list: the one that has
/// the place that is shown stands out.
fn spine_color(holds_shown: bool, colors: &Colors) -> Hsla {
    if holds_shown {
        colors.title_on_stone
    } else {
        colors.dim_on_stone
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
fn plus(id: impl Into<ElementId>, selected: bool, tip: String, look: Look) -> Stateful<Div> {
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

/// What the line of a worktree that git does not have any more says: that,
/// then what its agent said last, as the badge of the place has it.
fn removed_in_words(badge: Option<&str>) -> Voices {
    let word = End::Removed.word();
    match badge.and_then(|badge| badge.split_once(" · ")) {
        Some((_, detail)) => Voices::ours(word).then_theirs(detail),
        None => Voices::ours(word),
    }
}

/// What is asked before a worktree that came to its end goes. `base` is
/// what the main working tree has checked out, `commits` how many are to be
/// merged into it, `tabs` how many go with the worktree, and `terminals` how
/// many of them run something that is no agent. `branch` is the one that can
/// go too, with whether it does.
fn end_question(
    end: End,
    place: &str,
    base: &str,
    commits: u64,
    tabs: usize,
    terminals: usize,
    branch: Option<(&str, bool)>,
) -> Question {
    let base = if base.is_empty() {
        "the main working tree"
    } else {
        base
    };
    let closes = match tabs {
        0 => "",
        1 => "Its tab closes. ",
        _ => "Its tabs close. ",
    };
    let ends = match terminals {
        0 => "",
        1 => "What runs in its terminal is ended. ",
        _ => "What runs in its terminals is ended. ",
    };
    let (title, first, text, agree) = match end {
        End::Ready => (
            "Well done!",
            format!(
                "{place} is ready: {} to merge into {base}.",
                status::commits_in_words(commits)
            ),
            format!("Nothing is pushed. Once it is merged, its folder is removed. {closes}{ends}"),
            "Merge and remove",
        ),
        End::Merged => (
            "Well done!",
            format!("{place} is finished: everything committed there is in {base}."),
            format!("Its folder is removed. {closes}{ends}"),
            "Remove worktree",
        ),
        End::Removed => (
            "Already removed",
            if tabs == 1 {
                format!("Git does not have {place} any more: only its tab is left.")
            } else {
                format!("Git does not have {place} any more: only its tabs are left.")
            },
            format!("{closes}{ends}Nothing else is touched."),
            if tabs == 1 {
                "Close its tab"
            } else {
                "Close its tabs"
            },
        ),
    };
    Question {
        title: title.to_owned(),
        first: Some(first),
        text: text.trim_end().to_owned(),
        agree: Some(agree),
        takes_away: end != End::Ready,
        refuse: match end {
            End::Ready => "Not yet",
            End::Merged => "Keep it",
            End::Removed if tabs == 1 => "Keep it",
            End::Removed => "Keep them",
        },
        tick: branch.map(|(branch, ticked)| Tick {
            words: format!("Delete the branch {branch} too"),
            ticked,
            needed: false,
        }),
    }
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
fn can_be_dragged(line: &Line) -> bool {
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
fn focus_mark(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(2.))
        .bg(color)
}

/// The room on both sides of what is written on a tab.
fn beside_name(narrow: bool) -> Pixels {
    px(if narrow { 5. } else { 11. })
}

/// What is drawn of a tab: a card on the stone, as a place is in the list.
pub(super) fn tab_face(ground: &Ground, narrow: bool, look: Look) -> Div {
    div()
        .h(if look.compact { px(26.) } else { px(34.) })
        .min_w_0()
        .overflow_hidden()
        .px(beside_name(narrow))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(TAB_RADIUS)
        .border_1()
        .border_color(ground.border)
        .when_some(ground.background, |face, color| face.bg(color))
        .text_color(ground.text)
}

/// What a tab is called. It is as wide as when it is bold whether it is or
/// not: the tabs beside it do not move when another one is shown.
pub(super) fn tab_label(label: Voices, bold: bool) -> Div {
    let line = |weight| div().truncate().font_weight(weight).child(label.clone());
    div()
        .min_w_0()
        .child(line(FontWeight::BOLD).h(px(0.)))
        .child(line(if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        }))
}

/// Lays something over the part of a terminal a tab that is dropped there
/// would have.
fn part_of(zone: Zone, over: Div) -> Div {
    let over = over.absolute();
    let half = relative(0.5);
    match zone {
        Zone::Left => over.left_0().top_0().h_full().w(half),
        Zone::Right => over.right_0().top_0().h_full().w(half),
        Zone::Above => over.left_0().top_0().w_full().h(half),
        Zone::Below => over.left_0().bottom_0().w_full().h(half),
        Zone::Middle => over.left_0().top_0().size_full(),
    }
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
fn name_of_line(place: &Place, worktree: Option<&WorktreeInfo>) -> String {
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
fn name_of_part(place: &Place) -> String {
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

    /// What a place that came to its end offers: to read what its agent
    /// said last and, once that was read, to do away with it. `selected` is
    /// whether it is on the line that is shown, `part` what the tests call it.
    fn end_button(
        &self,
        id: impl Into<ElementId>,
        part: String,
        place: &Place,
        selected: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let end = self.end_of(place)?;
        // What is being merged goes by itself, and nothing else is merged
        // meanwhile.
        if self.is_being_merged(place) {
            return None;
        }
        let waits = self.is_merging(&place.repository);
        // In words while there is something to go through first, and a bin
        // where nothing is left but to throw away.
        let words = if self.to_review(place) {
            Some((
                REVIEW,
                "Send or drop the comments on its changes, then merge",
            ))
        } else if self.to_read_first(place).is_some() {
            Some((REVIEW, "Read what the agent said last, then close its tabs"))
        } else if end == End::Ready && waits {
            return None;
        } else if end == End::Ready {
            Some((MERGE, "Ready: merge it and remove this worktree"))
        } else {
            None
        };
        let colors = look.colors;
        let color = if selected {
            colors.on_accent
        } else {
            colors.text
        };
        let ended = place.clone();
        let button = div()
            .id(id)
            .named(&self.drawn, || part)
            .relative()
            .flex_shrink_0()
            .h(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                // The line under the button is not what was clicked.
                cx.stop_propagation();
                this.ask_to_end(&ended, window, cx);
            }));
        Some(if let Some((words, tip)) = words {
            let (ground, written) = under_the_pointer(selected, &colors);
            button
                .px(px(7.))
                .border_1()
                // That of the words: it is seen on the line that is shown too.
                .border_color(color)
                .text_color(color)
                .hover(move |style| style.bg(ground).text_color(written))
                .tooltip(Tip::of(tip.to_owned(), look))
                .child(small(words).ours())
        } else {
            let tip = match end {
                End::Ready | End::Merged => "Merged: remove this worktree",
                End::Removed => "Removed: close its tabs",
            };
            let ground = if selected {
                under_the_pointer(selected, &colors).0
            } else {
                touched(&colors)
            };
            button
                .w(px(20.))
                .hover(move |style| style.bg(ground))
                .tooltip(Tip::of(tip.to_owned(), look))
                .child(marks::bin(color))
        })
    }

    /// What the line of a place says under its name.
    fn words_of_place(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Voices> {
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
        if let Some(words) = self.in_the_way_on_the_line(place, tabs) {
            return Some(words);
        }
        let readiness = self
            .worktree(place)
            .and_then(|known| known.readiness.as_ref());
        status::of_line(tabs, readiness).map(|badge| badge.text)
    }

    /// The mark of a place. A question that is open there comes first: what
    /// is ready stays so meanwhile. One that came to its end has that of what
    /// is done, whatever its tabs are.
    fn mark_of(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Mark> {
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
    fn mark_of_tab(&self, tab: &SessionInfo) -> Mark {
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
    fn repository_at<'a>(&'a self, row: &'a Row) -> Option<&'a str> {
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
    fn worktree_at(&self, row: &Row) -> Option<Place> {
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
    fn last_worktree_of(&self, repository: &str) -> Option<Place> {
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

    /// How high the lines of a folded list can be together without it being
    /// scrolled: what the window has besides the eye and the buttons.
    fn room_when_folded(&self, look: Look, window: &Window) -> Pixels {
        let mut footer =
            look.around_the_footer() * 2. + PLUS + FOLDED_BUTTONS + FOLDED_FOOTER_GAP * 2.;
        if self.daemon != DaemonBuild::Same {
            // What is said of it is a line of words.
            footer += TEXT_SIZE * 1.3 + FOLDED_FOOTER_GAP;
        }
        let (above, under) = look.around_the_list();
        window.viewport_size().height - HEADER_HEIGHT - above - under - GROUND - footer
    }

    /// The list when it is folded: for each repository its name, written
    /// from bottom to top, and beside it the marks of its working trees.
    /// The rest of what they are called is under the pointer.
    ///
    /// The repository of the place that is shown has the room its worktrees
    /// need, and the others share the rest.
    fn folded_list(
        &self,
        rows: Vec<Row>,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The lines of each repository together.
        let mut groups: Vec<(String, bool, Vec<Line>)> = Vec::new();
        for row in rows {
            match row {
                Row::Terminals => {
                    let line = Line {
                        place: Place::default(),
                        listed: None,
                        last: true,
                        merge: None,
                    };
                    groups.push((TERMINALS.to_owned(), false, vec![line]));
                }
                Row::Separator => {}
                Row::Repository { name, listed } => groups.push((name, listed, Vec::new())),
                Row::Worktree(line) => {
                    if let Some((_, _, lines)) = groups.last_mut() {
                        lines.push(line);
                    }
                }
            }
        }
        // The worktrees that matter most when there is no room for all.
        let stacks: Vec<Stack> = groups
            .iter()
            .map(|(_, _, lines)| Stack {
                ranks: lines.iter().map(|line| self.rank_of(&line.place)).collect(),
                // What is in no repository has one line.
                open: lines.iter().any(|line| line.place == self.place),
            })
            .collect();
        // What is around each is as it is laid out below.
        let spines: Vec<Pixels> = groups
            .iter()
            .zip(&stacks)
            .map(|((name, ..), stack)| self.spine_length(name, stack.open, look))
            .collect();
        let height = |at: usize, lines: usize| {
            let rows = lines.saturating_sub(1).div_ceil(places::ACROSS);
            let cells = CELL + (SMALL_CELL + CELL_GAP) * rows as f32;
            let border = if at > 0 { px(1.) } else { px(0.) };
            spines[at].max(cells) + AROUND_CELLS * 2. + border
        };
        let room = self.room_when_folded(look, window);
        let shared = places::share_the_room(&stacks, room, height);

        let mut drawn = Vec::new();
        let mut cells = 0;
        for (index, ((name, listed, lines), shown)) in groups.into_iter().zip(shared).enumerate() {
            let first = lines.first().map(|line| line.place.clone());
            let holds_shown = stacks[index].open;
            let mut main = None;
            let mut attached = Vec::new();
            for line in shown.iter().filter_map(|at| lines.get(*at)) {
                let onto = self.worktree_at(&if line.place.is_loose() {
                    Row::Terminals
                } else {
                    Row::Worktree(line.clone())
                });
                let cell = self.place_cell(cells, line, look, cx);
                let cell = div().relative().flex_shrink_0().child(cell);
                let cell = self.gives_its_place_among(cell, onto, cx);
                if line.place.is_attached() {
                    let shown = self.landing_beside(&line.place, true, look);
                    attached.push(cell.children(shown).into_any_element());
                } else {
                    main = Some(cell.into_any_element());
                }
                cells += 1;
            }
            if shown.len() < lines.len() {
                let hidden: Vec<&Line> = lines
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| !shown.contains(at))
                    .map(|(_, line)| line)
                    .collect();
                let onto = self.last_worktree_of(&name);
                let more = self.more_places(index, &hidden, look, cx);
                let more = div().relative().flex_shrink_0().child(more);
                // They are after what is seen, and so is the end.
                let shown = onto
                    .as_ref()
                    .filter(|last| hidden.iter().any(|line| line.place == **last))
                    .and_then(|last| self.landing_beside(last, true, look));
                attached.push(
                    self.gives_its_place_among(more, onto, cx)
                        .children(shown)
                        .into_any_element(),
                );
            }
            let marks = div()
                .w(CELL)
                .flex()
                .flex_col()
                .items_center()
                .gap(CELL_GAP)
                .children(main)
                .children((!attached.is_empty()).then(|| {
                    let rows = div().w_full().flex().flex_wrap().gap(CELL_GAP);
                    rows.children(attached)
                }));
            let loose = first.as_ref().is_some_and(Place::is_loose);
            let spine = self.spine(index, &name, listed, loose, holds_shown, look);
            let spine = spine.when_some(first, |spine, first| {
                spine.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.visit(first.clone(), window, cx);
                }))
            });
            let spine = if listed {
                let missing = self.is_missing(&Place::new(&name, ""));
                let actions = menu::of_repository(&name, missing, &self.agents);
                order::dragged_by(spine, Place::new(&name, ""), &name, look).on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(event.position, actions.clone(), window, cx);
                    }),
                )
            } else {
                spine
            };
            let row = if loose {
                Row::Terminals
            } else {
                Row::Repository { name, listed }
            };
            let group = div()
                .flex_shrink_0()
                .mx(px(4.))
                .py(AROUND_CELLS)
                .flex()
                // The name is in the middle of its marks, or they are in
                // the middle of it.
                .items_center()
                .justify_between()
                .when(index > 0, |group| {
                    group.border_t_1().border_color(look.colors.line_on_stone)
                })
                .child(spine)
                .child(marks);
            let ends = (!loose, !loose);
            let onto = self.repository_at(&row);
            drawn.push(
                self.gives_its_place(group, onto, ends, look, cx)
                    .into_any_element(),
            );
        }
        drawn
    }

    /// The room a folded list was given its lines for, and the one it has.
    #[cfg(test)]
    pub(crate) fn rooms_when_folded(&self, window: &Window, cx: &App) -> (Pixels, Pixels) {
        let look = self.look(window, cx);
        let (above, under) = look.around_the_list();
        let drawn = self.bones.list().size.height - above - under - GROUND;
        (self.room_when_folded(look, window), drawn)
    }

    /// How high the name of a repository is there, with what is around it.
    fn spine_length(&self, name: &str, holds_shown: bool, look: Look) -> Pixels {
        let drawn = self.spines.of(name, spine_color(holds_shown, &look.colors));
        // Letters that are not written upwards have the height of a line.
        let length = drawn.map_or(SMALL_TEXT_SIZE * 1.3, |drawn| drawn.length);
        length + AROUND_SPINE * 2.
    }

    /// The name of a repository from bottom to top. One the font of titles
    /// cannot write has its first letters.
    fn spine(
        &self,
        index: usize,
        name: &str,
        listed: bool,
        loose: bool,
        holds_shown: bool,
        look: Look,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let color = spine_color(holds_shown, &colors);
        let spine = div()
            .id(("spine", index))
            .named(&self.drawn, || {
                if loose {
                    "spine".to_owned()
                } else {
                    format!("repository:{name}")
                }
            })
            .relative()
            .flex_shrink_0()
            .w(px(20.))
            .py(AROUND_SPINE)
            .flex()
            .items_start()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .hover(move |style| style.bg(touched(&colors)))
            .when(listed, |spine| {
                spine.tooltip(Tip::of(name.to_owned(), look))
            });
        match self.spines.of(name, color) {
            Some(drawn) => spine.child(
                img(drawn.image)
                    .flex_shrink_0()
                    .w(spine::WIDTH)
                    .h(drawn.length),
            ),
            None => spine.text_color(color).child(small(places::initials(name))),
        }
    }

    /// A place when the list is folded: its mark, with what it is called
    /// and what its tabs say under the pointer.
    fn place_cell(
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
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let mark = self.mark_of(place, &tabs);
        let selected = self.place == *place;
        let on = Ground::of(selected, mark == Some(Mark::Waiting), &colors);
        let noted = self.note_line(place, &name, None, mark);
        let label = name.clone();
        let mut tip = match self.words_of_place(place, &tabs) {
            Some(words) => format!("{name}: {words}"),
            None => name,
        };
        if let Some(distance) = remotes::on_the_line(worktree) {
            tip = format!("{tip} {distance}");
        }
        let actions = match worktree {
            Some(worktree) => menu::of_worktree(worktree, &self.agents),
            None => menu::to_start(place, &self.agents),
        };
        // A worktree is smaller than the working tree it is attached to.
        let (cell, side, corner) = if place.is_attached() {
            (SMALL_CELL, SMALL_MARK, px(5.))
        } else {
            (CELL, MAIN_MARK.round(), px(8.))
        };
        let to_show = place.clone();
        div()
            .id(("place", index))
            .named(&self.drawn, || name_of_part(place))
            .relative()
            .flex_shrink_0()
            .size(cell)
            .flex()
            .items_center()
            .justify_center()
            .rounded(corner)
            .border_1()
            // One that does not stand out is seen to be a button too.
            .border_color(match on.background {
                Some(_) => on.border,
                None => colors.line_on_stone,
            })
            .when_some(on.background, |cell, background| cell.bg(background))
            .cursor_pointer()
            .when(!selected, |cell| {
                cell.hover(move |style| style.border_color(colors.accent.opacity(0.45)))
            })
            .tooltip(Tip::of(tip, look))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.visit(to_show.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, actions.clone(), window, cx);
                }),
            )
            .child(self.mark_of_line(side, mark, selected, on.dim, look))
            .children(together::under_the_cell(line, &colors))
            .children(noted)
            .when(can_be_dragged(line), |cell| {
                order::dragged_by(cell, place.clone(), &label, look)
            })
    }

    /// How little a place of a folded list can be left out: those of 0 never
    /// are.
    fn rank_of(&self, place: &Place) -> u8 {
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let mark = self.mark_of(place, &tabs);
        if self.place == *place || mark == Some(Mark::Waiting) {
            return 0;
        }
        match mark {
            Some(Mark::Over | Mark::Done | Mark::Failed) => 1,
            Some(Mark::Working) => 2,
            Some(Mark::Stopped) => 4,
            Some(_) => 3,
            None => 5,
        }
    }

    /// How many places of a repository a folded list has no room for, which
    /// a click unfolds the list for.
    fn more_places(
        &self,
        index: usize,
        hidden: &[&Line],
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let noted: Vec<_> = hidden
            .iter()
            .filter_map(|line| self.note_line(&line.place, "", None, None))
            .collect();
        let names: Vec<String> = hidden
            .iter()
            .map(|line| {
                let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
                name_of_line(&line.place, worktree)
            })
            .collect();
        div()
            .id(("more-places", index))
            .named(&self.drawn, || "more-places".to_owned())
            .relative()
            .flex_shrink_0()
            .size(SMALL_CELL)
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .border_color(colors.line_on_stone)
            .text_size(px(11.))
            .line_height(relative(1.))
            .text_color(colors.dim_on_stone)
            .cursor_pointer()
            .hover(move |style| style.bg(touched(&colors)))
            .tooltip(Tip::of(names.join(", "), look))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_list(cx)))
            .child(SharedString::from(format!("+{}", hidden.len())))
            // One that is removed falls from here.
            .children(noted)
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

    /// Brings the tab that is shown into sight when another one is, or when
    /// the `room` of the tabs changes: they are left where the user scrolled
    /// them otherwise.
    fn follow_the_tab(&mut self, room: Pixels) {
        // The changes have the first tab, where there are any to show, and
        // the questions the next one.
        let sides = self.side_tabs();
        let before = sides.len();
        let whole = self.side().filter(|_| self.is_side_whole());
        let at = match &self.selection {
            _ if whole.is_some() => sides.iter().position(|side| Some(*side) == whole),
            // A worktree that is being made has no other tab.
            Selection::Starting(_, Some(_)) => Some(0),
            // The one that starts is the last.
            Selection::Starting(..) => Some(before + self.tabs().count()),
            _ => self.selected().and_then(|shown| {
                let at = self.tabs().position(|tab| tab.id == *shown)?;
                Some(before + at)
            }),
        };
        if self.tab_followed == (at, room) {
            return;
        }
        if let Some(at) = at {
            self.tabs_scroll.scroll_to_item(at);
        }
        self.tab_followed = (at, room);
    }

    /// What can be opened on the side from where the window is.
    fn side_tabs(&self) -> Vec<Side> {
        let changes = self.has_changes_tab().then_some(Side::Changes);
        let sheet = self.has_sheet_tab().then_some(Side::Sheet);
        let questions = self.question_behind().map(|_| Side::Questions);
        changes.into_iter().chain(sheet).chain(questions).collect()
    }

    /// What is above the terminal: where the tabs are, the tabs of that
    /// place, and what opens another. It is there before a session is, so
    /// that the terminal has its size from the start.
    fn tab_bar(
        &self,
        room: Pixels,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let narrow = room < NARROW_TABS;
        let making = match &self.selection {
            Selection::Starting(_, making) => making.as_deref(),
            _ => None,
        };
        let place = &self.place;
        // A worktree is told from the main working tree of its repository
        // by more than its name: nothing done there touches the main one.
        let (label, attached) = match making {
            Some(repository) => (format!("{repository} › new worktree"), true),
            None if place.is_loose() => (TERMINALS.to_owned(), false),
            None if narrow => (
                places::name(place, self.worktree(place)),
                place.is_attached(),
            ),
            None => (self.place_label(place), place.is_attached()),
        };
        let end = match making {
            Some(_) => None,
            None => self.end_of(place),
        };
        let end_button = end.and_then(|_| {
            let part = "end-of-shown".to_owned();
            self.end_button("end-of-shown", part, place, false, look, cx)
        });
        let heading = div()
            .map(|heading| {
                if narrow {
                    heading.min_w(px(90.))
                } else {
                    heading.flex_shrink_0()
                }
            })
            .max_w(relative(0.45))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(18.))
            .pr(px(16.))
            .child(
                self.moves_the_window(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(TITLE_FONT)
                        .text_size(if look.compact { HEADING_SIZE } else { px(19.) })
                        // Without the word, its color says that it is a
                        // worktree.
                        .when(narrow && attached, |name| {
                            name.text_color(colors.title_on_stone)
                        })
                        .child(SharedString::from(label)),
                    look,
                    cx,
                ),
            )
            .when(
                attached && !narrow && self.merge_at(place).is_none(),
                |heading| {
                    heading.child(
                        small(end.map_or("worktree", End::word))
                            .ours()
                            .flex_shrink_0()
                            .px(px(8.))
                            .rounded_full()
                            .border_1()
                            .border_color(colors.title_on_stone)
                            .text_color(colors.title_on_stone),
                    )
                },
            )
            .children(end_button);
        let selected = self.selected();
        // A worktree that is being made has no tab but the one that starts.
        let tabs: Vec<&SessionInfo> = match making {
            Some(_) => Vec::new(),
            None => self.tabs().collect(),
        };
        let panes = self.panes();
        let mut bar = div()
            .id("tabs")
            // A tab that is dragged and let go here was hardly moved: it is
            // what a click on it is.
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.open_session(dragged.0.clone(), window, cx);
            }))
            .flex_shrink_0()
            .h(look.tabs_height())
            .flex()
            .border_b_1()
            .border_color(colors.line_on_stone)
            .child(heading);
        // Too many for the room there is, they scroll: what is after them
        // stays in the window.
        let mut row = div()
            .id("tabs-row")
            .min_w_0()
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll)
            .children(
                self.side_tabs()
                    .into_iter()
                    .filter(|_| making.is_none())
                    .map(|side| self.side_tab(side, narrow, look, cx)),
            );
        let is_covered = self.is_side_whole();
        for (index, tab) in tabs.iter().enumerate() {
            let mark = self.mark_of_tab(tab);
            let to_open = tab.id.clone();
            let is_selected = !is_covered && selected == Some(&tab.id);
            let on_screen =
                is_selected || !is_covered && panes.iter().any(|pane| pane.id == tab.id);
            let actions = menu::of_tab(&tab.id, !panes.is_empty());
            // Its mark is the only one: that of the title says the same.
            let label = SharedString::from(status::label_without_sign(tab).to_owned());
            // The model the agent runs, for an old one to be seen: said of
            // the tab that is shown, after its name.
            let model = is_selected.then(|| status::model_name(tab)).flatten();
            let dragged = label.clone();
            let group = SharedString::from(format!("tab-{index}"));
            // What a place looks like in the list, a tab does here.
            let waiting = mark == Mark::Waiting;
            let mut ground = Ground::of(is_selected, waiting, &colors);
            // Its agent is told by its color: all of it when it is shown, in
            // the place of the purple, which would drown its edge; under its
            // name where nothing else has to be said there; and along its
            // edge always.
            let agent = colors.agent(status::agent(tab));
            let on = match agent {
                Some(agent) if is_selected => {
                    ground = Ground {
                        background: Some(agent.full),
                        border: agent.full,
                        text: agent.on_full,
                        dim: agent.on_full,
                    };
                    colors.on_full(&agent)
                }
                Some(agent) if ground.background.is_none() => {
                    ground.background = Some(agent.tint);
                    colors.on_tint()
                }
                _ => colors,
            };
            // What its edge takes, its name does not have.
            let aside = if agent.is_some() {
                EDGE - px(1.)
            } else {
                px(0.)
            };
            if on_screen && !(is_selected && agent.is_some()) {
                // Those that share the screen with the one that has the keys.
                ground.border = colors.accent;
            }
            row = row.child(
                div()
                    .id(("tab", index))
                    .named(&self.drawn, || format!("tab:{}", tab.id))
                    .group(group.clone())
                    // As high as the bar, around what is drawn: a tab is
                    // reached at the very top of the screen too.
                    .h_full()
                    // Its mark at least, with as much room on both sides.
                    .min_w(MARK + aside + px(if narrow { 16. } else { 28. }))
                    .max_w(TAB_WIDTH)
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_session(to_open.clone(), window, cx);
                    }))
                    // Onto a terminal, to share the screen with it.
                    .on_drag(DraggedTab(tab.id.clone()), move |_, _, _, cx| {
                        let label = dragged.clone();
                        cx.new(|_| Dragged {
                            label,
                            colors,
                            aside: Point::default(),
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_menu(event.position, actions.clone(), window, cx);
                        }),
                    )
                    .child(
                        tab_face(&ground, narrow, look)
                            // Nothing runs in it: it stands back.
                            .when(tab.stopped && !waiting, |face| face.text_color(ground.dim))
                            .when_some(agent, |face, agent| {
                                face.relative()
                                    .pl(beside_name(narrow) + aside)
                                    .child(marks::edge(agent.edge, TAB_RADIUS - px(1.)))
                            })
                            .when(!on_screen, |face| {
                                face.group_hover(group, move |style| {
                                    style.border_color(colors.accent.opacity(0.45))
                                })
                            })
                            .child(self.mark_of_line(
                                MARK,
                                Some(mark),
                                is_selected,
                                ground.dim,
                                Look { colors: on, ..look },
                            ))
                            // Where there is too little room, the name is cut
                            // first and the model last.
                            .child(
                                tab_label(Voices::theirs(label), is_selected || waiting)
                                    .when(model.is_some(), |label| label.flex_shrink(1000.)),
                            )
                            .children(model.map(|model| {
                                small(model)
                                    .relative()
                                    .named(&self.drawn, || "model-of-shown".to_owned())
                                    .min_w_0()
                                    .truncate()
                                    .opacity(0.8)
                            })),
                    ),
            );
        }
        if matches!(self.selection, Selection::Starting(..)) {
            let starting = self.is_starting(cx);
            // It is the one that is shown.
            let ground = Ground::of(true, false, &colors);
            row = row.child(
                div()
                    .flex_shrink_0()
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .child(
                        tab_face(&ground, narrow, look)
                            .children(starting.then(|| self.mark(Mark::Working, ground.text, look)))
                            .ours()
                            .child(if starting {
                                "starting…"
                            } else {
                                // Its place says why.
                                "not started"
                            }),
                    ),
            );
        }
        bar = bar.child(row);
        // What opens a tab here: one thing to start needs no menu, and
        // nothing starts where the directory is gone.
        if making.is_none() && self.client.is_some() && !self.is_missing(place) {
            let actions = menu::to_start(place, &self.agents);
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .child(
                        plus("new-tab", false, "New tab".to_owned(), look)
                            .named(&self.drawn, || "new-tab".to_owned())
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                match actions.as_slice() {
                                    [only] => this.choose(only.clone(), window, cx),
                                    several => {
                                        this.open_menu(
                                            event.position(),
                                            several.to_vec(),
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            })),
                    ),
            );
        }
        bar = bar.child(
            self.moves_the_window(
                div()
                    .flex_1()
                    // However many tabs there are, something is left to move
                    // the window by.
                    .when(look.around.ours, |empty| empty.min_w(px(28.))),
                look,
                cx,
            ),
        );
        // What was changed in the host since the session was started is
        // not in it: said of the tab that is shown.
        if !narrow
            && selected
                .and_then(|selected| self.session(selected))
                .is_some_and(status::has_another_host)
        {
            bar = bar.child(
                small(status::ANOTHER_HOST)
                    .ours()
                    .flex_shrink_0()
                    .self_center()
                    .px(px(10.))
                    .text_color(colors.dim_on_stone),
            );
        }
        bar.children(self.window_buttons(window.window_controls(), look))
    }

    /// The tabs that share the screen, each where it was put, when several
    /// do: the one that has the keys is marked. While a tab is being
    /// started, it is shown where the one it takes the place of was. `None`
    /// when one tab is shown at a time.
    fn shared(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let layout = self.layouts.get(&self.place)?;
        let panes = match &self.selection {
            Selection::Session(session) => Panes {
                starting: None,
                focused: Some(session),
            },
            // In the place that is shown: where the tab that was looked at
            // last is.
            Selection::Starting(shown, None) => Panes {
                starting: Some(&shown.view),
                focused: Some(
                    self.last_look_at(&self.place)
                        .filter(|last| layout.holds(last))?,
                ),
            },
            // A worktree that is being made is not this place.
            Selection::Starting(_, Some(_)) => return None,
            Selection::Nothing => Panes {
                starting: None,
                focused: None,
            },
        };
        Some(self.layout(layout, &[], panes, look, cx))
    }

    /// A part of what is on the screen, which is reached by going through
    /// the parts of `path`: a terminal, or a split with its own parts.
    fn layout(
        &self,
        layout: &Layout,
        path: &[usize],
        panes: Panes<'_>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let split = match layout {
            Layout::Tab(tab) => return self.pane(tab, panes, look, cx),
            Layout::Split(split) => split,
        };
        let colors = look.colors;
        let across = split.axis == Axis::Across;
        let here = path.to_vec();
        let mut parts = div()
            .id(SharedString::from(format!("split-{path:?}")))
            .size_full()
            .flex()
            .when(!across, |parts| parts.flex_col())
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Divider>, _, cx| {
                    let divider = event.drag(cx).clone();
                    if divider.path == here {
                        this.move_divider(&divider, event.bounds, event.event.position, cx);
                    }
                }),
            );
        for (index, part) in split.parts.iter().enumerate() {
            let mut inside = path.to_vec();
            inside.push(index);
            let divider = (index > 0).then(|| {
                let divider = Divider {
                    path: path.to_vec(),
                    index,
                };
                self.divider(divider, across, look, cx)
            });
            parts = parts.child(
                div()
                    .relative()
                    .flex_grow(part.share)
                    .flex_basis(px(0.))
                    .min_w_0()
                    .min_h_0()
                    .border_color(colors.line)
                    .map(|part| match (across, index) {
                        (true, 0) => part.h_full(),
                        (true, _) => part.h_full().border_l_1(),
                        (false, 0) => part.w_full(),
                        (false, _) => part.w_full().border_t_1(),
                    })
                    .child(self.layout(&part.layout, &inside, panes, look, cx))
                    // Over the edge of the one before it too.
                    .children(divider),
            );
        }
        parts.into_any_element()
    }

    /// What is between two terminals: it is dragged to give one more room,
    /// and two clicks give all those of the split the same.
    fn divider(
        &self,
        divider: Divider,
        across: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = look.colors.accent;
        let name = format!("divider:{:?}:{}", divider.path, divider.index);
        let dragged = divider.clone();
        // Half of it on each side of the line.
        let before = -(DIVIDER_WIDTH / 2.).round();
        div()
            .id(SharedString::from(name.clone()))
            .named(&self.drawn, || name)
            .absolute()
            .occlude()
            .map(|line| {
                if across {
                    let line = line.top_0().left(before).h_full().w(DIVIDER_WIDTH);
                    line.cursor_col_resize()
                } else {
                    let line = line.left_0().top(before).w_full().h(DIVIDER_WIDTH);
                    line.cursor_row_resize()
                }
            })
            .hover(move |style| style.bg(accent.opacity(0.35)))
            .on_drag(dragged, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.even_out(&divider, cx);
                }
            }))
    }

    /// One of the tabs that share the screen.
    fn pane(
        &self,
        tab: &SessionId,
        panes: Panes<'_>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let has_keys = panes.focused == Some(tab);
        let (to_select, to_start) = (tab.clone(), tab.clone());
        let stopped = self.session(tab).is_some_and(|tab| tab.stopped);
        let content: AnyElement = match (panes.starting, self.views.get(tab)) {
            (Some(view), _) if has_keys => view.clone().into_any_element(),
            (_, Some(shown)) => shown.view.clone().into_any_element(),
            // In the place of its terminal, until it is started again: a
            // click here does it.
            (_, None) if stopped => div()
                .id(SharedString::from(format!("stopped-{tab}")))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .p(px(16.))
                .text_center()
                .text_color(colors.dim)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_session(to_start.clone(), window, cx);
                }))
                .child(
                    img(self.eyes.small(Eye::Asleep))
                        .flex_shrink_0()
                        .size(SMALL_EYE),
                )
                .child(if has_keys {
                    status::WHEN_STOPPED
                } else {
                    status::WHEN_STOPPED_BESIDE
                })
                .into_any_element(),
            (_, None) => div().size_full().into_any_element(),
        };
        div()
            .id(SharedString::from(format!("pane-{tab}")))
            .named(&self.drawn, || format!("pane:{tab}"))
            .relative()
            .size_full()
            .overflow_hidden()
            // A click there gives it the keys, before its terminal hears of
            // the click.
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.selected() != Some(&to_select) {
                    this.select(to_select.clone(), window, cx);
                }
            }))
            .child(content)
            .when(has_keys, |pane| pane.child(focus_mark(colors.accent)))
            .children(self.drop_target(tab, look, cx))
            .into_any_element()
    }

    /// What is laid over the terminal of a tab while something is dragged:
    /// it takes the tab that is dropped there, and shows where it would go.
    /// The terminal hears nothing of what the pointer does meanwhile.
    fn drop_target(
        &self,
        tab: &SessionId,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !cx.has_active_drag() {
            return None;
        }
        let accent = look.colors.accent;
        let dropping = self.dropping.as_ref();
        let dropping = dropping.filter(|dropping| dropping.target == *tab);
        let target = tab.clone();
        let there = dropping.map(|dropping| {
            let there = div()
                .bg(accent.opacity(0.2))
                .border_2()
                .border_color(accent.opacity(0.6))
                .rounded(px(4.));
            part_of(dropping.zone, there)
        });
        // The tab that comes in beside it is not on the screen yet: it is
        // named where it will be.
        let beside = dropping.and_then(|dropping| {
            let label = status::label(self.session(dropping.beside.as_ref()?)?).to_owned();
            let name = div()
                .max_w(relative(0.8))
                .px(px(14.))
                .py(px(6.))
                .truncate()
                .rounded(px(6.))
                .border_1()
                .border_color(look.colors.line)
                .bg(look.colors.raised)
                .text_color(look.colors.text)
                .child(SharedString::from(label));
            let rest = div()
                .flex()
                .items_center()
                .justify_center()
                .bg(look.colors.background.opacity(0.75))
                .child(name);
            Some(part_of(dropping.zone.opposite(), rest))
        });
        let layer = div()
            .id(SharedString::from(format!("drop-{tab}")))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    let dragged = event.drag(cx).0.clone();
                    let (terminal, at) = (event.bounds, event.event.position);
                    this.drag_over(&target, &dragged, terminal, at, cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(&dragged.0, window, cx);
            }))
            .children(beside)
            .children(there);
        Some(layer)
    }

    /// The settings, in the place of the terminal. They all have one shape:
    /// a group is a title and a box, and a setting is a line of it, with what
    /// it is called and what it does on the left, and what chooses on the
    /// right. An agent is a line as any other.
    fn settings_page(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let mut agents: Vec<AnyElement> = self
            .agents
            .iter()
            .enumerate()
            .map(|(index, agent)| self.agent_setting(index, agent, look, cx))
            .collect();
        if let Some(reason) = &self.agents_unknown {
            let words = format!("The agents cannot be listed: {reason}");
            agents.push(
                setting(words, "", look)
                    .text_color(colors.failed)
                    .into_any_element(),
            );
        } else if agents.is_empty() {
            let words = "The daemon listed none.";
            agents.push(
                setting(words, "", look)
                    .text_color(colors.dim)
                    .into_any_element(),
            );
        }
        let window = vec![
            self.frame_setting(look, cx),
            self.animations_setting(look, cx),
            self.fetches_setting(look, cx),
        ];
        let done = button("settings-done", "Done", true, look).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.close_settings(window, cx)),
        );
        let page = div()
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .gap(if look.compact { px(12.) } else { px(22.) })
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(PAGE_TITLE_SIZE)
                    .child("Settings"),
            )
            .child(settings_group("Window", None, window, look))
            .child(settings_group(
                "Agents",
                Some(
                    "Those that are ticked are offered where a tab is opened. The preferred \
                     one is started by the + of a repository, in a new worktree.",
                ),
                agents,
                look,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(done)
                    .child(small("Esc closes this too").text_color(colors.dim)),
            );
        div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p(if look.compact { px(14.) } else { px(32.) })
            .child(page)
            .into_any_element()
    }

    /// Who draws the title and the buttons of the window: one of three.
    fn frame_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let chosen = settings::current(cx).frame;
        let does = match chosen {
            // The desktop has the last word.
            Frame::Desktop if look.around.ours => {
                "This desktop draws none: the window has its own."
            }
            Frame::Desktop => "Those the desktop gives every window.",
            Frame::Own => {
                "At the end of the tabs. The window is moved by what is empty beside them."
            }
            Frame::Bare => {
                "None. The keys of the desktop close the window, or its menu: a right click \
                 beside the tabs."
            }
        };
        let choices = Frame::ALL.into_iter().enumerate().map(|(index, frame)| {
            let words = match frame {
                Frame::Desktop => "Native",
                Frame::Own => "Gypaete's own",
                Frame::Bare => "None",
            };
            chip(("frame", index), frame == chosen, look)
                .named(&self.drawn, || format!("frame:{index}"))
                .py(px(1.))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set(|settings| settings.frame = frame, window, cx);
                }))
                .child(small(words).ours())
        });
        setting("Title and buttons", does, look)
            .child(chooses().children(choices))
            .into_any_element()
    }

    fn animations_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        ticked_by_a_click(
            setting(
                "Animations",
                "The mark of an agent that works turns, and a vulture comes for a worktree that goes.",
                look,
            ),
            look,
        )
        .id("animations")
        .named(&self.drawn, || "animations".to_owned())
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.set(
                |settings| settings.animations = !settings.animations,
                window,
                cx,
            );
        }))
        .child(chooses().child(tick_box(look.moves, look)))
        .into_any_element()
    }

    fn fetches_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let fetches = settings::current(cx).fetches;
        ticked_by_a_click(
            setting(
                "Fetch from remotes",
                "Every five minutes, so that what others pushed is known. Nothing is pulled.",
                look,
            ),
            look,
        )
        .id("fetches")
        .named(&self.drawn, || "fetches".to_owned())
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.set(|settings| settings.fetches = !settings.fetches, window, cx);
        }))
        .child(chooses().child(tick_box(fetches, look)))
        .into_any_element()
    }

    /// An agent: whether it is offered, and whether it is the one that is
    /// preferred.
    fn agent_setting(
        &self,
        index: usize,
        agent: &AgentInfo,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (to_offer, to_prefer) = (agent.name.clone(), agent.name.clone());
        let status = if agent.reports_status {
            "Reports its status"
        } else {
            "Status not shown"
        };
        let does = if agent.installed {
            Voices::ours(status).then_theirs(&agent.program)
        } else {
            Voices::ours("Not installed")
        };
        let prefers = agent.installed.then(|| {
            chip(("prefer-agent", index), agent.preferred, look)
                .named(&self.drawn, || format!("prefer:{}", agent.name))
                .py(px(1.))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    // The line under it is for something else.
                    cx.stop_propagation();
                    this.prefer_agent(&to_prefer, window, cx);
                }))
                .child(small(if agent.preferred {
                    "preferred"
                } else {
                    "prefer"
                }))
        });
        let line = setting(agent.label.clone(), does, look);
        let tick =
            tick_box(agent.offered, look).named(&self.drawn, || format!("offer:{}", agent.name));
        let line = line.child(chooses().children(prefers).child(tick));
        // One that is no longer installed can still be taken away.
        if !agent.installed && !agent.offered {
            return line.opacity(0.55).into_any_element();
        }
        ticked_by_a_click(line, look)
            .id(("offer-agent", index))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.offer_agent(&to_offer, window, cx);
            }))
            .into_any_element()
    }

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

    /// Says that a worktree is being made: git may have many files to write.
    fn making_a_worktree(&self, look: Look) -> impl IntoElement + use<> {
        self.turns.set(look.moves);
        div()
            .named(&self.drawn, || "making-a-worktree".to_owned())
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .when(!look.compact, |page| {
                page.child(marks::lids(LARGE_EYE, look.colors.working, look.turn))
            })
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(PAGE_TITLE_SIZE)
                    .text_color(look.colors.text)
                    .child("Creating the worktree"),
            )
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

    // --------------------------------------------------------------- Asked

    /// What the window says or asks, in words.
    fn question(&self, said: &Said) -> Question {
        match said {
            // Something that could not be done.
            Said::Refusal { what, why } => Question {
                title: what.clone(),
                first: None,
                text: format!("{why}."),
                agree: None,
                takes_away: false,
                refuse: "Close",
                tick: None,
            },
            Said::Removal {
                repository,
                worktree,
                compared,
                ..
            } => {
                let (active, inactive) = self.inside(repository, worktree);
                let tabs = match (active.len(), inactive.len()) {
                    (0, 0) => String::new(),
                    (active, 0) => tabs_in_words(active, "active"),
                    (0, inactive) => tabs_in_words(inactive, "inactive"),
                    (active, inactive) => format!(
                        "{} and {}",
                        tabs_in_words(active, "active"),
                        tabs_in_words(inactive, "inactive")
                    ),
                };
                let tabs = match active.len() + inactive.len() {
                    0 => tabs,
                    1 => format!("It has {tabs}, which is closed with it. "),
                    _ => format!("It has {tabs}, which are closed with it. "),
                };
                let on_a_branch = match compared {
                    Compared::Told(comparison) => !comparison.branch.is_empty(),
                    _ => self
                        .worktree(&Place::new(repository, worktree))
                        .is_none_or(|listed| !listed.branch.is_empty()),
                };
                let branch = if on_a_branch {
                    "Its branch stays. "
                } else {
                    ""
                };
                Question {
                    title: format!(
                        "Remove {}?",
                        self.heading_of(&Place::new(repository, worktree))
                    ),
                    first: match compared {
                        // Its line is there from the start: what is under
                        // does not move when it is told.
                        Compared::Asked => Some("Looking whether its work is merged…".to_owned()),
                        Compared::Told(comparison) => Some(compared_in_words(comparison)),
                        Compared::Unknown => None,
                    },
                    text: format!(
                        "{tabs}{}{branch}If it holds work that is not committed, nothing is \
                         removed.",
                        self.left_open_in(repository, worktree)
                    ),
                    agree: Some("Remove worktree"),
                    takes_away: true,
                    refuse: "Keep it",
                    tick: match active.len() {
                        0 => None,
                        1 => Some("End what runs in its active tab".to_owned()),
                        count => Some(format!("End what runs in its {count} active tabs")),
                    }
                    .map(|words| Tick {
                        words,
                        ticked: self.can_agree(),
                        needed: true,
                    }),
                }
            }
            Said::Ending {
                repository,
                worktree,
                delete_branch,
                ..
            } => {
                let place = Place::new(repository, worktree);
                let (active, inactive) = self.inside(repository, worktree);
                let terminals = active
                    .iter()
                    .filter_map(|id| self.session(id))
                    .filter(|session| status::mark(session) == Mark::Program)
                    .count();
                let main = self.worktree(&Place::new(repository, ""));
                let base = main.map_or("", |main| &main.branch);
                // It is asked no more once there is no such end.
                let end = self.end_of(&place).unwrap_or(End::Merged);
                let readiness = self
                    .worktree(&place)
                    .and_then(|listed| listed.readiness.as_ref());
                let question = end_question(
                    end,
                    &self.place_label(&place),
                    base,
                    readiness.map_or(0, |readiness| readiness.ahead),
                    active.len() + inactive.len(),
                    terminals,
                    self.branch_to_delete(&place)
                        .map(|branch| (branch, *delete_branch)),
                );
                let is_late = readiness.is_some_and(|readiness| !readiness.is_up_to_date());
                let question = if end == End::Ready && is_late {
                    question.tested_with_main(base)
                } else {
                    question
                };
                let question = match self.to_read(&place) {
                    Some(_) => question.with_words_to_read(),
                    None => question,
                };
                let asks = self.left_open_in(repository, worktree);
                let in_the_way = self.in_the_way_before_merging(&place, end);
                let first = (question.first.as_ref()).map(|first| format!("{first}{in_the_way}"));
                Question {
                    text: format!("{asks}{}", question.text),
                    first,
                    ..question
                }
            }
            Said::Forgetting { repository } => Question {
                title: format!("Forget {repository}?"),
                first: None,
                text: "Nothing is deleted: its folder, its worktrees and its branches stay, and \
                       what runs there goes on."
                    .to_owned(),
                agree: Some("Forget repository"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            // It has a dialog of its own.
            Said::Together(_) => Question {
                title: String::new(),
                first: None,
                text: String::new(),
                agree: None,
                takes_away: false,
                refuse: "Close",
                tick: None,
            },
            Said::GivingUp { repository } => Question {
                title: "Give up this merge?".to_owned(),
                first: Some("What an agent did to repair it is thrown away.".to_owned()),
                text: format!(
                    "Nothing was merged: the worktrees of {repository} stay as they are."
                ),
                agree: Some("Give it up"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            // A session to close while its program runs, or not.
            Said::Closing(session) => {
                let asks =
                    |known: &gypaete_client::Question| known.session.as_ref() == Some(session);
                let asks = left_open(self.open_questions_where(asks));
                let session = self.session(session);
                let label = session.map_or("", status::label);
                Question {
                    title: format!("Close {label}?"),
                    first: None,
                    text: format!("{asks}{}", session.map_or("", status::before_closing)),
                    agree: Some("Close tab"),
                    takes_away: true,
                    refuse: "Keep it",
                    tick: None,
                }
            }
        }
    }

    /// What is said of the questions asked from a worktree that is about to
    /// go.
    fn left_open_in(&self, repository: &str, worktree: &str) -> String {
        left_open(self.open_questions_where(|known| {
            known.repository == repository && known.worktree == worktree
        }))
    }

    /// The box of what is asked, over a veil on the whole window: a click
    /// outside of it closes it, with nothing done.
    fn dialog(&self, content: Div, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let dialog = div()
            .id("dialog")
            .occlude()
            .w(DIALOG_WIDTH)
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(if look.compact { px(12.) } else { px(22.) })
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .rounded(px(10.))
            .shadow_lg()
            // What is under is not to hear of it.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(content);
        deferred(
            div()
                .id("veil")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(8.))
                .bg(colors.veil)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.dismiss(window, cx);
                        // What is shown keeps the focus it was just given.
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .child(dialog),
        )
    }

    fn said_dialog(&self, said: &Said, look: Look, cx: &mut Context<Self>) -> Div {
        let question = self.question(said);
        let can_agree = self.can_agree();
        let keys = match (question.agree, &question.tick) {
            (Some(_), Some(tick)) if tick.needed && !tick.ticked => "Space ticks the box",
            (Some(_), Some(tick)) if !tick.needed => "Enter agrees, Space ticks",
            (Some(_), _) => "Enter agrees, any other key does not",
            (None, _) => "Any key closes this",
        };
        let tick = question.tick.map(|tick| {
            div()
                .id("tick")
                .named(&self.drawn, || "tick".to_owned())
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_box(cx);
                }))
                .child(tick_box(tick.ticked, look))
                .child(SharedString::from(tick.words))
        });
        let agree = question.agree.map(|words| {
            main_button("agree", words, can_agree, question.takes_away, look)
                .named(&self.drawn, || "agree".to_owned())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.answer(true, window, cx);
                }))
        });
        let refuse = button("refuse", question.refuse, false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        // What the agent of a worktree that is ready said of it, and what
        // leads to the rest (ADR 0055).
        let said_by_its_agent = match said {
            Said::Ending {
                repository,
                worktree,
                ..
            } => {
                let place = Place::new(repository, worktree);
                (self.end_of(&place) == Some(End::Ready)).then(|| {
                    let summary = self
                        .worktree(&place)
                        .and_then(|known| known.readiness.as_ref())
                        .map(|readiness| readiness.summary.clone())
                        .filter(|summary| !summary.is_empty());
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().children(summary.map(|summary| {
                            small(format!("Its agent said: {summary}"))
                                .line_clamp(2)
                                .text_color(look.colors.dim)
                        })))
                        .child(self.details(0, &place, look, cx))
                })
            }
            _ => None,
        };
        Self::dialog_content(
            question.title,
            asked(look)
                .children(
                    question
                        .first
                        .map(|first| div().child(SharedString::from(first))),
                )
                .children(said_by_its_agent)
                .child(
                    div()
                        .text_color(look.colors.dim)
                        .child(SharedString::from(question.text)),
                )
                .children(tick),
            keys,
            [Some(refuse), agree],
            look,
        )
    }

    /// A task that is asked for: for which repository, and what is typed.
    fn task_dialog(&self, prompt: &TaskPrompt, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let cancel = |words| {
            button("cancel", words, false, look)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)))
        };
        let Some(repository) = prompt.repository() else {
            let cancel = cancel("Close");
            let add = button("add", "Add a repository", true, look).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.dismiss(window, cx);
                    this.ask_for_repository(window, cx);
                },
            ));
            return Self::dialog_content(
                "No repository is known".to_owned(),
                div()
                    .text_color(colors.dim)
                    .child("A task has a worktree of its own, in a repository."),
                "Any key closes this",
                [Some(cancel), Some(add)],
                look,
            );
        };
        let cancel = cancel("Cancel");

        let choices = prompt.has_a_choice().then(|| {
            let mut choices = div().flex().flex_wrap().gap(px(6.));
            for (index, choice) in prompt.repositories().iter().enumerate() {
                let chosen = choice.name == repository.name;
                choices = choices.child(
                    chip(("repository", index), chosen, look)
                        .py(px(2.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(prompt) = &mut this.prompt {
                                prompt.choose(index);
                                cx.notify();
                            }
                        }))
                        .theirs()
                        .child(SharedString::from(choice.name.clone())),
                );
            }
            choices
        });

        let line = self.typed(
            prompt.around_cursor(),
            "branch, then a command",
            false,
            look,
        );
        let hint = match prompt.unfinished() {
            Some(Unfinished::Quote) => "A quote is not closed.",
            Some(Unfinished::Backslash) => "Nothing follows the backslash.",
            // What a branch stands for: it is how an agent is started in a
            // worktree that exists, the main one included.
            None => "A branch that has a worktree is joined. Without a command, your shell starts.",
        };
        let keys = if prompt.has_a_choice() {
            "Enter starts it, Tab changes the repository"
        } else {
            "Enter starts it, Esc cancels"
        };
        let start = main_button("start", "Start", prompt.task().is_some(), false, look).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.submit_task(window, cx);
            }),
        );
        Self::dialog_content(
            format!("New task in {}", repository.name),
            asked(look)
                .children(choices)
                .child(line)
                .child(small(hint).text_color(colors.dim)),
            keys,
            [Some(cancel), Some(start)],
            look,
        )
    }

    /// The name that is asked for a new worktree, with the one that is
    /// proposed.
    fn worktree_dialog(&self, prompt: &WorktreePrompt, look: Look, cx: &mut Context<Self>) -> Div {
        let cancel = button("cancel", "Cancel", false, look)
            .named(&self.drawn, || "cancel".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let create = button("create", "Create", true, look)
            .named(&self.drawn, || "create".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let name = this.naming.as_ref().map(|prompt| prompt.text().to_owned());
                this.named(name.map_or(Named::Open, Named::Asked), window, cx);
            }));
        let has_a_worktree = self.worktrees.iter().any(|known| {
            known.repository == prompt.repository
                && !known.branch.is_empty()
                && known.branch == prompt.text()
        });
        let hint = if prompt.text().is_empty() {
            "Without a name, Gypaete gives it one."
        } else if has_a_worktree {
            "This branch is checked out already: a tab is opened there."
        } else {
            "Its branch gets this name too. A branch that exists is checked out as it is."
        };
        let opens = match &prompt.runs {
            Runs::Terminal => "It opens with a terminal.".to_owned(),
            Runs::Agent { label, .. } => format!("It opens with {label}."),
        };
        Self::dialog_content(
            format!("New worktree in {}", prompt.repository),
            asked(look)
                .child(self.typed(
                    prompt.around_cursor(),
                    "name of the worktree",
                    prompt.is_untouched(),
                    look,
                ))
                .child(small(format!("{hint} {opens}")).text_color(look.colors.dim)),
            "Enter creates it, Esc cancels",
            [Some(cancel), Some(create)],
            look,
        )
    }

    /// Another name that is asked for the branch of a worktree.
    fn rename_dialog(&self, prompt: &RenamePrompt, look: Look, cx: &mut Context<Self>) -> Div {
        let cancel = button("cancel", "Cancel", false, look)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let rename = main_button(
            "rename",
            "Rename",
            prompt.submit() != Named::Open,
            false,
            look,
        )
        .named(&self.drawn, || "rename".to_owned())
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            let renamed = this.renaming.as_ref().map(RenamePrompt::submit);
            this.renamed(renamed.unwrap_or(Named::Open), window, cx);
        }));
        Self::dialog_content(
            format!("Rename the branch {}", prompt.branch),
            asked(look)
                .child(self.typed(prompt.around_cursor(), "name of the branch", false, look))
                .child(small("Its worktree stays where it is.").text_color(look.colors.dim)),
            "Enter renames it, Esc cancels",
            [Some(cancel), Some(rename)],
            look,
        )
    }

    /// One line that is being typed, given as what is before where typing
    /// goes and what is after it; `hint` is shown while it is empty. What
    /// is typed next takes the place of a line that is `replaced`, which is
    /// drawn as selected.
    fn typed(
        &self,
        (before, after): (&str, &str),
        hint: &'static str,
        replaced: bool,
        look: Look,
    ) -> Div {
        let colors = look.colors;
        let empty = before.is_empty() && after.is_empty();
        let (before, after) = task_prompt::window(before, after, PROMPT_CHARACTERS);
        // Where what is typed goes.
        let cursor = div().flex_shrink_0().w(px(2.)).h(px(18.)).bg(colors.accent);
        let line = div()
            .flex()
            .items_center()
            .overflow_hidden()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(6.))
            .bg(colors.background)
            .border_1()
            .border_color(colors.accent)
            .font_family(self.font_family.clone())
            .text_size(px(14.))
            .whitespace_nowrap();
        if empty {
            line.text_color(colors.dim).child(cursor).child(hint)
        } else {
            line.child(
                div()
                    .when(replaced, |before| before.bg(colors.accent.opacity(0.22)))
                    .child(SharedString::from(before)),
            )
            .child(cursor)
            .child(SharedString::from(after))
        }
    }

    /// What is in the box: a title, what is said or asked, then what the
    /// keys do next to the buttons that do the same.
    pub(super) fn dialog_content(
        title: String,
        content: Div,
        keys: &'static str,
        buttons: [Option<Stateful<Div>>; 2],
        look: Look,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(if look.compact { px(6.) } else { px(14.) })
            .child(
                div()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(if look.compact { px(17.) } else { TITLE_SIZE })
                    .child(SharedString::from(title)),
            )
            .child(content)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        small(keys)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(look.colors.dim),
                    )
                    .children(buttons.into_iter().flatten()),
            )
    }

    /// The keys that do what a menu offers. They are for what is shown: a
    /// menu of something else does not have them.
    fn keys_of(&self, action: &Action) -> Option<&'static str> {
        match action {
            Action::NewTab {
                place,
                runs: Runs::Terminal,
            } if *place == self.place => Some("Ctrl+Shift+T"),
            Action::NewTask { repository } if *repository == self.place.repository => {
                Some("Ctrl+Shift+N")
            }
            Action::ShowChanges(place) if *place == self.place && self.review().is_none() => {
                Some("Ctrl+Shift+D")
            }
            // It closes what is on the side while that has the keys.
            Action::CloseSession(tab)
                if self.selected() == Some(tab) && !self.keys_are_for_side() =>
            {
                Some("Ctrl+Shift+W")
            }
            _ => None,
        }
    }

    /// The menu that is open, kept inside the window.
    fn open_menu_box(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = look.colors;
        // What is chosen for a proposal is under its button.
        let menu = self.menu.as_ref().filter(|menu| menu.choice.is_none())?;
        let mut items = menu_box(look, cx);
        for (index, action) in menu.actions.iter().enumerate() {
            if index > 0 && action.is_apart_from(&menu.actions[index - 1]) {
                items = items.child(div().my(px(4.)).border_t_1().border_color(colors.line));
            }
            let to_do = action.clone();
            let color = if action.takes_away() {
                colors.failed
            } else {
                colors.text
            };
            items = items.child(
                div()
                    .id(("menu-item", index))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(28.))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .text_color(color)
                    .cursor_pointer()
                    .hover(move |style| style.bg(colors.accent).text_color(colors.on_accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.choose(to_do.clone(), window, cx);
                    }))
                    .child(action.said())
                    // Of the color of the line, which changes under the
                    // pointer.
                    .children(self.keys_of(action).map(|keys| small(keys).opacity(0.7))),
            );
        }
        let menu = deferred(
            anchored()
                .position(menu.at)
                .snap_to_window_with_margin(px(4.))
                .child(items),
        );
        Some(menu.into_any_element())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_with_a_finished_worktree_is_said_in_words() {
        let asked = end_question(
            End::Ready,
            "app › fix",
            "main",
            3,
            1,
            0,
            Some(("fix", true)),
        );
        let tick = asked.tick.as_ref().expect("its branch can go");
        assert_eq!(tick.words, "Delete the branch fix too");
        assert!(tick.ticked && !tick.needed);
        assert_eq!(
            asked.first.as_deref(),
            Some("app › fix is ready: 3 commits to merge into main.")
        );
        assert_eq!(
            asked.text,
            "Nothing is pushed. Once it is merged, its folder is removed. Its tab closes."
        );
        assert_eq!(asked.agree, Some("Merge and remove"));
        let asked = end_question(End::Merged, "app › fix", "main", 0, 2, 0, None);
        assert_eq!(asked.title, "Well done!");
        assert_eq!(
            asked.first.as_deref(),
            Some("app › fix is finished: everything committed there is in main.")
        );
        assert_eq!(asked.text, "Its folder is removed. Its tabs close.");
        assert!(asked.tick.is_none());
        assert_eq!(
            asked.with_words_to_read().first.as_deref(),
            Some(
                "app › fix is finished: everything committed there is in main. \
                 You have not read what its agent said last."
            )
        );
        let asked = end_question(End::Merged, "app › fix", "", 0, 0, 0, None);
        assert!(
            asked
                .first
                .is_some_and(|first| first.contains("the main working tree"))
        );
        assert_eq!(asked.text, "Its folder is removed.");
        let asked = end_question(End::Removed, "app › fix", "main", 0, 1, 1, None);
        assert_eq!(
            asked.text,
            "Its tab closes. What runs in its terminal is ended. Nothing else is touched."
        );
        assert_eq!(
            (asked.agree, asked.refuse),
            (Some("Close its tab"), "Keep it")
        );
        let asked = end_question(End::Removed, "app › fix", "main", 0, 2, 0, None);
        assert_eq!(
            (asked.agree, asked.refuse),
            (Some("Close its tabs"), "Keep them")
        );

        assert_eq!(removed_in_words(None), "removed");
        assert_eq!(removed_in_words(Some("idle")), "removed");
        assert_eq!(
            removed_in_words(Some("turn over · Merged · pushed.")),
            "removed · Merged · pushed."
        );
    }

    #[test]
    fn whether_a_worktree_is_merged_is_said_in_words() {
        let words = |branch: &str, base: &str, ahead| {
            compared_in_words(&Comparison {
                branch: branch.to_owned(),
                base: base.to_owned(),
                ahead,
            })
        };
        assert_eq!(
            words("ui", "main", 0),
            "Everything committed on ui is in main."
        );
        assert_eq!(
            words("ui", "main", 1),
            "ui has 1 commit that main does not have."
        );
        assert_eq!(
            words("ui", "", 3),
            "ui has 3 commits that the main working tree does not have."
        );
        assert!(words("", "main", 0).starts_with("It is on no branch. "));
        assert!(words("", "main", 2).ends_with("what no branch has would be lost."));
    }
}
