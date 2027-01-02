//! What shares the window with the terminals (ADR 0036): the changes of a
//! place, the question of an agent (ADR 0046) or what it wrote for the user
//! to read (ADR 0049), one at a time. It
//! is to the right of them, as wide as the user makes it by dragging its
//! edge, or has all the room when it is asked to. A window that is too narrow
//! for both only has it.

use gpui::{
    AnyElement, ClickEvent, Context, Div, DragMoveEvent, EmptyView, FocusHandle, Focusable as _,
    Pixels, Stateful, Window, div, prelude::*,
};

use super::look::{DIVIDER_WIDTH, Ground, Look, TEXT_SIZE, Tip, gold_count, touched};
use super::tabs::{tab_face, tab_label};
use super::{End, Workspace};
use crate::drawn::{Drawn, Named as _};
use crate::marks::{self, PanelSign};
use crate::voices::Voices;
use crate::zoom::{self, px};

/// The least the terminals keep, and the least the side has.
const TERMINALS: Pixels = gpui::px(360.);
const SIDE: Pixels = gpui::px(340.);
/// What the side has of the room when nobody chose.
const SHARE: f32 = 0.5;

/// The edge of what is on the side, while it is dragged.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SideEdge;

/// What can be on the side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// The changes of the place that is shown.
    Changes,
    /// A question: that of the agent that is looked at, or one the user
    /// asked for.
    Questions,
    /// What an agent wrote for the user to read.
    Sheet,
}

/// Where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Extent {
    Beside,
    /// In the place of the terminals, as the user asked.
    Whole,
    /// The same, as there is no room for both.
    Alone,
}

#[derive(Debug, Default)]
pub(crate) struct Beside {
    /// What the user gave the side of the room. `None` for the standard
    /// share.
    pub(crate) share: Option<f32>,
    /// All the room was asked for.
    spread: bool,
    /// The keys are for the side, and not for the terminal next to them.
    pub(super) has_keys: bool,
    /// What there is for both, as of the last frame and without zoom: what
    /// is compared from one frame to the next changes with the zoom too.
    room: Pixels,
}

impl Beside {
    /// What there is for both, on the screen: with the zoom, as the sizes of
    /// the pages it is compared with.
    pub(super) fn room(&self) -> Pixels {
        zoom::exactly(self.room.as_f32())
    }

    pub(super) fn new(share: Option<f32>) -> Self {
        Self {
            share: share.filter(|share| (0.0..=1.0).contains(share)),
            ..Self::default()
        }
    }

    pub(super) fn reset(&mut self) {
        self.spread = false;
        self.has_keys = false;
    }

    pub(super) fn extent(&self) -> Extent {
        if self.room < TERMINALS + SIDE {
            Extent::Alone
        } else if self.spread {
            Extent::Whole
        } else {
            Extent::Beside
        }
    }

    pub(super) fn is_whole(&self) -> bool {
        self.extent() != Extent::Beside
    }

    /// How wide the side is on the screen.
    pub(super) fn width(&self) -> Pixels {
        (self.unzoomed() * zoom::factor()).round()
    }

    fn unzoomed(&self) -> Pixels {
        if self.is_whole() {
            return self.room;
        }
        let wanted = self.room * self.share.unwrap_or(SHARE);
        wanted.clamp(SIDE, self.room - TERMINALS).round()
    }

    /// Follows the pointer, which has the edge that far from the right.
    fn drag(&mut self, width: Pixels) {
        if self.is_whole() {
            return;
        }
        let width = zoom::without(width).clamp(SIDE, self.room - TERMINALS);
        self.share = Some(width / self.room);
    }
}

impl Workspace {
    /// What is on the right side, if anything is.
    pub(crate) fn side(&self) -> Option<Side> {
        if self.in_page() {
            None
        } else if self.questions.panel.is_some() {
            Some(Side::Questions)
        } else if self.sheet_shown().is_some() {
            Some(Side::Sheet)
        } else {
            self.review().map(|_| Side::Changes)
        }
    }

    /// Whether it is shown in the place of the terminals.
    pub(crate) fn is_side_whole(&self) -> bool {
        self.side().is_some() && self.beside.is_whole()
    }

    /// Whether what is typed is for it.
    pub(crate) fn keys_are_for_side(&self) -> bool {
        self.side().is_some() && (self.beside.is_whole() || self.beside.has_keys)
    }

    /// Whether something else is in the place of the terminals.
    pub(crate) fn is_covered(&self) -> bool {
        self.in_page() || self.is_side_whole()
    }

    /// Leaves the window to the terminals. The next time, what is opened is
    /// beside them.
    pub(super) fn leave_side(&mut self) {
        self.reviews.open = false;
        self.questions.picked_away();
        self.sheets.close();
        self.beside.reset();
    }

    /// The same for the user, who goes on with the terminal. A question
    /// that is closed is not answered, and what was under it comes back.
    pub(crate) fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.side() {
            Some(Side::Questions) => return self.dismiss_question(window, cx),
            Some(Side::Sheet) => return self.close_sheet(window, cx),
            _ => {}
        }
        self.leave_side();
        self.show_selection(window, cx);
    }

    /// Lets a terminal be seen: what is on the side stays where there is
    /// room for both.
    pub(super) fn make_way(&mut self) {
        self.beside.reset();
        if self.beside.is_whole() {
            self.leave_side();
        }
    }

    /// Gives what is on the side all the room, or has it go back to the right
    /// of the terminals, which have the keys then.
    pub(crate) fn spread_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.beside.spread = !self.beside.spread;
        self.beside.has_keys = false;
        self.show_selection(window, cx);
    }

    /// What has the keys on the side, when they are for it.
    pub(super) fn focus_of_side(&self, cx: &Context<Self>) -> Option<FocusHandle> {
        if !self.keys_are_for_side() {
            return None;
        }
        match self.side()? {
            Side::Changes => Some(self.review()?.read(cx).focus(cx)),
            Side::Questions => Some(self.questions.focus(cx)),
            Side::Sheet => Some(self.sheets.focus()),
        }
    }

    /// Takes the room there is in this frame, and who has the keys: a click
    /// gives them to what it is on.
    pub(crate) fn note_the_room(
        &mut self,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_the_keys_of_conversation(window, cx);
        let was_whole = self.is_side_whole();
        let was_alone = self.beside.extent() == Extent::Alone;
        self.beside.room = zoom::without(room);
        // A question opens by itself only where it covers no terminal.
        if was_alone != (self.beside.extent() == Extent::Alone) {
            cx.defer_in(window, |this, window, cx| this.show_selection(window, cx));
        }
        let is_focused = match self.side() {
            None => return,
            Some(Side::Changes) => {
                let view = self.review().map(|view| view.read(cx).focus(cx));
                view.is_some_and(|focus| focus.is_focused(window))
            }
            Some(Side::Questions) => self.questions.note_focus(window, cx),
            Some(Side::Sheet) => self.sheets.is_focused(window),
        };
        let terminal = self.shown_view();
        let is_typed_into = terminal.is_some_and(|view| view.focus_handle(cx).is_focused(window));
        if is_focused {
            self.beside.has_keys = true;
        } else if is_typed_into {
            self.beside.has_keys = false;
        }
        // The terminal that had the keys went under it.
        if !was_whole && self.is_side_whole() && is_typed_into {
            cx.defer_in(window, |this, window, cx| this.show_selection(window, cx));
        }
    }

    pub(crate) fn drag_side_edge(
        &mut self,
        event: &DragMoveEvent<SideEdge>,
        cx: &mut Context<Self>,
    ) {
        let width = event.bounds.right() - event.event.position.x;
        // On the page of a project, what is beside it is a conversation.
        if self.project_shown().is_some() {
            self.drag_conversation(width);
        } else {
            self.beside.drag(width);
        }
        cx.notify();
    }

    /// The page of what is on the side.
    pub(super) fn side_page(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = match self.side()? {
            Side::Changes => self.review_page(look, cx),
            Side::Questions => Some(self.questions_page(look, cx)),
            Side::Sheet => self.sheet_page(look, cx),
        }?;
        Some(
            div()
                .size_full()
                .text_size(TEXT_SIZE)
                .child(page)
                .into_any_element(),
        )
    }

    /// The same to the right of the terminals, when that is where it is.
    pub(super) fn side_beside(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self.is_side_whole() {
            return None;
        }
        let page = self.side_page(look, cx)?;
        let colors = look.colors;
        let edge = div()
            .id("side-edge")
            .named(&self.drawn, || "side-edge".to_owned())
            .absolute()
            .occlude()
            .top_0()
            .left(-(DIVIDER_WIDTH / 2.).round())
            .h_full()
            .w(DIVIDER_WIDTH)
            .cursor_col_resize()
            .hover(move |style| style.bg(colors.accent.opacity(0.35)))
            .on_drag(SideEdge, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.beside.share = None;
                    cx.notify();
                }
            }));
        Some(
            div()
                .named(&self.drawn, || "side".to_owned())
                .relative()
                .flex_shrink_0()
                .w(self.beside.width())
                .h_full()
                .border_l_1()
                .border_color(colors.line)
                .child(page)
                .child(edge),
        )
    }

    /// The tab of what can be on the side, before those of the sessions:
    /// the changes, and the gold button of a question that is not shown.
    /// `name` is what the tests call it, `group` what lights up under the
    /// pointer.
    pub(super) fn side_tab(
        &self,
        side: Side,
        narrow: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let ready = side == Side::Changes && self.end_of(&self.place) == Some(End::Ready);
        let (name, words, tip) = match side {
            Side::Changes if ready => (
                "changes",
                "Review",
                "What it does, in words, and its code (Ctrl+Shift+D)",
            ),
            Side::Changes => (
                "changes",
                "Changes",
                "What changed here, file by file (Ctrl+Shift+D)",
            ),
            Side::Questions => (
                "question",
                "Question",
                "What its agent asks you (Ctrl+Shift+Q)",
            ),
            Side::Sheet => ("sheet", "Sheet", "What its agent wrote for you to read"),
        };
        let is_open = self.side() == Some(side);
        let shown = is_open && self.is_side_whole();
        // A question that waits is gold, as what waits for the user is.
        let waits = side == Side::Questions;
        let mut ground = Ground::of(shown, waits, &colors);
        let dot = ground.text;
        if is_open {
            // As a tab that shares the screen with the one that has the keys.
            ground.border = colors.accent;
        }
        let count = match side {
            Side::Changes | Side::Sheet => 0,
            Side::Questions => self.selected().map_or(0, |session| {
                self.open_questions_where(|known| known.session.as_ref() == Some(session))
            }),
        };
        div()
            .id(name)
            .named(&self.drawn, || name.to_owned())
            .group(name)
            .flex_shrink_0()
            .h_full()
            .px(px(2.))
            .flex()
            .items_center()
            .cursor_pointer()
            .tooltip(Tip::of(tip.to_owned(), look))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| match side {
                    Side::Changes => this.toggle_review(window, cx),
                    Side::Questions => this.toggle_questions(window, cx),
                    Side::Sheet => this.toggle_sheet(window, cx),
                }),
            )
            .child(
                tab_face(&ground, narrow, look)
                    .when(!shown, |face| {
                        face.group_hover(name, move |style| {
                            style.border_color(colors.accent.opacity(0.45))
                        })
                    })
                    .child(tab_label(Voices::ours(words), shown || waits))
                    // Something it never showed.
                    .when(side == Side::Sheet && self.has_new_sheet(), |face| {
                        face.child(
                            div()
                                .named(&self.drawn, || "new-sheet".to_owned())
                                .relative()
                                .mt(px(-9.))
                                .ml(px(-5.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(dot),
                        )
                    })
                    // A review it never showed as it is.
                    .when(ready && self.has_unseen_words(&self.place), |face| {
                        face.child(
                            div()
                                .named(&self.drawn, || "new-review".to_owned())
                                .relative()
                                .mt(px(-9.))
                                .ml(px(-5.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(colors.gold),
                        )
                    })
                    .children((count > 1).then(|| gold_count(count, look))),
            )
    }

    /// What gives a page on the side all the room, or gives it back, and
    /// what closes it.
    pub(super) fn side_signs(
        &self,
        close: &'static str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let spread = match self.beside.extent() {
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
            .children(spread.map(|(sign, tip)| {
                sign_button(sign, tip, &self.drawn, look).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.spread_side(window, cx);
                    },
                ))
            }))
            .child(
                sign_button(PanelSign::Close, close, &self.drawn, look).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.close_side(window, cx);
                    },
                )),
            )
    }
}

/// What the buttons of a page on the side say.
pub(super) const SPREAD: &str = "Use all the room (Ctrl+Shift+F)";
pub(super) const UNSPREAD: &str = "Show beside the terminal (Ctrl+Shift+F)";

/// A button of a page that is on the side, which is a sign alone.
pub(super) fn sign_button(
    sign: PanelSign,
    tip: &'static str,
    drawn: &Drawn,
    look: Look,
) -> Stateful<Div> {
    let colors = look.colors;
    div()
        .id(sign.name())
        .named(drawn, || sign.name().to_owned())
        .relative()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(touched(&colors)))
        .tooltip(Tip::of(tip.to_owned(), look))
        .child(marks::panel_sign(sign, colors.dim))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_side_shares_the_room_and_has_all_of_it_when_it_is_small() {
        let mut beside = Beside::new(None);
        beside.room = px(1400.);
        assert_eq!(
            (beside.extent(), beside.width()),
            (Extent::Beside, px(700.))
        );
        beside.drag(px(500.));
        assert_eq!(beside.width(), px(500.));
        // Neither is dragged to nothing.
        beside.drag(px(10.));
        assert_eq!(beside.width(), SIDE);
        beside.drag(px(5000.));
        assert_eq!(beside.width(), px(1400.) - TERMINALS);
        beside.room = px(699.);
        assert_eq!((beside.extent(), beside.width()), (Extent::Alone, px(699.)));
        beside.room = px(1400.);
        beside.spread = true;
        assert_eq!(
            (beside.extent(), beside.width()),
            (Extent::Whole, px(1400.))
        );
        // The next time they are beside, as wide as they were made.
        beside.reset();
        assert_eq!(beside.width(), px(1400.) - TERMINALS);
        assert_eq!(Beside::new(Some(f32::NAN)).share, None);
    }
}
