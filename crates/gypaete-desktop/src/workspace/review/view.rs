//! The changes of a worktree, drawn: the files on the left where there is
//! room, and the lines of all of them one after the other (ADR 0032).
//!
//! Only the rows on the screen are drawn, and the lines of a file are asked
//! for when it comes close to the screen: one request at a time, away from
//! the UI thread.
//!
//! What is not committed is committed from under its heading (ADR 0060).

mod commit;
mod pictures;
mod pull;
mod words;

pub(crate) use pull::HeldPull;
pub(crate) use words::{Face, Held};
pub(in crate::workspace) use words::{mark, said};

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FollowMode,
    FontWeight, Hsla, KeyDownEvent, ListAlignment, ListOffset, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollStrategy, SharedString,
    Subscription, Task, UniformListScrollHandle, Window, div, list, prelude::*, px, relative,
    uniform_list,
};
use gypaete_client::{FileExtent, LineChange, ReadChange};

use super::super::beside::{Extent, SPREAD, UNSPREAD, sign_button};
use super::super::look::{Look, Tip, button, small};
use crate::changes::{Changes, File, Line, Replaced, Row, in_words};
use crate::comments::{self, Comment};
use crate::computers::Daemons;
use crate::describe;
use crate::drawn::{Drawn, Named as _};
use crate::marks::PanelSign;
use crate::places::Place;
use crate::status;
use crate::text_box::{Inks, TextBox, TextBoxEvent};
use crate::theme::{TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::zoom;

/// A tooltip that shows nothing: what is hovered has nothing more to say.
struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReviewEvent {
    /// The user is done with it for now.
    Left,
    /// They are to have all the room, or to give back that of the terminals.
    Spread,
    /// A comment was made, changed or taken back.
    Commented,
    /// The comments are to be handed to the agent, if there is only one.
    Send,
    /// A point of the review in words is to go to its author, with what is
    /// written at the bottom.
    Fix(String),
    /// The user says that a point does not matter, or that it does after all.
    Wave(String, bool),
    /// What is written at the bottom of the review in words is to go to its
    /// author.
    Ask(String),
    /// The worktree is to be merged.
    Merge,
    /// What was committed since is to go to its pull request.
    Push,
}

/// A comment that is being written.
struct Writing {
    id: u64,
    text: Entity<TextBox>,
    _subscription: Subscription,
}

/// The page that shows the changes of one place.
pub(crate) struct ReviewView {
    pub(crate) place: Place,
    /// `None` while the connection to the daemon is lost.
    client: Option<Daemons>,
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
    /// The line of the same file from which lines are selected, up to that
    /// of the cursor.
    from: Option<usize>,
    /// The mouse is held on them.
    dragging: bool,
    writing: Option<Writing>,
    /// The message of a commit of what is not committed.
    commit: commit::Commit,
    /// The review in words, when the worktree is ready (ADR 0059).
    words: words::Words,
    /// The pull request, where its repository is merged by them (ADR 0065).
    pull: pull::Pull,
    rows: ListState,
    /// The zoom its rows were measured with.
    zoom: zoom::Measured,
    files: UniformListScrollHandle,
    /// The file that was marked in the list of files in the last frame.
    marked: Option<usize>,
    focus_handle: FocusHandle,
    font_family: SharedString,
    /// What the window is drawn with, and how wide the page is, as of this
    /// frame.
    look: Look,
    width: Pixels,
    extent: Extent,
    drawn: Drawn,
    /// Whether the summary of what is compared was drawn in its short form.
    summary_shortened: Rc<Cell<bool>>,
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
        client: Option<Daemons>,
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
            from: None,
            dragging: false,
            writing: None,
            commit: commit::Commit::default(),
            words: words::Words::default(),
            pull: pull::Pull::default(),
            rows: ListState::new(0, ListAlignment::Top, BEYOND),
            zoom: zoom::Measured::default(),
            files: UniformListScrollHandle::new(),
            marked: None,
            focus_handle: cx.focus_handle(),
            font_family,
            look,
            width: px(0.),
            extent: Extent::Beside,
            drawn,
            summary_shortened: Rc::default(),
        };
        view.refresh(cx);
        view
    }

    /// Takes how the window is drawn in this frame.
    pub(super) fn fit(&mut self, look: Look, width: Pixels, extent: Extent) {
        self.look = look;
        self.extent = extent;
        if self.width != width {
            // The lines go to the next one elsewhere.
            self.rows.remeasure();
        }
        self.width = width;
    }

    /// Goes on with another connection to the daemon.
    pub(super) fn reconnect(&mut self, client: Daemons, cx: &mut Context<Self>) {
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
        // The lines have other numbers, perhaps.
        self.from = None;
        self.dragging = false;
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
                    this.splice(replaced);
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

    fn splice(&mut self, replaced: Replaced) {
        self.rows.splice(replaced.rows, replaced.by);
    }

    pub(super) fn fold(&mut self, file: usize, folded: bool, cx: &mut Context<Self>) {
        // A box that is folded away could not be come back to.
        if folded {
            self.keep(cx);
        }
        self.rows.set_follow_mode(FollowMode::Normal);
        self.from = None;
        let replaced = self.changes.fold(file, folded);
        self.splice(replaced);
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
        self.from = None;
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
    /// longer on the screen, it goes to the first row that is. When it is
    /// `held`, the lines it goes over are selected: those of one file.
    fn move_cursor(&mut self, step: isize, held: bool, cx: &mut Context<Self>) {
        let rows = self.changes.rows();
        let line = |row: Option<Row>| match row {
            Some(Row::Line { file, line }) => Some((file, line)),
            _ => None,
        };
        let held = line(self.cursor).filter(|_| held);
        let can_be_on = |at: &usize| match (held, rows[*at]) {
            (Some((file, _)), Row::Line { file: other, .. }) => file == other,
            (Some(_), _) => false,
            (None, row) => matches!(row, Row::File(_) | Row::Line { .. } | Row::Comment { .. }),
        };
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
            self.from = held.map(|(_, line)| self.from.unwrap_or(line));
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
            self.rows.scroll_by(-FILE_HEIGHT * self.zoom.factor());
        }
        cx.notify();
    }

    /// The lines a comment would be on: those that are selected, or that of
    /// the cursor.
    fn selected(&self) -> Option<(usize, Range<usize>)> {
        let Some(Row::Line { file, line }) = self.cursor else {
            return None;
        };
        let from = self.from.unwrap_or(line);
        let lines = &self.changes.files.get(file)?.lines;
        let mut selected = from.min(line)..(from.max(line) + 1).min(lines.len());
        // What only says that lines are left out is nothing to comment on.
        let is_line = |at: usize| !matches!(lines[at].kind, LineChange::Hunk | LineChange::Note);
        while !selected.is_empty() && !is_line(selected.start) {
            selected.start += 1;
        }
        while !selected.is_empty() && !is_line(selected.end - 1) {
            selected.end -= 1;
        }
        (!selected.is_empty()).then_some((file, selected))
    }

    // ------------------------------------------------------------ Commenting

    /// Takes the comments that were made here before.
    pub(super) fn set_comments(&mut self, comments: Vec<Comment>, cx: &mut Context<Self>) {
        self.writing = None;
        let replaced = self.changes.set_comments(comments);
        self.splice(replaced);
        cx.notify();
    }

    /// Lets go of comments an agent took in, but for one that is being
    /// written again.
    pub(super) fn let_go_of(&mut self, taken: &[Comment], cx: &mut Context<Self>) {
        let writing = self.writing.as_ref().map(|writing| writing.id);
        let mut left = self.changes.comments().to_vec();
        left.retain(|comment| !taken.contains(comment) || Some(comment.id) == writing);
        let replaced = self.changes.set_comments(left);
        self.changes.edit(writing);
        self.splice(replaced);
        if matches!(self.cursor, Some(row @ Row::Comment { .. }) if !self.changes.rows().contains(&row))
        {
            self.cursor = None;
        }
        cx.emit(ReviewEvent::Commented);
        cx.notify();
    }

    /// What has the keys: the comment that is being written, if one is.
    pub(in crate::workspace) fn focus(&self, cx: &App) -> FocusHandle {
        let typed_into = self.commit.typed_into().or_else(|| self.pull.typed_into());
        match (&self.writing, typed_into) {
            (Some(writing), _) => writing.text.focus_handle(cx),
            (None, Some(message)) => message.focus_handle(cx),
            (None, None) => self.focus_handle.clone(),
        }
    }

    /// Opens a box under the lines that are selected.
    fn comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        let Some((file, lines)) = self.selected() else {
            return;
        };
        let (id, replaced) = self.changes.comment_on(file, lines);
        self.splice(replaced);
        self.write(id, window, cx);
    }

    /// Opens the box of a comment.
    pub(super) fn write(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .writing
            .as_ref()
            .is_some_and(|writing| writing.id != id)
        {
            self.keep(cx);
        }
        let Some(comment) = self.changes.comment(id) else {
            return;
        };
        let words = comment.words.clone();
        let inks = self.inks();
        let text = cx.new(|cx| TextBox::new(&words, "What should be done here?", inks, cx));
        let subscription =
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                TextBoxEvent::Changed => {
                    this.remeasure_comment();
                    cx.notify();
                }
                TextBoxEvent::Done => {
                    this.keep(cx);
                    window.focus(&this.focus_handle, cx);
                }
                TextBoxEvent::Cancelled => {
                    this.give_up(cx);
                    window.focus(&this.focus_handle, cx);
                }
            });
        window.focus(&text.focus_handle(cx), cx);
        self.changes.edit(Some(id));
        self.writing = Some(Writing {
            id,
            text,
            _subscription: subscription,
        });
        self.remeasure_comment();
        if let Some(at) = self.row_of_comment(id) {
            self.rows.set_follow_mode(FollowMode::Normal);
            self.rows.scroll_to_reveal_item(at);
        }
        cx.notify();
    }

    fn row_of_comment(&self, id: u64) -> Option<usize> {
        let is_it = |row: &Row| matches!(row, Row::Comment { id: other, .. } if *other == id);
        self.changes.rows().iter().position(is_it)
    }

    /// The comment that is written takes another height.
    fn remeasure_comment(&mut self) {
        let at = self.writing.as_ref().map(|writing| writing.id);
        if let Some(at) = at.and_then(|id| self.row_of_comment(id)) {
            self.rows.remeasure_items(at..at + 1);
        }
    }

    /// Keeps the comment that is being written, as it is written so far.
    pub(super) fn keep(&mut self, cx: &mut Context<Self>) {
        if let Some(writing) = &self.writing {
            let words = writing.text.read(cx).text().to_owned();
            self.put_away(&words, cx);
        }
    }

    /// Leaves the comment as it was, which is nothing for a new one.
    fn give_up(&mut self, cx: &mut Context<Self>) {
        let writing = self.writing.as_ref().map(|writing| writing.id);
        if let Some(comment) = writing.and_then(|id| self.changes.comment(id)) {
            let words = comment.words.clone();
            self.put_away(&words, cx);
        }
    }

    fn put_away(&mut self, words: &str, cx: &mut Context<Self>) {
        self.remeasure_comment();
        let Some(writing) = self.writing.take() else {
            return;
        };
        let on_it = matches!(self.cursor, Some(Row::Comment { id, .. }) if id == writing.id);
        let at = self.row_of_comment(writing.id);
        self.changes.edit(None);
        let replaced = self.changes.write(writing.id, words);
        self.splice(replaced);
        if on_it && self.changes.comment(writing.id).is_none() {
            let above = at.and_then(|at| self.changes.rows().get(at.checked_sub(1)?));
            self.cursor = above.copied();
        }
        self.from = None;
        cx.emit(ReviewEvent::Commented);
        cx.notify();
    }

    fn page(&mut self, step: f32, cx: &mut Context<Self>) {
        self.from = None;
        let (line, file) = (
            LINE_HEIGHT * self.zoom.factor(),
            FILE_HEIGHT * self.zoom.factor(),
        );
        let height = self.rows.viewport_bounds().size.height - line * 2. - file;
        let height = height.clamp(line, BEYOND - line * 2.);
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

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // What is typed in a comment is for it.
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let held = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        // The other faces have no cursor: the keys are those of the code.
        if self.face().is_some_and(|face| face != Face::Code) {
            if key == "escape" && !held.modified() {
                cx.emit(ReviewEvent::Left);
                cx.stop_propagation();
            }
            return;
        }
        let control = gpui::Modifiers::control();
        let shift = gpui::Modifiers::shift();
        match key {
            "enter" if held == control => cx.emit(ReviewEvent::Send),
            "up" if held == shift => self.move_cursor(-1, true, cx),
            "down" if held == shift => self.move_cursor(1, true, cx),
            _ if held.modified() => return,
            _ => {
                self.on_plain_key(key, window, cx);
                return;
            }
        }
        cx.stop_propagation();
    }

    fn on_plain_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.cursor.and_then(Row::file);
        match key {
            "escape" if self.from.is_some() => {
                self.from = None;
                cx.notify();
            }
            "escape" => cx.emit(ReviewEvent::Left),
            "up" => self.move_cursor(-1, false, cx),
            "down" => self.move_cursor(1, false, cx),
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
            "enter" => match self.cursor {
                Some(Row::File(file)) => {
                    self.fold(file, !self.changes.files[file].folded, cx);
                }
                Some(Row::Comment { id, .. }) => self.write(id, window, cx),
                _ => self.comment(window, cx),
            },
            "c" => self.comment(window, cx),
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
        let shows_pull = self.shows_pull();
        let (words, tip) = if !shows_pull {
            (
                "Refresh",
                "Compare again. It is done each time an agent here ends its turn. (R)",
            )
        } else if self.asks_about_pull() {
            ("Asking GitHub…", "GitHub is being asked")
        } else {
            (
                "Refresh",
                "Ask GitHub again. It is done every five minutes while this window is open, \
                 unless the settings say otherwise",
            )
        };
        let refresh = button("refresh-changes", words, false, look)
            .named(&self.drawn, || "refresh-changes".to_owned())
            .relative()
            .py(px(2.))
            .tooltip(Tip::of(tip.to_owned(), look))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.shows_pull() {
                    this.refresh_pull(cx);
                } else {
                    this.refresh(cx);
                }
            }));
        let faces = self.faces(cx);
        let in_words = self.face().is_some_and(|face| face != Face::Code);
        div()
            .flex_shrink_0()
            .h(px(40.))
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(14.))
            .border_b_1()
            .border_color(colors.line)
            .children(faces)
            .when(!in_words, |header| header.child(self.summary(look)))
            .when(files > 0 && !in_words, |header| {
                header.child(counts(added, removed, look).flex_shrink_0())
            })
            .child(div().flex_1().min_w_0().when(
                !in_words
                    && self.width >= WITH_FILES
                    && files > 0
                    && self.changes.comments().is_empty(),
                |room| {
                    room.child(
                        small("Click a line, or drag over several, to comment on them")
                            .truncate()
                            .text_color(colors.dim),
                    )
                },
            ))
            .when(!in_words || shows_pull, |header| header.child(refresh))
            .child(self.signs(cx))
    }

    /// What gives the changes all the room, or gives it back, and what closes
    /// them.
    fn signs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sign = |sign: PanelSign, words: &'static str, event: ReviewEvent| {
            sign_button(sign, words, &self.drawn, self.look)
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(event.clone())))
        };
        let spread = match self.extent {
            Extent::Beside => Some((PanelSign::Spread, SPREAD)),
            Extent::Whole => Some((PanelSign::Beside, UNSPREAD)),
            Extent::Alone => None,
        };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            // As far from the side as what is under them.
            .mr(px(-8.))
            .children(spread.map(|(it, words)| sign(it, words, ReviewEvent::Spread)))
            .child(sign(
                PanelSign::Close,
                if self.face().is_some() {
                    "Close the review (Ctrl+Shift+D)"
                } else {
                    "Close the changes (Ctrl+Shift+D)"
                },
                ReviewEvent::Left,
            ))
    }

    /// Whether the summary was drawn in its short form.
    #[cfg(test)]
    pub(crate) fn summary_is_shortened(&self) -> bool {
        self.summary_shortened.get()
    }

    /// What is compared with what, in words, and what says only how much
    /// changed, for the room that may be lacking.
    fn summary(&self, look: Look) -> impl IntoElement + use<> {
        let (whole, short) = self.compared();
        let shortened = self.summary_shortened.clone();
        let words = whole.clone().into_element();
        let words = match short {
            Some(short) => words.or_shorter(short, shortened.clone()),
            None => words,
        };
        // The sentence is given where it is not all there.
        let tip = Tip::of(whole.to_string(), look);
        div()
            .id("compared")
            .named(&self.drawn, || "compared".to_owned())
            .min_w_0()
            .truncate()
            .child(words)
            .tooltip(move |window, cx| {
                if shortened.get() {
                    tip(window, cx)
                } else {
                    cx.new(|_| Nothing).into()
                }
            })
    }

    fn compared(&self) -> (Voices, Option<Voices>) {
        if !self.answered {
            return (Voices::ours("Comparing…"), None);
        }
        let told = &self.changes.told;
        let (files, _, _) = self.changes.totals();
        let files = match files {
            0 => "Nothing changed".to_owned(),
            1 => "1 file changed".to_owned(),
            _ => format!("{files} files changed"),
        };
        let short = Some(Voices::ours(&files));
        if !self.place.is_attached() {
            return (
                Voices::ours(format!("{files} since the last commit")),
                short,
            );
        }
        let base = match told.base_branch.as_str() {
            "" => Voices::ours("the main working tree"),
            branch => Voices::theirs(branch),
        };
        (
            Voices::ours(format!("{files} since it left ")).and(base),
            short,
        )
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
            .h(zoom::read(FILES_ROW))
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
            FileExtent::Binary => small("binary").ours().text_color(colors.dim),
            FileExtent::Large => small("large").ours().text_color(colors.dim),
        };
        let mut words = in_words(&file.file);
        let count = self.changes.comments_on(index);
        if count > 0 && folded {
            words.push(comments::in_words(count));
        }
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
            .h(zoom::read(FILE_HEIGHT))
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
            Row::Section { uncommitted } => self.section(uncommitted, cx),
            Row::File(file) => {
                // Two that follow each other have one line between them.
                let after_a_file = at > 0 && matches!(self.changes.rows()[at - 1], Row::File(_));
                self.file_row(file, !after_a_file, cx)
            }
            Row::Line { file, line } => self.line_row(file, line, cx),
            Row::Comment { id, lost, .. } => self.comment_row(id, lost, cx),
            Row::Unread(_) => aside("Reading…".to_owned()),
            Row::Note(file) => aside(self.changes.files[file].note()),
            Row::LeftOut => aside(format!(
                "{} more files changed: too many to be shown here.",
                self.changes.told.left_out
            )),
        }
    }

    fn section(&self, uncommitted: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.look.colors;
        let besides = if uncommitted {
            "on the disk, and in no commit yet".to_owned()
        } else {
            status::commits_in_words(self.changes.told.commits)
        };
        let commit = uncommitted.then(|| self.commit_box(cx)).flatten();
        div()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .font_family(TITLE_FONT)
                            .text_size(zoom::read(px(19.)))
                            .child(section_name(uncommitted)),
                    )
                    .child(small(besides).ours().text_color(colors.dim)),
            )
            .children(commit)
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
        let is_selected = match self.selected() {
            Some((file, lines)) if self.from.is_some() => file == index && lines.contains(&at),
            _ => false,
        };
        let is_current = is_selected || self.cursor == Some(row);
        let (sign, text, under) = match line.kind {
            LineChange::Added => ("+", colors.added, Some(colors.added_wash)),
            LineChange::Removed => ("−", colors.removed, Some(colors.removed_wash)),
            LineChange::Context => ("", colors.dim, None),
            LineChange::Hunk | LineChange::Note => ("", colors.dim, Some(colors.raised)),
        };
        div()
            .id(("change-line", (index as u64) << 32 | at as u64))
            .named(&self.drawn, || format!("change-line:{index}:{at}"))
            .relative()
            .cursor_pointer()
            .group("change-line")
            .w_full()
            .flex()
            .font_family(self.font_family.clone())
            .text_size(zoom::read(LINE_SIZE))
            .line_height(zoom::read(LINE_HEIGHT))
            .when_some(under, |row, under| row.bg(under))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.keep(cx);
                    window.focus(&this.focus_handle, cx);
                    let before = match this.cursor {
                        Some(Row::Line { file, line }) if file == index => Some(line),
                        _ => None,
                    };
                    let before = before.filter(|_| event.modifiers.shift);
                    this.from = Some(before.map_or(at, |line| this.from.unwrap_or(line)));
                    this.cursor = Some(row);
                    this.dragging = true;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let same_file = this.cursor.and_then(Row::file) == Some(index);
                let held = event.pressed_button == Some(MouseButton::Left);
                if this.dragging && held && same_file && this.cursor != Some(row) {
                    this.cursor = Some(row);
                    cx.notify();
                }
            }))
            .children(numbers(file, line, text))
            .child(
                // What a click does is said where the mouse is.
                div()
                    .absolute()
                    .left(px(4.))
                    .invisible()
                    .group_hover("change-line", |mark| mark.visible())
                    .text_color(colors.accent)
                    .font_weight(FontWeight::BOLD)
                    .child("+"),
            )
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
            .when(is_selected, |row| {
                row.child(div().absolute().size_full().bg(colors.accent.opacity(0.12)))
            })
            .when(is_current, |row| row.child(cursor_mark(colors.accent)))
            .into_any_element()
    }

    fn inks(&self) -> Inks {
        let colors = self.look.colors;
        Inks {
            text: colors.text,
            hint: colors.dim,
            cursor: colors.accent,
            selection: colors.accent.opacity(0.25),
        }
    }

    /// A comment, or the box it is written in.
    fn comment_row(&self, id: u64, lost: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.look.colors;
        let Some(comment) = self.changes.comment(id) else {
            return div().into_any_element();
        };
        let written = self.writing.as_ref().filter(|writing| writing.id == id);
        let is_current = matches!(self.cursor, Some(Row::Comment { id: at, .. }) if at == id);
        let place = if lost {
            format!(
                "{}, {} · these lines are not there any more",
                comment.path,
                comment.where_it_is()
            )
        } else {
            let mut place = comment.where_it_is();
            place[..1].make_ascii_uppercase();
            place
        };
        let card = div()
            .id(("comment", id))
            .named(&self.drawn, || format!("comment:{id}"))
            .relative()
            .max_w(px(760.))
            .px(px(14.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(if written.is_some() || is_current {
                colors.accent
            } else {
                colors.line
            })
            .bg(colors.raised)
            .child(small(place).text_color(colors.dim));
        let card = match written {
            Some(writing) => {
                let inks = self.inks();
                writing.text.update(cx, |text, _| text.fit(inks));
                card.child(writing.text.clone())
                    .child(self.under_the_box(!comment.words.is_empty(), cx))
            }
            None => card
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.accent))
                .tooltip(Tip::of("Change it, or delete it".to_owned(), self.look))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.cursor = None;
                    this.from = None;
                    this.write(id, window, cx);
                }))
                .child(div().children(
                    // An empty line takes the height of one.
                    comment.words.lines().map(|line| {
                        div()
                            .min_h(px(18.))
                            .child(SharedString::from(line.to_owned()))
                    }),
                )),
        };
        div()
            .w_full()
            .pl(px(32.))
            .pr(px(18.))
            .py(px(6.))
            .child(card)
            .into_any_element()
    }

    /// What the keys do in the box of a comment, and what the mouse can do.
    fn under_the_box(&self, was_there: bool, cx: &mut Context<Self>) -> gpui::Div {
        let look = self.look;
        let act = |name: &'static str, words: &'static str, main: bool| {
            button(name, words, main, look)
                .named(&self.drawn, || name.to_owned())
                .relative()
                .py(px(2.))
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(4.))
            .child(
                small("Enter adds it, Shift+Enter starts another line")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(look.colors.dim),
            )
            .when(was_there, |row| {
                row.child(act("delete-comment", "Delete", false).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.put_away("", cx);
                        window.focus(&this.focus_handle, cx);
                    },
                )))
            })
            .child(act("leave-comment", "Cancel", false).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.give_up(cx);
                    window.focus(&this.focus_handle, cx);
                },
            )))
            .child(
                act(
                    "keep-comment",
                    if was_there { "Change" } else { "Comment" },
                    true,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.keep(cx);
                    window.focus(&this.focus_handle, cx);
                })),
            )
    }

    /// The mouse was let go: the lines it went over are commented on.
    fn on_mouse_up(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging) {
            self.comment(window, cx);
        }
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
                        .text_size(zoom::read(px(26.)))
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
            .w(zoom::read(width))
            .pl(px(4.))
            .text_right()
            .text_size(zoom::read(px(12.)))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let in_words = self.face().is_some_and(|face| face != Face::Code);
        if !in_words {
            self.read(cx);
        }
        self.zoom.again_if_zoomed(&self.rows, window);
        if self.changes.files.iter().any(|file| file.file.uncommitted) {
            self.prepare_commit(window, cx);
        }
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
        let nothing = if in_words { None } else { self.nothing() };
        let content = match nothing {
            _ if self.shows_pull() => {
                self.prepare_pull(window, cx);
                self.pull_page(cx)
            }
            _ if in_words => {
                self.prepare_words(window, cx);
                self.words(super::super::questions::now_unix_ms(), cx)
            }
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
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
