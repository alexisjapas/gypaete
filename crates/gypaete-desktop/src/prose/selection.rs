//! Selecting prose with the mouse, and copying it (ADR 0047).
//!
//! Each run of words that is drawn is a piece, in the order of the text: a
//! paragraph, an item, a cell of a table, a block of code. What is selected
//! goes from a place in one piece to a place in another, and is drawn by
//! each piece as the part of it that is in between. The pieces are those of
//! the last frame: the mouse acts on what it was over.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{Pixels, Point, TextLayout};

/// What can be selected in a page of prose, and what is. Clones share it:
/// the view keeps one, and what it draws registers its pieces in it.
#[derive(Clone, Default)]
pub(crate) struct Selectable(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    pieces: Vec<Piece>,
    /// Where the press was, and where the pointer is since.
    anchor: Option<Spot>,
    head: Option<Spot>,
    dragging: bool,
}

struct Piece {
    text: String,
    layout: TextLayout,
    /// What is between it and the next, once copied.
    after: &'static str,
}

/// A place in the text: a piece, and a byte of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Spot {
    piece: usize,
    at: usize,
}

/// What is between a piece and the next, once copied.
pub(crate) const BETWEEN_BLOCKS: &str = "\n\n";
pub(crate) const BETWEEN_LINES: &str = "\n";
pub(crate) const BETWEEN_CELLS: &str = "\t";

impl Selectable {
    /// Forgets the pieces of the frame before: those that are drawn now
    /// take their place. What is selected stays, as places in them.
    pub(crate) fn begin(&self) {
        self.0.borrow_mut().pieces.clear();
    }

    /// Forgets what is selected, as when the text is another one.
    pub(crate) fn clear(&self) {
        let mut state = self.0.borrow_mut();
        state.anchor = None;
        state.head = None;
        state.dragging = false;
    }

    /// The part of the next piece that is selected, before it is drawn.
    pub(crate) fn next_selected(&self, length: usize) -> Option<Range<usize>> {
        let state = self.0.borrow();
        let piece = state.pieces.len();
        let (start, end) = state.ends()?;
        if piece < start.piece || piece > end.piece {
            return None;
        }
        let from = if piece == start.piece { start.at } else { 0 };
        let to = if piece == end.piece { end.at } else { length };
        let range = from.min(length)..to.min(length);
        (!range.is_empty()).then_some(range)
    }

    /// Takes note of a piece that is drawn, after those drawn before it.
    pub(crate) fn add(&self, text: String, layout: TextLayout, after: &'static str) {
        let piece = Piece {
            text,
            layout,
            after,
        };
        self.0.borrow_mut().pieces.push(piece);
    }

    /// The left button went down there. Returns whether anything changed.
    pub(crate) fn press(&self, at: Point<Pixels>) -> bool {
        let mut state = self.0.borrow_mut();
        let spot = state.spot(at);
        let changed = state.ends().is_some();
        state.anchor = spot;
        state.head = spot;
        state.dragging = spot.is_some();
        changed
    }

    /// The pointer moved there, maybe with the button down.
    pub(crate) fn drag(&self, at: Point<Pixels>) -> bool {
        let mut state = self.0.borrow_mut();
        if !state.dragging {
            return false;
        }
        let spot = state.spot(at);
        if spot.is_none() || spot == state.head {
            return false;
        }
        state.head = spot;
        true
    }

    pub(crate) fn release(&self) {
        self.0.borrow_mut().dragging = false;
    }

    /// The words between the two places, if there are any.
    pub(crate) fn text(&self) -> Option<String> {
        let state = self.0.borrow();
        let (start, end) = state.ends()?;
        let mut text = String::new();
        for (index, piece) in state.pieces.iter().enumerate() {
            if index < start.piece || index > end.piece {
                continue;
            }
            let from = if index == start.piece { start.at } else { 0 };
            let to = if index == end.piece {
                end.at
            } else {
                piece.text.len()
            };
            text.push_str(piece.text.get(from..to).unwrap_or_default());
            if index < end.piece {
                text.push_str(piece.after);
            }
        }
        (!text.is_empty()).then_some(text)
    }
}

impl State {
    /// The two ends of what is selected, in the order of the text.
    fn ends(&self) -> Option<(Spot, Spot)> {
        let (anchor, head) = (self.anchor?, self.head?);
        (anchor != head).then(|| (anchor.min(head), anchor.max(head)))
    }

    /// The place of the text that is under a point, or the nearest one.
    fn spot(&self, at: Point<Pixels>) -> Option<Spot> {
        let bounds: Vec<_> = self
            .pieces
            .iter()
            .map(|piece| piece.layout.bounds())
            .collect();
        // Of those on the height of the point, the one under it, or else
        // the last one on its left.
        let level = (0..bounds.len()).filter(|index| {
            let piece = bounds[*index];
            piece.top() <= at.y && at.y <= piece.bottom()
        });
        let under = level.clone().find(|index| {
            let piece = bounds[*index];
            piece.left() <= at.x && at.x <= piece.right()
        });
        let left = level
            .clone()
            .filter(|index| bounds[*index].left() <= at.x)
            .last();
        if let Some(piece) = under.or(left).or_else(|| level.clone().next()) {
            let at = match self.pieces[piece].layout.index_for_position(at) {
                Ok(at) | Err(at) => at,
            };
            return Some(Spot { piece, at });
        }
        // Between two of them, the start of the next one.
        let below = (0..bounds.len()).find(|index| bounds[*index].top() > at.y);
        match below {
            Some(piece) => Some(Spot { piece, at: 0 }),
            None => {
                let piece = self.pieces.len().checked_sub(1)?;
                let at = self.pieces[piece].text.len();
                Some(Spot { piece, at })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(piece: usize, at: usize) -> Option<Spot> {
        Some(Spot { piece, at })
    }

    /// A selection of pieces that are not drawn: only what is selected of
    /// each, and what is copied, is looked at.
    fn selected(
        texts: &[(&str, &'static str)],
        from: Option<Spot>,
        to: Option<Spot>,
    ) -> Selectable {
        let selectable = Selectable::default();
        {
            let mut state = selectable.0.borrow_mut();
            state.anchor = from;
            state.head = to;
        }
        for (text, after) in texts {
            selectable.add((*text).to_owned(), TextLayout::default(), after);
        }
        selectable
    }

    #[test]
    fn what_is_between_two_places_is_copied_with_what_parts_them() {
        let texts = [
            ("A title", BETWEEN_BLOCKS),
            ("one", BETWEEN_CELLS),
            ("two", BETWEEN_LINES),
            ("last", BETWEEN_BLOCKS),
        ];
        // From the end towards the start, as from the start towards the end.
        let selection = selected(&texts, spot(3, 2), spot(0, 2));
        assert_eq!(selection.text().as_deref(), Some("title\n\none\ttwo\nla"));
        let selection = selected(&texts, spot(1, 1), spot(1, 3));
        assert_eq!(selection.text().as_deref(), Some("ne"));
        assert_eq!(selected(&texts, spot(2, 1), spot(2, 1)).text(), None);
        assert_eq!(selected(&texts, None, None).text(), None);
    }

    #[test]
    fn each_piece_is_told_the_part_of_it_that_is_selected() {
        let selection = selected(&[], spot(1, 2), spot(3, 1));
        let mut parts = Vec::new();
        for length in [5, 4, 3, 6, 2] {
            parts.push(selection.next_selected(length));
            selection.add("x".repeat(length), TextLayout::default(), BETWEEN_LINES);
        }
        assert_eq!(parts, [None, Some(2..4), Some(0..3), Some(0..1), None]);
        selection.begin();
        selection.clear();
        assert_eq!(selection.next_selected(5), None);
    }
}
