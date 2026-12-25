//! What agents write for the user to read (ADR 0049): a sheet beside the
//! terminal of its agent, drawn as a question is, without gold. The daemon
//! keeps the sheets with the questions; the window tells it which were seen.
//!
//! A sheet opens by itself when it is the last of the agent that is looked
//! at and was never seen. It gives way to a question, which comes first, and
//! to the changes, behind which it waits. The user opens it with "Sheet", in
//! the bar above the terminal.

use std::collections::HashSet;

use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, SharedString, Window, div, prelude::*, px,
    relative,
};
use gypaete_client::{Document, SessionId, Sheet};

use super::Workspace;
use super::beside::{Extent, Side, sign_button};
use super::look::Look;
use super::questions::{HEADER_HEIGHT, TEXT_WIDTH};
use crate::describe;
use crate::drawn::Named as _;
use crate::marks::{self, PanelSign};
use crate::prose::{self, Block, Selectable};
use crate::theme::TITLE_FONT;

pub(super) struct Sheets {
    /// The sheet on the side, until it is closed or another agent is looked
    /// at. It is under the question of its agent, when there is one.
    open: Option<u64>,
    /// The user opened it: it is over the question of its agent, which
    /// waits behind its gold button.
    picked: bool,
    /// Who told the open one, and its title: one told again under it takes
    /// its place.
    open_is: Option<(Option<SessionId>, String)>,
    /// The session that was looked at the last time.
    looked_at: Option<SessionId>,
    /// Those the daemon was told were seen, before its list says so.
    told_seen: HashSet<u64>,
    /// The text of the sheet that is shown.
    shown: Option<Shown>,
    /// The sheets of closed sessions are listed, under the pill.
    pub(super) unfolded: bool,
    selectable: Selectable,
    focus_handle: FocusHandle,
}

struct Shown {
    id: u64,
    /// Its Markdown and its blocks; `None` until the daemon gave it.
    text: Option<Result<(String, Vec<Block>), String>>,
}

impl Sheets {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            open: None,
            picked: false,
            open_is: None,
            looked_at: None,
            told_seen: HashSet::new(),
            shown: None,
            unfolded: false,
            selectable: Selectable::default(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Whether the user opened a sheet, which a question that opens by
    /// itself does not cover.
    pub(super) fn is_picked(&self) -> bool {
        self.picked && self.open.is_some()
    }

    /// The question the user asked for comes over it.
    pub(super) fn give_way(&mut self) {
        self.picked = false;
    }

    /// Leaves the side to something else: the sheet is behind its button.
    pub(super) fn close(&mut self) {
        self.open = None;
        self.picked = false;
    }

    pub(super) fn focus(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }
}

impl Workspace {
    // ----------------------------------------------------- What is listed

    fn sheet(&self, id: u64) -> Option<&Sheet> {
        let sheets = self.questions.list.sheets.iter();
        sheets.into_iter().find(|sheet| sheet.id == id)
    }

    /// The sheets of a session, in the order they were told.
    fn sheets_of<'a>(&'a self, session: &'a SessionId) -> impl Iterator<Item = &'a Sheet> {
        let sheets = self.questions.list.sheets.iter();
        sheets.filter(move |sheet| sheet.session.as_ref() == Some(session))
    }

    /// The last sheet of the agent that is looked at.
    fn last_sheet(&self) -> Option<&Sheet> {
        self.sheets_of(self.selected()?).last()
    }

    fn is_new(&self, sheet: &Sheet) -> bool {
        sheet.seen_unix_ms.is_none() && !self.sheets.told_seen.contains(&sheet.id)
    }

    /// Whether the agent that is looked at told something: "Sheet" is in
    /// the bar then.
    pub(super) fn has_sheet_tab(&self) -> bool {
        self.last_sheet().is_some()
    }

    /// Whether what it told last was never seen: "Sheet" has a dot then.
    pub(super) fn has_new_sheet(&self) -> bool {
        self.last_sheet().is_some_and(|sheet| self.is_new(sheet))
    }

    /// The sheets of sessions that were closed, with what is over in the
    /// list of all that waits.
    pub(super) fn sheets_left(&self) -> impl Iterator<Item = &Sheet> {
        let sheets = self.questions.list.sheets.iter();
        sheets.filter(|sheet| {
            let session = sheet.session.as_ref();
            session.is_none_or(|session| self.session(session).is_none())
        })
    }

    // ------------------------------------------------------ What is shown

    /// The sheet that is on the side: the one that is open, when no question
    /// is over it.
    pub(crate) fn sheet_shown(&self) -> Option<u64> {
        let open = self.sheets.open.filter(|id| self.sheet(*id).is_some());
        open.filter(|_| !self.in_settings && self.questions.panel.is_none())
    }

    /// Brings the open sheet in line with what is looked at and with the
    /// list, before the question of the panel is chosen.
    pub(super) fn follow_sheets(&mut self) {
        let looked_at = self.selected().cloned();
        if looked_at != self.sheets.looked_at {
            self.sheets.looked_at = looked_at;
            self.sheets.close();
        }
        // One that is told again under its title takes its place.
        if let Some(open) = self.sheets.open {
            match self.sheet(open) {
                Some(sheet) => {
                    self.sheets.open_is = Some((sheet.session.clone(), sheet.title.clone()));
                }
                None => {
                    let is = self.sheets.open_is.as_ref();
                    let again = is.and_then(|(session, title)| {
                        let sheets = self.questions.list.sheets.iter();
                        let mut same = sheets
                            .filter(|sheet| sheet.session == *session && sheet.title == *title);
                        same.next_back().map(|sheet| sheet.id)
                    });
                    self.sheets.open = again;
                }
            }
        }
        if self.sheets.open.is_some() {
            return;
        }
        let is_away =
            self.in_settings || self.changes_are_open() || self.beside.extent() == Extent::Alone;
        let new = self.last_sheet().filter(|sheet| self.is_new(sheet));
        if let Some(new) = new.filter(|_| !is_away) {
            self.sheets.open = Some(new.id);
        }
    }

    /// Once the question of the panel is chosen: the text of the sheet that
    /// is shown, and the daemon told that it is seen.
    pub(super) fn attend_sheet(
        &mut self,
        shown_before: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.sheet_shown();
        if id != shown_before && id.is_some() {
            // The terminal keeps the keys, when there is one beside it.
            self.beside.has_keys = self.shown_view().is_none();
        }
        let Some(id) = id else {
            return;
        };
        if self
            .sheets
            .shown
            .as_ref()
            .is_none_or(|shown| shown.id != id)
        {
            self.read_sheet(id, window, cx);
        }
        self.see_sheet(window, cx);
    }

    /// Tells the daemon that the sheet on the side is seen, once it is on
    /// the screen of the window the user is in.
    pub(super) fn see_sheet(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.sheet_shown() else {
            return;
        };
        let is_new = self.sheet(id).is_some_and(|sheet| self.is_new(sheet));
        if !is_new || !window.is_window_active() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.sheets.told_seen.insert(id);
        // A daemon that does not hear it says it is new to the next window.
        cx.background_spawn(async move { client.seen_sheets(vec![id]) })
            .detach();
    }

    fn read_sheet(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.sheets.shown = Some(Shown { id, text: None });
        self.sheets.selectable.clear();
        let reading = cx.background_spawn(async move {
            let document = client.read_document(id);
            document.map(|Document { text, .. }| {
                let blocks = prose::parse(&text);
                (text, blocks)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                let shown = this.sheets.shown.as_mut();
                if let Some(shown) = shown.filter(|shown| shown.id == id) {
                    shown.text = Some(read.map_err(|error| describe(&error)));
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------ Opening, moving

    /// Shows a sheet, over the question of its agent if it asks something.
    fn show_sheet(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.in_settings = false;
        self.questions.overview = false;
        self.questions.picked_away();
        self.sheets.open = Some(id);
        self.sheets.picked = true;
        self.show_selection(window, cx);
    }

    /// "Sheet": the last sheet of the agent that is looked at, shown or
    /// closed.
    pub(super) fn toggle_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side() == Some(Side::Sheet) {
            self.close_sheet(window, cx);
        } else if let Some(id) = self.last_sheet().map(|sheet| sheet.id) {
            self.show_sheet(id, window, cx);
        }
    }

    /// Closes the sheet. It stays behind "Sheet", and does not open by
    /// itself again until its agent tells something new.
    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sheets.close();
        self.beside.reset();
        self.show_selection(window, cx);
    }

    /// Goes to a sheet of the list of all that waits: beside what is shown,
    /// as its session is closed.
    pub(super) fn go_to_sheet(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.sheet(id).and_then(|sheet| sheet.session.clone());
        if let Some(session) = session.filter(|session| self.session(session).is_some()) {
            self.select(session, window, cx);
        }
        self.show_sheet(id, window, cx);
    }

    /// Shows the sheet of the same agent before or after the one that is
    /// shown.
    fn step_sheet(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ids, at)) = self.place_of_sheet() else {
            return;
        };
        let next = at.checked_add_signed(step);
        if let Some(id) = next.and_then(|next| ids.get(next)) {
            self.show_sheet(*id, window, cx);
        }
    }

    /// The sheets of the agent of the one that is shown, and where it is
    /// among them.
    fn place_of_sheet(&self) -> Option<(Vec<u64>, usize)> {
        let id = self.sheet_shown()?;
        let session = self.sheet(id)?.session.clone();
        let sheets = self.questions.list.sheets.iter();
        let ids: Vec<u64> = sheets
            .filter(|sheet| sheet.session == session)
            .map(|sheet| sheet.id)
            .collect();
        let at = ids.iter().position(|known| *known == id)?;
        Some((ids, at))
    }

    /// Copies what is selected, or else all of the sheet as it was written.
    fn copy_sheet(&mut self, all: bool, cx: &mut Context<Self>) {
        let selected = (!all).then(|| self.sheets.selectable.text()).flatten();
        let shown = self.sheets.shown.as_ref();
        let written = shown.and_then(|shown| match &shown.text {
            Some(Ok((text, _))) => Some(text.clone()),
            _ => None,
        });
        if let Some(text) = selected.or(written.filter(|_| all)) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_sheet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        match keystroke.key.as_str() {
            "escape" if !keystroke.modifiers.modified() => self.close_sheet(window, cx),
            "c" if keystroke.modifiers == gpui::Modifiers::control() => self.copy_sheet(false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // ------------------------------------------------------------- Drawing

    /// The sheet that is shown, with who wrote it and what closes it.
    pub(super) fn sheet_page(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.sheet_shown()?;
        let sheet = self.sheet(id)?;
        let colors = look.colors;
        Some(
            div()
                .id("sheet-page")
                .size_full()
                .flex()
                .flex_col()
                .bg(colors.background)
                .line_height(relative(1.35))
                .track_focus(&self.sheets.focus_handle)
                .on_key_down(cx.listener(Self::on_sheet_key))
                .child(self.sheet_header(sheet, look, cx))
                .child(self.sheet_body(sheet, look, cx))
                .into_any_element(),
        )
    }

    fn sheet_header(
        &self,
        sheet: &Sheet,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let name = self.name_of_origin(&sheet.repository, &sheet.worktree, false);
        let steps = self.place_of_sheet().and_then(|(ids, at)| {
            self.one_of(
                ["previous-sheet", "next-sheet"],
                at,
                ids.len(),
                Self::step_sheet,
                look,
                cx,
            )
        });
        let copy = sign_button(PanelSign::Copy, "Copy all of it", &self.drawn, look)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_sheet(true, cx)));
        div()
            .flex_shrink_0()
            .h(HEADER_HEIGHT)
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(colors.raised)
            .border_b_1()
            .border_color(colors.line)
            .child(div().flex_shrink_0().child(marks::page(colors.dim)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(px(17.))
                    .child(SharedString::from(format!("{name} explains"))),
            )
            .children(steps)
            .child(div().flex_shrink_0().mr(px(-6.)).child(copy))
            .child(self.side_signs("Close the sheet", look, cx))
    }

    fn sheet_body(
        &self,
        sheet: &Sheet,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let selectable = &self.sheets.selectable;
        selectable.begin();
        let inks = prose::Inks {
            selectable: Some((selectable, colors.accent.opacity(0.25))),
            ..self.prose_inks(look)
        };
        let said = |words: String| {
            div()
                .pt(px(8.))
                .text_color(colors.dim)
                .child(SharedString::from(words))
                .into_any_element()
        };
        let shown = self
            .sheets
            .shown
            .as_ref()
            .filter(|shown| shown.id == sheet.id);
        let text: Vec<AnyElement> = match shown.and_then(|shown| shown.text.as_ref()) {
            None => vec![said("Reading…".to_owned())],
            Some(Err(reason)) => vec![said(format!("It cannot be read: {reason}."))],
            Some(Ok((_, blocks))) => {
                let blocks = blocks.iter().enumerate();
                blocks
                    .map(|(index, block)| prose::block(index, block, inks))
                    .collect()
            }
        };
        let place = self.name_of_origin(&sheet.repository, &sheet.worktree, true);
        let origin = self.origin(
            place,
            &sheet.agent,
            sheet.session.as_ref(),
            sheet.told_unix_ms,
            look,
            cx,
        );
        let release = |this: &mut Self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>| {
            this.sheets.selectable.release();
        };
        div().flex_1().min_h_0().bg(colors.raised).child(
            div()
                .id(("sheet", sheet.id))
                .named(&self.drawn, || "sheet-text".to_owned())
                .size_full()
                .overflow_y_scroll()
                .px(px(20.))
                .py(px(14.))
                .cursor_text()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        window.focus(&this.sheets.focus_handle, cx);
                        this.beside.has_keys = true;
                        this.sheets.selectable.press(event.position);
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    if event.dragging() && this.sheets.selectable.drag(event.position) {
                        cx.notify();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(release))
                .on_mouse_up_out(MouseButton::Left, cx.listener(release))
                .child(
                    div()
                        .max_w(TEXT_WIDTH)
                        .pb(px(24.))
                        .child(origin)
                        .child(
                            div()
                                .pt(px(2.))
                                .pb(px(8.))
                                .font_family(TITLE_FONT)
                                .text_size(px(21.))
                                .line_height(relative(1.25))
                                .child(SharedString::from(sheet.title.clone())),
                        )
                        .children(text),
                ),
        )
    }

    /// The sheet the side shows, if it is there.
    #[cfg(test)]
    pub(crate) fn sheet_on_side(&self) -> Option<u64> {
        self.sheet_shown()
            .filter(|_| self.side() == Some(Side::Sheet))
    }

    /// What is selected of it.
    #[cfg(test)]
    pub(crate) fn sheet_selection(&self) -> Option<String> {
        self.sheets.selectable.text()
    }
}
