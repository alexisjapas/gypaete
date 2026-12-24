//! How the changes share the window with the terminals (ADR 0036): to the
//! right of them, as wide as the user makes them by dragging their edge, or
//! with all the room when they are asked to have it. A window that is too
//! narrow for both only has them.

use gpui::{ClickEvent, Context, DragMoveEvent, EmptyView, Pixels, Window, div, prelude::*, px};

use super::super::Workspace;
use super::super::look::{DIVIDER_WIDTH, Look};
use crate::drawn::Named as _;

/// The least the terminals keep, and the least the changes have.
const TERMINALS: Pixels = px(360.);
const CHANGES: Pixels = px(340.);
/// What the changes have of the room when nobody chose.
const SHARE: f32 = 0.5;

/// The edge of the changes, while it is dragged.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReviewEdge;

/// Where the changes are.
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
    /// What the user gave the changes of the room. `None` for the standard
    /// share.
    pub(crate) share: Option<f32>,
    /// All the room was asked for.
    spread: bool,
    /// The keys are for the changes, and not for the terminal next to them.
    pub(super) has_keys: bool,
    /// What there is for both, as of the last frame.
    room: Pixels,
}

impl Beside {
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
        if self.room < TERMINALS + CHANGES {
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

    /// How wide the changes are.
    pub(super) fn width(&self) -> Pixels {
        if self.is_whole() {
            return self.room;
        }
        let wanted = self.room * self.share.unwrap_or(SHARE);
        wanted.clamp(CHANGES, self.room - TERMINALS).round()
    }

    /// Follows the pointer, which has the edge that far from the right.
    fn drag(&mut self, width: Pixels) {
        if self.is_whole() {
            return;
        }
        let width = width.clamp(CHANGES, self.room - TERMINALS);
        self.share = Some(width / self.room);
    }
}

impl Workspace {
    /// Whether the changes are shown in the place of the terminals.
    pub(crate) fn is_review_whole(&self) -> bool {
        self.review().is_some() && self.reviews.beside.is_whole()
    }

    /// Whether what is typed is for the changes.
    pub(crate) fn keys_are_for_review(&self) -> bool {
        self.review().is_some() && (self.reviews.beside.is_whole() || self.reviews.beside.has_keys)
    }

    /// Gives the changes all the room, or has them go back to the right of
    /// the terminals, which have the keys then.
    pub(crate) fn spread_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let beside = &mut self.reviews.beside;
        beside.spread = !beside.spread;
        beside.has_keys = false;
        self.show_selection(window, cx);
    }

    /// Takes the room there is in this frame, and who has the keys: a click
    /// gives them to what it is on.
    pub(crate) fn note_the_room(
        &mut self,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_whole = self.is_review_whole();
        self.reviews.beside.room = room;
        let Some(view) = self.review() else {
            return;
        };
        let is_focused = view.read(cx).focus(cx).is_focused(window);
        let terminal = self.shown_view();
        let is_typed_into =
            terminal.is_some_and(|view| view.read(cx).focus_handle.is_focused(window));
        if is_focused {
            self.reviews.beside.has_keys = true;
        } else if is_typed_into {
            self.reviews.beside.has_keys = false;
        }
        // The terminal that had the keys went under them.
        if !was_whole && self.is_review_whole() && is_typed_into {
            cx.defer_in(window, |this, window, cx| this.show_selection(window, cx));
        }
    }

    pub(crate) fn drag_review_edge(
        &mut self,
        event: &DragMoveEvent<ReviewEdge>,
        cx: &mut Context<Self>,
    ) {
        let width = event.bounds.right() - event.event.position.x;
        self.reviews.beside.drag(width);
        cx.notify();
    }

    /// The changes to the right of the terminals, when that is where they
    /// are.
    pub(in crate::workspace) fn review_beside(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self.is_review_whole() {
            return None;
        }
        let page = self.review_page(look, cx)?;
        let colors = look.colors;
        let edge = div()
            .id("review-edge")
            .named(&self.drawn, || "review-edge".to_owned())
            .absolute()
            .occlude()
            .top_0()
            .left(-(DIVIDER_WIDTH / 2.).round())
            .h_full()
            .w(DIVIDER_WIDTH)
            .cursor_col_resize()
            .hover(move |style| style.bg(colors.accent.opacity(0.35)))
            .on_drag(ReviewEdge, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.reviews.beside.share = None;
                    cx.notify();
                }
            }));
        Some(
            div()
                .named(&self.drawn, || "review-beside".to_owned())
                .relative()
                .flex_shrink_0()
                .w(self.reviews.beside.width())
                .h_full()
                .border_l_1()
                .border_color(colors.line)
                .child(page)
                .child(edge),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changes_share_the_room_and_have_all_of_it_when_it_is_small() {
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
        assert_eq!(beside.width(), CHANGES);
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
