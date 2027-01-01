//! The list of the places, when it is wide: the name of the window above it,
//! a line for each repository and each of its worktrees, what is under it,
//! and its edge, which is dragged to change its width.

use gpui::{
    AnyElement, ClickEvent, Context, EmptyView, FontWeight, Hsla, MouseButton, MouseDownEvent,
    Pixels, Window, div, font, img, prelude::*,
};
use gypaete_client::{SessionInfo, Status, WorktreeInfo};

use super::dialogs::removed_in_words;
use super::folded::FOLDED_FOOTER_GAP;
use super::folds::{BEFORE_FOLDS, FOLDS_WIDTH};
use super::look::{
    DIVIDER_WIDTH, Ground, HEADER_HEIGHT, HEADING_SIZE, Look, MERGE, REVIEW, SMALL_TEXT_SIZE,
    TERMINALS, TEXT_SIZE, Tip, arrow, gold_count, mark_color, plus, small, small_said, touched,
};
use super::project::NAME_PADDING;
use super::remains::TAKE_UP;
use super::together::{self, Thread};
use super::{DaemonBuild, End, ListEdge, Workspace, order, remotes};
use crate::drawn::Named as _;
use crate::marks::{self, Eye, MARK, SMALL_EYE, WORDMARK};
use crate::menu::{self, Action, Runs};
use crate::places::{self, Line, Place, Row};
use crate::status::{self, Mark, READY_BUT_ANSWERED};
use crate::theme::{Colors, TEXT_FONT, TITLE_FONT, Theme, Words};
use crate::voices::Voices;
use crate::zoom::{Px, px};

/// The room the number of agents that wait takes next to the name of the
/// window, with what is around it.
const WAITING_WIDTH: Px = Px(110.);

/// What is under the list.
const ADD_A_REPOSITORY: &str = "+ Add a repository";
const SETTINGS: &str = "Settings";
/// How wide the dot that says whether the other computers come in is, and
/// how high.
pub(super) const INDICATOR_DOT: Px = Px(7.);

/// How far the eye is from the side of the window: in the middle of a folded
/// list.
const EYE_LEFT: Px = Px(22.);

/// What the list has besides its words: the line between it and the
/// terminal, and what is lost by rounding.
const AROUND_WORDS: Px = Px(3.);

/// How wide words are on one line, in the voices they are said in.
/// Between the name of a branch and how far it is from its remote.
const DISTANCE_GAP: Px = Px(6.);

/// The least side of the square that holds the number of tabs, and the room
/// inside it around the number.
const TAB_COUNT_SIDE: Px = Px(9.);
const TAB_COUNT_PADDING: Px = Px(3.);

/// The number of tabs of a line, in a small square with an edge, as phone
/// browsers show theirs: a thing of its own, not one more number beside
/// the commits.
fn tab_count(count: usize, color: Hsla) -> gpui::Div {
    div()
        .min_w(TAB_COUNT_SIDE + TAB_COUNT_PADDING * 2.)
        .px(TAB_COUNT_PADDING)
        .mt(px(2.))
        .rounded(px(3.))
        .border_1()
        .border_color(color)
        .flex()
        .justify_center()
        .child(
            small(count.to_string())
                .line_height(px(15.))
                .text_color(color),
        )
}

fn width_of(
    words: &Voices,
    family: &'static str,
    weight: FontWeight,
    size: Px,
    window: &Window,
) -> Pixels {
    let font = gpui::Font {
        weight,
        ..font(family)
    };
    words.width(&font, size.on_screen(), window)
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

impl Look {
    /// The room above and under the lines of the list.
    pub(super) fn around_the_list(self) -> (Pixels, Pixels) {
        (if self.compact { px(6.) } else { px(2.) }, px(8.))
    }

    /// The room above and under what is under the list.
    pub(super) fn around_the_footer(self) -> Pixels {
        if self.compact { px(4.) } else { px(10.) }
    }
}

/// How wide the list has to be for the name to be drawn, with the pill that
/// tells how many agents wait when `waits`. The least width of the list
/// follows from it.
pub(crate) fn name_width(waits: bool) -> Pixels {
    let name = EYE_LEFT + SMALL_EYE + px(10.) + WORDMARK.width + px(12.);
    if waits { name + WAITING_WIDTH } else { name }
}

impl Workspace {
    /// What the line of a place says under its name.
    pub(crate) fn words_of_place(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Voices> {
        if self.end_of(place) == Some(End::Removed) {
            let badge = status::of_place(tabs.iter().copied());
            return Some(removed_in_words(badge.as_ref().map(|badge| &*badge.text)));
        }
        let ready = self.end_of(place) == Some(End::Ready) && !self.is_being_merged(place);
        if let Some(asks) = status::asking(tabs, &self.questions_of(place), ready) {
            return Some(asks);
        }
        if ready && let Some(answered) = self.unanswered_in(place).first() {
            return Some(Voices::ours(READY_BUT_ANSWERED).then_theirs(&answered.title));
        }
        // One that is merged with others, or that could be if it were not for
        // one of them.
        if let Some(words) = self.together_in_words(place) {
            return Some(words);
        }
        // Where it is shown, the proposal or the request itself is.
        if !self.shows_place(place)
            && let Some(proposed) =
                status::proposed(tabs, self.left_proposals(place)).or_else(|| status::lost(tabs))
        {
            return Some(proposed);
        }
        // An agent that waits for the user comes first, whatever it is about.
        if status::mark_of_place(tabs) != Some(Mark::Waiting)
            && let Some(update) = self.update_in_words(place)
        {
            return Some(update);
        }
        if let Some(words) = self.pull_request_in_words(place, tabs) {
            return Some(words);
        }
        if let Some(words) = self.in_the_way_on_the_line(place, tabs) {
            return Some(words);
        }
        if let Some(words) = self.mains_in_words(place, tabs) {
            return Some(words);
        }
        if let Some(words) = self.remains_in_words(place) {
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
    pub(super) fn mark_of(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Mark> {
        if let Some(mark) = self.mark_of_merge(place) {
            return Some(mark);
        }
        match self.end_of(place) {
            Some(End::Removed) => Some(Mark::Done),
            _ if !self.questions_of(place).is_empty() => Some(Mark::Waiting),
            // Not that of what is done: its agent may have more to do.
            Some(End::Ready) if !self.unanswered_in(place).is_empty() => Some(Mark::Over),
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

    /// How wide the list has to be for the eye, the name of the window and,
    /// when an agent waits, how many do.
    fn brand_width(waits: bool) -> Pixels {
        name_width(waits)
    }

    /// The name of the window, with the eye that says at a glance how much
    /// goes on and whether an agent waits, and how many do. A click on the
    /// eye folds the list, and unfolds it. The name goes away where it would
    /// be cut.
    pub(super) fn brand(
        &self,
        width: Pixels,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
    pub(super) fn list(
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
        list = self.notes_the_pointer(Self::takes_places(list, cx), cx);
        let rows = self.rows_shown();
        if look.folded {
            return list
                .children(self.folded_list(rows, look, window, cx))
                .child(self.empty_part_of_the_list(look, cx));
        }
        for (index, row) in rows.into_iter().enumerate() {
            let of = match &row {
                Row::Worktree(line) => &line.place.repository,
                Row::Finished { repository, .. } => repository,
                _ => "",
            };
            if self.is_folded(of) {
                continue;
            }
            let onto = self.repository_at(&row).map(str::to_owned);
            let ends = match &row {
                Row::Terminals | Row::Separator => (false, false),
                Row::Repository { .. } => (true, false),
                Row::Worktree(line) => (false, line.last),
                Row::Finished { last, .. } => (false, *last),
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
                    .child(
                        div()
                            .mx(px(18.))
                            .mt(px(8.))
                            .border_t_1()
                            .border_color(colors.line_on_stone),
                    )
                    .child(self.home_in_the_list(look, cx))
                    .into_any_element(),
                Row::Repository { name, listed } => self
                    .repository_row(index, name, listed, look, cx)
                    .into_any_element(),
                Row::Worktree(line) => self.place_row(index, &line, look, cx).into_any_element(),
                Row::Finished {
                    repository,
                    places,
                    last,
                } => self
                    .finished_row(index, &repository, &places, last, look, cx)
                    .into_any_element(),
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
            Row::Finished { repository, .. } => repository.as_str(),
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
            Row::Finished { repository, .. } => return self.last_worktree_of(repository),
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
        side: impl Into<Pixels>,
        mark: Option<Mark>,
        selected: bool,
        dim: Hsla,
        look: Look,
    ) -> AnyElement {
        let side = side.into();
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

    /// How many tabs a line has, when there are several, and its tip: the
    /// pages seen above the terminal, a page of several terminals being one,
    /// and those whose terminals are stopped too, which the tip says.
    pub(crate) fn tabs_of_line(
        &self,
        place: &Place,
        tabs: &[&SessionInfo],
    ) -> Option<(usize, String)> {
        let pages = self.pages.of(place);
        let stopped_of = |ids: &[&gypaete_client::SessionId]| {
            ids.iter()
                .all(|id| tabs.iter().any(|tab| tab.id == **id && tab.stopped))
        };
        let (count, stopped) = if pages.is_empty() {
            (tabs.len(), tabs.iter().filter(|tab| tab.stopped).count())
        } else {
            let stopped = pages.iter().filter(|page| stopped_of(&page.tabs())).count();
            (pages.len(), stopped)
        };
        if count < 2 {
            return None;
        }
        let tip = match stopped {
            0 => format!("{count} tabs"),
            stopped if stopped == count => format!("{count} tabs, all stopped"),
            stopped => format!("{count} tabs, {stopped} stopped"),
        };
        Some((count, tip))
    }

    /// How wide the list has to be for all that is written in it to be
    /// read. What an agent says takes two lines when it is long.
    fn width_of_words(&self, window: &Window) -> Pixels {
        let wide = |words: &Voices, family: &'static str, weight: FontWeight, size: Px| {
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
        let rows = self.rows_shown();
        let lines = rows.iter().map(|row| {
            let (place, listed) = match row {
                Row::Separator => return Pixels::ZERO,
                Row::Repository { name, .. } => {
                    let around = BEFORE_FOLDS + FOLDS_WIDTH + NAME_PADDING * 2.;
                    return title(&Voices::theirs(name), HEADING_SIZE)
                        + around
                        + px(4. + 20. + 18.);
                }
                Row::Terminals => (Place::default(), None),
                Row::Finished { places, .. } => {
                    let wide = |words: &Voices, weight| wide(words, TEXT_FONT, weight, TEXT_SIZE);
                    return Self::width_of_finished(places.len(), wide, small);
                }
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
            let count = self
                .tabs_of_line(&place, &tabs)
                .map_or(Pixels::ZERO, |(count, _)| {
                    small(&Voices::theirs(count.to_string())).max(TAB_COUNT_SIDE.on_screen())
                        + TAB_COUNT_PADDING * 2.
                        + px(2. + 9.)
                });
            let distance = remotes::on_the_line(worktree).map_or(Pixels::ZERO, |distance| {
                small(&Voices::theirs(distance)) + DISTANCE_GAP
            });
            let tie = if place.is_attached() {
                px(28.) + further
            } else {
                px(0.)
            };
            let on = self
                .computer_label(&place.repository)
                .map_or(Pixels::ZERO, |computer| {
                    small(&Voices::theirs(computer)) + px(9.)
                });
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
            let join = self.words_of_join(&place).map_or(Pixels::ZERO, |words| {
                small(&Voices::ours(words)) + px(16. + 9.)
            });
            let take_up = if self.can_take_up(&place) {
                small(&Voices::ours(TAKE_UP)) + px(16. + 9.)
            } else {
                Pixels::ZERO
            };
            (name + distance).max(badge)
                + count
                + tie
                + on
                + plus
                + end
                + together
                + join
                + take_up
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
    pub(super) fn list_edge(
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
            .pl(BEFORE_FOLDS)
            .pr(px(18.))
            .child(self.what_folds(&name, look, cx))
            .child(self.name_that_opens(&name, listed, look, cx))
            .children(self.computer_label(&name).map(|computer| {
                small(computer)
                    .flex_shrink_0()
                    .mr(px(6.))
                    .font_family(TEXT_FONT)
                    .text_color(look.colors.dim_on_stone)
                    .when(self.others.is_away(&name), |label| label.italic())
            }));
        let line = self.foldable(line, &name, look, cx);
        if !listed {
            return line;
        }
        let missing = self.is_missing(&Place::new(&name, ""));
        let agents = self.agents_of(&name);
        let reviewed = self.is_reviewed(&name);
        let by_pull_request = self.pull_requests_in_menu(&name);
        let leaks = self.looks_for_leaks(&name);
        let actions = menu::of_repository(&name, missing, reviewed, by_pull_request, leaks, agents);
        let new = menu::new_worktree(&name, agents);
        // On the other computers that have it, from the arrow beside.
        let elsewhere: Vec<Action> = self
            .computers_with(&name)
            .into_iter()
            .filter(|there| *there != name && !self.others.is_away(there))
            .flat_map(|there| {
                let agents = self.agents_of(&there);
                menu::of_repository(&there, false, true, None, None, agents)
                    .into_iter()
                    .filter(|action| matches!(action, Action::NewWorktree { .. }))
                    .collect::<Vec<_>>()
            })
            .collect();
        let tip = new.label();
        // Its name is what it is dragged by, to give it another place.
        let dragged = Place::new(&name, "");
        let line = order::dragged_by(line.cursor_grab(), dragged, &name, look).on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_menu(event.position, actions.clone(), window, cx);
            }),
        );
        let asked = self.decisions_in(&name);
        let line = line.children((asked > 0).then(|| {
            div()
                .id(("asked", index))
                .named(&self.drawn, || format!("asked:{name}"))
                .relative()
                .flex_shrink_0()
                .mr(px(6.))
                .font_family(TEXT_FONT)
                .cursor_pointer()
                .tooltip(Tip::of(
                    "Show what you have to decide there".to_owned(),
                    look,
                ))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_overview(window, cx);
                }))
                .child(gold_count(asked, look))
        }));
        if missing {
            return line;
        }
        let arrow = (!elsewhere.is_empty()).then(|| {
            let named = format!("elsewhere:{name}");
            arrow(("elsewhere", index), "On another computer".to_owned(), look)
                .named(&self.drawn, move || named.clone())
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.open_menu(event.position(), elsewhere.clone(), window, cx);
                }))
        });
        line.child(
            plus(("new-worktree", index), false, tip, look)
                .named(&self.drawn, || format!("new-worktree:{name}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.choose(new.clone(), window, cx);
                })),
        )
        .children(arrow)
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
        let selected = self.shows_place(place);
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
        let join = self.join_button(index, place, selected, look, cx);
        let take_up = self.take_up_button(index, place, selected, look, cx);
        let thread_of_place = self.thread_of(place);
        let lit = self.is_lit(place);
        let bold = selected || waiting;
        // How far it is from where it is pushed: it is of the branch, so it
        // follows its name.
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
        let mut words = div().flex_1().min_w_0().flex().flex_col().child(
            div()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(DISTANCE_GAP)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(bold, |name| name.font_weight(FontWeight::BOLD))
                        .child(line_in_voices(place, name)),
                )
                .children(distance),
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

        // Its tabs: a number in a square, drawn as a tab, which is not
        // read as a number of commits.
        let count = self.tabs_of_line(place, &tabs).map(|(count, tip)| {
            div()
                .id(("tabs", index))
                .flex_shrink_0()
                .tooltip(Tip::ours(tip, look))
                .child(tab_count(count, dim))
        });
        let agents = self.agents_of(&place.repository);
        let actions = match worktree {
            Some(worktree) => self.actions_of_worktree(worktree, agents),
            None => menu::to_start(place, agents),
        };
        let to_show = place.clone();
        // What is on another computer says which, and stands back while
        // that one does not answer: it is as it was last known.
        let away = self.others.is_away(&place.repository);
        let on = self.computer_label(&place.repository).map(|computer| {
            small(computer)
                .flex_shrink_0()
                .text_color(dim)
                .when(away, |label| label.italic())
        });
        // Nothing runs there: it stands back from where something does.
        let runs = tabs.iter().any(|tab| !tab.stopped) && !away;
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
                this.reach_again(&to_show.repository, window, cx);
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
            .children(count)
            .children(on)
            .children(end)
            .children(together)
            .children(join)
            .children(take_up)
            .children(noted)
            // A terminal outside of the repositories is opened from its
            // line, on its computer.
            .when(place.is_loose() && !away, |row| {
                let id = if place.repository.is_empty() {
                    "new-terminal".to_owned()
                } else {
                    format!("new-terminal:{}", place.repository)
                };
                let there = place.clone();
                row.child(
                    plus(
                        gpui::SharedString::from(id.clone()),
                        selected,
                        "New terminal".to_owned(),
                        look,
                    )
                    .named(&self.drawn, move || id.clone())
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            // The line under the button is not what was
                            // clicked.
                            cx.stop_propagation();
                            this.open_tab(&there, &Runs::Terminal, window, cx);
                        },
                    )),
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

    /// What is under the list: what adds to it, the version of the window,
    /// what changes the theme and, only when there is something to say, that
    /// the daemon is not the one this window would have started.
    ///
    /// When the list is too narrow for all the words, the settings are the
    /// first to have only their sign. Then what adds a repository is cut.
    pub(super) fn footer(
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
        let indicator = self.others.indicator().map(|indicator| {
            let dot = div()
                .flex_shrink_0()
                .size(INDICATOR_DOT)
                .rounded_full()
                .when(indicator.open, |dot| dot.bg(colors.done))
                .when(!indicator.open, |dot| {
                    dot.border_1().border_color(colors.dim_on_stone)
                });
            div()
                .id("indicator")
                .named(&self.drawn, || "indicator".to_owned())
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .hover(move |style| style.text_color(colors.title_on_stone))
                .tooltip(Tip::ours(indicator.in_a_sentence(), look))
                // The page where all of it is changed (ADR 0062).
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_computers(window, cx);
                }))
                .child(dot)
                .when(!look.folded, |line| line.child(small(indicator.in_words())))
        });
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
                .children(indicator)
                .child(
                    plus("add-repository", false, "Add a repository".to_owned(), look)
                        .named(&self.drawn, || "add-repository".to_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask_for_repository(window, cx);
                        })),
                )
                .child(settings)
                .child(sign)
                .child(self.version_number(look, cx));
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
            // The number is at the end of the line that tells of the other
            // computers, where there is room at every width of the list.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .children(indicator.map(|line| line.min_w_0()))
                    .child(div().flex_1())
                    // In line with the sign under it.
                    .child(self.version_number(look, cx).pr(px(3.))),
            )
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
}
