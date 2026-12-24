//! The lines of a terminal: how they are told apart, and their text.
//!
//! A screen shows some of the lines a terminal holds, and what is printed
//! moves them. A line is given a number that it keeps for as long as the
//! terminal holds it, on the screen and then in the history: that is how a
//! client says which text it means when the text is no longer where it was,
//! or is not on its screen at all.
//!
//! Like the rest of what a client uses, this is plain data: no emulator is
//! needed for it.

use crate::snapshot::{CellFlags, Snapshot};

/// In [`LineText::cells`], the second half of a wide character.
pub(crate) const SECOND_HALF: char = '\0';

/// In [`LineText::cells`], the cell left empty at the end of a row whose
/// next character is wide and did not fit.
pub(crate) const FILLER: char = '\u{1}';

/// Which lines a screen shows, by their numbers.
///
/// Numbers go up by one from a line to the next. They hold for one
/// `numbering`: when lines cannot be followed any more, because they were
/// cut again for another width, or because the history was cleared, a new
/// numbering starts and the numbers of the one before name nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineNumbers {
    /// Never 0 in what an emulator says.
    pub numbering: u32,
    /// The line in the first row of the screen.
    pub first: u64,
    /// The oldest line the terminal still holds.
    pub oldest: u64,
}

/// The text of one row of a terminal, on the screen or in the history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineText {
    /// One character for each cell, from the left, without the blanks at the
    /// end. The second half of a wide character is `\0`. A cell left empty
    /// because a wide character did not fit at the end of the row is `\u{1}`.
    pub cells: Vec<char>,
    /// Combining characters, as `(column, character)`, in order.
    pub combining: Vec<(u16, char)>,
    /// The line was too long for the screen, and goes on in the next row.
    pub goes_on: bool,
}

impl LineText {
    /// The text of a row of `screen`.
    pub(crate) fn of(screen: &Snapshot, row: u16) -> Self {
        let cells = screen.row(row);
        let mut text = Self {
            cells: Vec::with_capacity(cells.len()),
            ..Self::default()
        };
        let mut after_wide = false;
        for cell in cells {
            text.cells
                .push(if !cell.flags.contains(CellFlags::WIDE_SPACER) {
                    cell.ch
                } else if after_wide {
                    SECOND_HALF
                } else {
                    FILLER
                });
            after_wide = cell.flags.contains(CellFlags::WIDE);
        }
        text.goes_on = cells
            .last()
            .is_some_and(|cell| cell.flags.contains(CellFlags::WRAPPED));

        let start = u32::from(row) * u32::from(screen.size.cols);
        let end = start + u32::from(screen.size.cols);
        let first = screen.combining.partition_point(|(at, _)| *at < start);
        text.combining = screen.combining[first..]
            .iter()
            .take_while(|(at, _)| *at < end)
            .map(|(at, mark)| ((at - start) as u16, *mark))
            .collect();
        text.trim();
        text
    }

    /// Takes away the blanks at the end, which [`Self::cell`] gives back.
    pub(crate) fn trim(&mut self) {
        let marked = self.combining.last().map_or(0, |(col, _)| col + 1);
        let used = self
            .cells
            .iter()
            .rposition(|cell| *cell != ' ')
            .map_or(0, |last| last + 1);
        self.cells.truncate(used.max(usize::from(marked)));
    }

    /// What is in a cell: a blank past the end of the text.
    pub(crate) fn cell(&self, col: u16) -> char {
        self.cells.get(usize::from(col)).copied().unwrap_or(' ')
    }

    /// The combining characters of the cells in `cols`.
    pub(crate) fn marks(&self, cols: std::ops::Range<u16>) -> &[(u16, char)] {
        let from = self.combining.partition_point(|(at, _)| *at < cols.start);
        let to = self.combining.partition_point(|(at, _)| *at < cols.end);
        &self.combining[from..to.max(from)]
    }
}
