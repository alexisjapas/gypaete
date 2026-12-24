//! The changes of a worktree, drawn: the files on the left where there is
//! room, and the lines of all of them one after the other (ADR 0032).
//!
//! Only the rows on the screen are drawn, and the lines of a file are asked
//! for when it comes close to the screen: one request at a time, away from
//! the UI thread.

use std::ops::Range;

use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FollowMode,
    FontWeight, Hsla, KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, ScrollStrategy,
    SharedString, Task, UniformListScrollHandle, Window, div, list, prelude::*, px, relative,
    uniform_list,
};
use gypaete_client::{Client, FileExtent, LineChange, ReadChange};

use super::super::look::{Look, Tip, button, small};
use crate::changes::{Changes, File, Line, Row, in_words};
use crate::describe;
use crate::drawn::{Drawn, Named as _};
use crate::places::Place;
use crate::status;
use crate::theme::TITLE_FONT;

/// The text of the lines, and how far apart they are.
const LINE_SIZE: Pixels = px(13.);
const LINE_HEIGHT: Pixels = px(19.);
/// How wide a character of it is at most, in the fonts of terminals.
const CHARACTER: Pixels = px(8.);
/// The height of the line a file starts with.
const FILE_HEIGHT: Pixels = px(32.);
/// The list of files, and what the page has to have for it to be there.
const FILES_WIDTH: Pixels = px(250.);
const WITH_FILES: Pixels = px(760.);
const FILES_ROW: Pixels = px(25.);
/// How far beyond the screen rows are prepared: a page at a time can be
/// gone through without finding what is not there yet.
const BEYOND: Pixels = px(1500.);
/// How many rows from the top of the page on are to have their lines: more
/// than there are on a screen.
const READ_AHEAD: usize = 150;

/// What the page tells the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewEvent {
    /// The user is done with it for now.
    Left,
}

/// The page that shows the changes of one place.
pub(crate) struct ReviewView {
    pub(crate) place: Place,
    /// `None` while the connection to the daemon is lost.
    client: Option<Client>,
    pub(crate) changes: Changes,
    /// The files were listed once, or could not be.
    answered: bool,
    /// Why the files could not be listed the last time.
    pub(crate) refused: Option<String>,
    /// The files are being listed, and are to be again: something changed
    /// since that was asked.
    listing: Option<Task<()>>,
    listing_again: bool,
    /// Lines are being read.
    reading: Option<Task<()>>,
    /// The row the keys are for, once one was pressed.
    pub(crate) cursor: Option<Row>,
    rows: ListState,
    files: UniformListScrollHandle,
    /// The file that was marked in the list of files in the last frame.
    marked: Option<usize>,
    focus_handle: FocusHandle,
    font_family: SharedString,
    /// What the window is drawn with, and how wide the page is, as of this
    /// frame.
    look: Look,
    width: Pixels,
    drawn: Drawn,
}

impl EventEmitter<ReviewEvent> for ReviewView {}

impl Focusable for ReviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ReviewView {
    pub(super) fn new(
        place: Place,
        client: Option<Client>,
        font_family: SharedString,
        look: Look,
        drawn: Drawn,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            place,
            client,
            changes: Changes::default(),
            answered: false,
            refused: None,
            listing: None,
            listing_again: false,
            reading: None,
            cursor: None,
            rows: ListState::new(0, ListAlignment::Top, BEYOND),
            files: UniformListScrollHandle::new(),
            marked: None,
            focus_handle: cx.focus_handle(),
            font_family,
            look,
            width: px(0.),
            drawn,
        };
        view.refresh(cx);
        view
    }

    /// Takes how the window is drawn in this frame.
    pub(super) fn fit(&mut self, look: Look, width: Pixels) {
        self.look = look;
        if self.width != width {
            // The lines go to the next one elsewhere.
            self.rows.remeasure();
        }
        self.width = width;
    }

    /// Goes on with another connection to the daemon.
    pub(super) fn reconnect(&mut self, client: Client, cx: &mut Context<Self>) {
        self.client = Some(client);
        // What was asked of the other one is not answered.
        self.listing = None;
        self.reading = None;
        self.refresh(cx);
    }

    /// The commit the user was shown the changes of, once they were. Where
    /// the daemon cannot tell them, there is nothing more to see.
    pub(super) fn shown(&self) -> Option<&str> {
        self.answered.then_some(self.changes.told.head.as_str())
    }

    // -------------------------------------------------------------- Reading

    /// Asks for the files again. What is shown stays until the answer.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.listing.is_some() {
            self.listing_again = true;
            return;
        }
        let place = self.place.clone();
        let listing =
            cx.background_spawn(
                async move { client.list_changes(&place.repository, &place.worktree) },
            );
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.listing = None;
                this.answered = true;
                match listed {
                    Ok(told) => {
                        this.refused = None;
                        this.update(told);
                    }
                    Err(error) if error.is_unsupported() => {
                        this.refused = Some(
                            "the daemon that runs is older than this window, and does not know \
                             how to compare a worktree. Restart it: the sessions keep running"
                                .to_owned(),
                        );
                    }
                    Err(error) => this.refused = Some(describe(&error)),
                }
                if std::mem::take(&mut this.listing_again) {
                    this.refresh(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Takes the files as they are now, and stays where the user was.
    fn update(&mut self, told: gypaete_client::WorktreeChanges) {
        let top = self.rows.logical_scroll_top();
        let top_mark = self
            .changes
            .rows()
            .get(top.item_ix)
            .and_then(|row| self.changes.mark(*row));
        let cursor = self.cursor.and_then(|row| self.changes.mark(row));
        self.changes.update(told);
        self.rows.reset(self.changes.rows().len());
        if let Some(at) = top_mark.and_then(|mark| self.changes.find(&mark)) {
            self.rows.scroll_to(ListOffset {
                item_ix: at,
                offset_in_item: top.offset_in_item,
            });
        }
        self.cursor = cursor
            .and_then(|mark| self.changes.find(&mark))
            .and_then(|at| self.changes.rows().get(at).copied());
    }

    /// Asks for the lines that are looked at, or are about to be, and that
    /// are not there: those of one file at a time. Every frame asks, and so
    /// what was scrolled to meanwhile comes first.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let top = self.rows.logical_scroll_top().item_ix;
        let Some(asked) = self.changes.to_ask_from(top, READ_AHEAD) else {
            return;
        };
        let read = ReadChange {
            repository: self.place.repository.clone(),
            name: self.place.worktree.clone(),
            base: self.changes.told.base.clone(),
            head: self.changes.told.head.clone(),
            file: asked.file.clone(),
            skip: asked.skip,
        };
        let reading = cx.background_spawn(async move { client.read_change(read) });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await.map_err(|error| describe(&error));
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                if let Some((file, replaced)) = this.changes.take(&asked, read) {
                    this.rows.splice(replaced.rows, replaced.by);
                    // Lines that are where others were can be longer.
                    if asked.skip == 0 {
                        this.rows.remeasure_items(this.changes.rows_of(file));
                    }
                    this.keep_the_cursor(file);
                }
                cx.notify();
            });
        }));
    }

    /// Puts the cursor back on a row that is there, when the one it was on
    /// went away with others of its file.
    fn keep_the_cursor(&mut self, file: usize) {
        if let Some(row) = self.cursor
            && row.file() == Some(file)
            && !self.changes.rows().contains(&row)
            && let Some(mark) = self.changes.mark(row)
        {
            let at = self.changes.find(&mark);
            self.cursor = at.and_then(|at| self.changes.rows().get(at).copied());
        }
    }

    // ---------------------------------------------------------------- Moving

    pub(super) fn fold(&mut self, file: usize, folded: bool, cx: &mut Context<Self>) {
        self.rows.set_follow_mode(FollowMode::Normal);
        let replaced = self.changes.fold(file, folded);
        self.rows.splice(replaced.rows, replaced.by);
        if folded && self.cursor.and_then(Row::file) == Some(file) {
            self.cursor = Some(Row::File(file));
        }
        // Its first line is where it was looked at, and not above.
        let start = self.changes.rows_of(file).start;
        if start < self.rows.logical_scroll_top().item_ix {
            self.go_to(start);
        }
        cx.notify();
    }

    fn go_to(&mut self, row: usize) {
        self.rows.set_follow_mode(FollowMode::Normal);
        self.rows.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    }

    /// Goes to the start of a file.
    fn go_to_file(&mut self, file: usize, cx: &mut Context<Self>) {
        self.go_to(self.changes.rows_of(file).start);
        self.cursor = Some(Row::File(file));
        cx.notify();
    }

    /// The file whose rows are at the top of the page.
    fn file_on_top(&self) -> Option<usize> {
        let top = self.rows.logical_scroll_top().item_ix;
        let rows = self.changes.rows().get(top..)?;
        rows.iter().find_map(|row| row.file())
    }

    /// Where the cursor is, if that is on the screen.
    fn cursor_on_screen(&self) -> Option<usize> {
        let cursor = self.cursor?;
        let at = self.changes.rows().iter().position(|row| *row == cursor)?;
        let bounds = self.rows.bounds_for_item(at)?;
        let page = self.rows.viewport_bounds();
        (bounds.bottom() > page.top() && bounds.top() < page.bottom()).then_some(at)
    }

    /// Moves the cursor by `step` rows. From nowhere, or from what is no
    /// longer on the screen, it goes to the first row that is.
    fn move_cursor(&mut self, step: isize, cx: &mut Context<Self>) {
        let rows = self.changes.rows();
        let can_be_on = |at: &usize| matches!(rows[*at], Row::File(_) | Row::Line { .. });
        let next = match self.cursor_on_screen() {
            Some(at) if step < 0 => (0..at).rev().find(can_be_on),
            Some(at) => (at + 1..rows.len()).find(can_be_on),
            None => {
                let top = self.rows.logical_scroll_top();
                let first = top.item_ix + usize::from(top.offset_in_item > px(0.));
                (first..rows.len()).find(can_be_on)
            }
        };
        if let Some(next) = next {
            self.put_cursor(next, cx);
        }
    }

    fn put_cursor(&mut self, at: usize, cx: &mut Context<Self>) {
        self.cursor = self.changes.rows().get(at).copied();
        self.rows.set_follow_mode(FollowMode::Normal);
        let top = self.rows.logical_scroll_top();
        self.rows.scroll_to_reveal_item(at);
        // Not under the name of the file, which stays on the page.
        if at <= top.item_ix && matches!(self.cursor, Some(Row::Line { .. })) {
            self.rows.scroll_by(-FILE_HEIGHT);
        }
        cx.notify();
    }

    fn page(&mut self, step: f32, cx: &mut Context<Self>) {
        let height = self.rows.viewport_bounds().size.height - LINE_HEIGHT * 2. - FILE_HEIGHT;
        let height = height.clamp(LINE_HEIGHT, BEYOND - LINE_HEIGHT * 2.);
        self.rows.set_follow_mode(FollowMode::Normal);
        self.rows.scroll_by(height * step);
        self.cursor = None;
        cx.notify();
    }

    fn next_file(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.changes.files.len();
        let cursor = self.cursor_on_screen();
        let top = match cursor {
            Some(cursor) => cursor,
            None => self.rows.logical_scroll_top().item_ix,
        };
        let current = cursor
            .and_then(|at| self.changes.rows()[at].file())
            .or_else(|| self.file_on_top());
        let next = match current {
            Some(current) if step < 0 => {
                // Its own start first, from further down.
                let start = self.changes.rows_of(current).start;
                let is_at_start = self.cursor == Some(Row::File(current))
                    || self.rows.logical_scroll_top().item_ix <= start;
                current.saturating_sub(usize::from(is_at_start))
            }
            // What is said over a file is not the file yet.
            Some(current) if self.changes.rows_of(current).start > top => current,
            Some(current) => current + 1,
            None => 0,
        };
        if next < count {
            self.go_to_file(next, cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        if held.modified() {
            return;
        }
        let current = self.cursor.and_then(Row::file);
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(ReviewEvent::Left),
            "up" => self.move_cursor(-1, cx),
            "down" => self.move_cursor(1, cx),
            "pageup" => self.page(-1., cx),
            "pagedown" | "space" => self.page(1., cx),
            "home" => {
                self.go_to(0);
                self.cursor = None;
                cx.notify();
            }
            "end" => {
                // Also once the lines that are read for it are there.
                self.rows.set_follow_mode(FollowMode::Tail);
                self.cursor = None;
                cx.notify();
            }
            "n" => self.next_file(1, cx),
            "p" => self.next_file(-1, cx),
            "r" => self.refresh(cx),
            "left" => {
                if let Some(file) = current {
                    self.fold(file, true, cx);
                }
            }
            "right" => {
                if let Some(file) = current {
                    self.fold(file, false, cx);
                }
            }
            "enter" => {
                if let Some(Row::File(file)) = self.cursor {
                    self.fold(file, !self.changes.files[file].folded, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // --------------------------------------------------------------- Drawing

    /// What is compared, how much changed, and what asks for it again.
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = self.look;
        let colors = look.colors;
        let (files, added, removed) = self.changes.totals();
        let refresh = button("refresh-changes", "Refresh", false, look)
            .named(&self.drawn, || "refresh-changes".to_owned())
            .relative()
            .py(px(2.))
            .tooltip(Tip::of(
                "Compare again. It is done each time an agent here ends its turn. (R)".to_owned(),
                look,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx)));
        div()
            .flex_shrink_0()
            .h(px(40.))
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(14.))
            .border_b_1()
            .border_color(colors.line)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(self.compared())),
            )
            .when(files > 0, |header| {
                header.child(counts(added, removed, look).flex_shrink_0())
            })
            .child(div().flex_1())
            .child(refresh)
    }

    /// What is compared with what, in words.
    fn compared(&self) -> String {
        if !self.answered {
            return "Comparing…".to_owned();
        }
        let told = &self.changes.told;
        let (files, _, _) = self.changes.totals();
        let files = match files {
            0 => "Nothing changed".to_owned(),
            1 => "1 file changed".to_owned(),
            _ => format!("{files} files changed"),
        };
        if !self.place.is_attached() {
            return format!("{files} since the last commit");
        }
        let base = match told.base_branch.as_str() {
            "" => "the main working tree",
            branch => branch,
        };
        format!("{files} since it left {base}")
    }

    /// The files, for where there is room for them beside their lines.
    fn files(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let heads = self.heads();
        let colors = self.look.colors;
        div()
            .flex_shrink_0()
            .w(FILES_WIDTH)
            .h_full()
            .border_r_1()
            .border_color(colors.line)
            .py(px(4.))
            .child(
                uniform_list(
                    "changed-files",
                    heads.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .map(|index| this.file_in_list(heads[index], cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.files)
                .size_full(),
            )
    }

    /// The rows that are in the list of files.
    fn heads(&self) -> Vec<Row> {
        let rows = self.changes.rows().iter().copied();
        rows.filter(|row| matches!(row, Row::File(_) | Row::Section { .. }))
            .collect()
    }

    fn file_in_list(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let colors = look.colors;
        let line = div()
            .h(FILES_ROW)
            .w_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.));
        let Some(index) = row.file() else {
            let uncommitted = matches!(row, Row::Section { uncommitted: true });
            return line
                .child(small(section_name(uncommitted)).text_color(colors.dim))
                .into_any_element();
        };
        let file = &self.changes.files[index].file;
        let (directory, name) = split(&file.path);
        let is_current = self.marked == Some(index);
        let is_gone = file.kind == gypaete_client::FileChange::Deleted;
        let extent = match file.extent {
            FileExtent::Lines { added, removed } => counts(added, removed, look),
            FileExtent::Binary | FileExtent::Large => div(),
        };
        line.id(("changed-file", index))
            .cursor_pointer()
            .when(is_current, |line| line.bg(colors.raised))
            .hover(move |style| style.bg(colors.raised))
            .tooltip(Tip::of(file.path.clone(), look))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.go_to_file(index, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .when(is_gone, |name| name.line_through().text_color(colors.dim))
                            .child(SharedString::from(name.to_owned())),
                    )
                    .child(
                        small(directory.trim_end_matches('/').to_owned())
                            .min_w_0()
                            .truncate()
                            .text_color(colors.dim),
                    ),
            )
            .child(extent.flex_shrink_0())
            .into_any_element()
    }

    /// The line a file starts with. It stays at the top of the page while
    /// its lines go by.
    fn file_row(&self, index: usize, line_above: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let colors = look.colors;
        let file = &self.changes.files[index];
        let folded = file.folded;
        let (directory, name) = split(&file.file.path);
        let extent = match file.file.extent {
            FileExtent::Lines { added, removed } => counts(added, removed, look),
            FileExtent::Binary => small("binary").text_color(colors.dim),
            FileExtent::Large => small("large").text_color(colors.dim),
        };
        let words = in_words(&file.file);
        let is_current = self.cursor == Some(Row::File(index));
        let part = format!(
            "change:{}{}",
            if file.file.uncommitted {
                "uncommitted:"
            } else {
                ""
            },
            file.file.path
        );
        div()
            .id(("change", index))
            .named(&self.drawn, || part)
            .relative()
            .w_full()
            .h(FILE_HEIGHT)
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(colors.raised)
            .when(line_above, |row| row.border_t_1())
            .border_b_1()
            .border_color(colors.line)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.cursor = Some(Row::File(index));
                this.fold(index, !folded, cx);
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(12.))
                    .text_color(colors.dim)
                    .child(if folded { "▸" } else { "▾" }),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.dim)
                            .child(SharedString::from(directory.to_owned())),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(name.to_owned())),
                    ),
            )
            .when(!words.is_empty(), |row| {
                row.child(
                    small(words.join(" · "))
                        .min_w_0()
                        .truncate()
                        .text_color(colors.dim),
                )
            })
            .child(div().flex_1())
            .child(extent.flex_shrink_0())
            .when(is_current, |row| row.child(cursor_mark(colors.accent)))
            .into_any_element()
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.changes.rows().get(at).copied() else {
            return div().into_any_element();
        };
        let colors = self.look.colors;
        let aside = |words: String| {
            small(words)
                .px(px(32.))
                .py(px(8.))
                .text_color(colors.dim)
                .into_any_element()
        };
        match row {
            Row::Section { uncommitted } => self.section(uncommitted),
            Row::File(file) => {
                // Two that follow each other have one line between them.
                let after_a_file = at > 0 && matches!(self.changes.rows()[at - 1], Row::File(_));
                self.file_row(file, !after_a_file, cx)
            }
            Row::Line { file, line } => self.line_row(file, line, cx),
            Row::Unread(_) => aside("Reading…".to_owned()),
            Row::Note(file) => aside(self.changes.files[file].note()),
            Row::LeftOut => aside(format!(
                "{} more files changed: too many to be shown here.",
                self.changes.told.left_out
            )),
        }
    }

    fn section(&self, uncommitted: bool) -> AnyElement {
        let colors = self.look.colors;
        let besides = if uncommitted {
            "on the disk, and in no commit yet".to_owned()
        } else {
            status::commits_in_words(self.changes.told.commits)
        };
        div()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(8.))
            .flex()
            .items_baseline()
            .gap(px(10.))
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(px(19.))
                    .child(section_name(uncommitted)),
            )
            .child(small(besides).text_color(colors.dim))
            .into_any_element()
    }

    fn line_row(&self, index: usize, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.look.colors;
        let file = &self.changes.files[index];
        let line = &file.lines[at];
        let row = Row::Line {
            file: index,
            line: at,
        };
        let is_current = self.cursor == Some(row);
        let (sign, text, under) = match line.kind {
            LineChange::Added => ("+", colors.added, Some(colors.added_wash)),
            LineChange::Removed => ("−", colors.removed, Some(colors.removed_wash)),
            LineChange::Context => ("", colors.dim, None),
            LineChange::Hunk | LineChange::Note => ("", colors.dim, Some(colors.raised)),
        };
        div()
            .id(("change-line", (index as u64) << 32 | at as u64))
            .relative()
            .w_full()
            .flex()
            .font_family(self.font_family.clone())
            .text_size(LINE_SIZE)
            .line_height(LINE_HEIGHT)
            .when_some(under, |row, under| row.bg(under))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.cursor = Some(row);
                cx.notify();
            }))
            .children(numbers(file, line, text))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(22.))
                    .text_center()
                    .text_color(text)
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pr(px(12.))
                    .when(sign.is_empty() && under.is_some(), |words| {
                        words.text_color(colors.dim)
                    })
                    .child(match line.kind {
                        LineChange::Hunk => SharedString::from(format!("⋯ {}", line.shown)),
                        _ => line.shown.clone(),
                    }),
            )
            .when(is_current, |row| row.child(cursor_mark(colors.accent)))
            .into_any_element()
    }

    /// What is said where there is nothing to list.
    fn nothing(&self) -> Option<AnyElement> {
        let colors = self.look.colors;
        let words = |title: &'static str, words: String| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .p(px(16.))
                .text_center()
                .child(
                    div()
                        .font_family(TITLE_FONT)
                        .text_size(px(26.))
                        .child(title),
                )
                .child(
                    div()
                        .max_w(px(560.))
                        .text_color(colors.dim)
                        .child(SharedString::from(words)),
                )
                .into_any_element()
        };
        if let Some(reason) = &self.refused {
            return Some(words("The changes cannot be read", format!("{reason}.")));
        }
        if !self.answered || !self.changes.rows().is_empty() {
            return None;
        }
        let besides = match self.changes.told.commits {
            _ if !self.place.is_attached() => {
                "There is nothing here that is not committed.".to_owned()
            }
            0 => "This worktree has no commit of its own, and nothing that is not committed."
                .to_owned(),
            commits => format!(
                "This worktree has {} of its own, without a change to any file.",
                status::commits_in_words(commits)
            ),
        };
        Some(words("Nothing changed", besides))
    }
}

/// What the two parts of the changes are called.
fn section_name(uncommitted: bool) -> &'static str {
    if uncommitted {
        "Not committed"
    } else {
        "Committed"
    }
}

/// The directory of a path, with its last slash, and its name.
fn split(path: &str) -> (&str, &str) {
    let end = path.trim_end_matches('/').rfind('/').map_or(0, |at| at + 1);
    path.split_at(end)
}

/// How many lines came and went: with signs, for who does not tell the
/// colors apart.
fn counts(added: u64, removed: u64, look: Look) -> gpui::Div {
    let colors = look.colors;
    let count = |sign: &str, count: u64, color: Hsla| {
        (count > 0).then(|| small(format!("{sign}{count}")).text_color(color))
    };
    div()
        .flex()
        .gap(px(6.))
        .children(count("+", added, colors.added))
        .children(count("−", removed, colors.removed))
}

/// The numbers of a line, before and after.
fn numbers(file: &File, line: &Line, color: Hsla) -> [gpui::Div; 2] {
    let width = CHARACTER * file.digits().max(3) as f32 + px(10.);
    let is_line = !matches!(line.kind, LineChange::Hunk | LineChange::Note);
    [line.old, line.new].map(|number| {
        div()
            .flex_shrink_0()
            .w(width)
            .pl(px(4.))
            .text_right()
            .text_size(px(12.))
            .text_color(color)
            .when(is_line && number > 0, |column| {
                column.child(SharedString::from(number.to_string()))
            })
    })
}

/// What marks the row the keys are for.
fn cursor_mark(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .bottom_0()
        .w(px(3.))
        .bg(color)
}

impl Render for ReviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.read(cx);
        let colors = self.look.colors;
        let on_top = self.file_on_top();
        let with_files = self.width >= WITH_FILES && !self.changes.rows().is_empty();
        if self.marked != on_top {
            self.marked = on_top;
            // The list of files follows.
            let at = self
                .heads()
                .iter()
                .position(|row| matches!(row, Row::File(file) if Some(*file) == on_top));
            if let Some(at) = at {
                self.files.scroll_to_item(at, ScrollStrategy::Center);
            }
        }
        // The name of the file whose lines are at the top.
        let top = self.rows.logical_scroll_top();
        let pinned = match self.changes.rows().get(top.item_ix) {
            Some(Row::File(_)) if top.offset_in_item > px(0.) => on_top,
            Some(Row::File(_) | Row::Section { .. } | Row::LeftOut) | None => None,
            Some(_) => on_top,
        };
        let pinned = pinned.map(|file| {
            div()
                .id("pinned-file")
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .child(self.file_row(file, false, cx))
        });
        let content = match self.nothing() {
            Some(nothing) => nothing,
            None => div()
                .size_full()
                .flex()
                .when(with_files, |page| page.child(self.files(cx)))
                .child(
                    div()
                        .named(&self.drawn, || "change-rows".to_owned())
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(
                            list(
                                self.rows.clone(),
                                cx.processor(|this, at: usize, _, cx| this.row(at, cx)),
                            )
                            .size_full(),
                        )
                        .children(pinned),
                )
                .into_any_element(),
        };
        div()
            .id("review")
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .line_height(relative(1.3))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
