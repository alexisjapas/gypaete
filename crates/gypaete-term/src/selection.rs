//! What a user selected on a screen, and the text of it.
//!
//! A selection is made on one [`Snapshot`]: the screen a client shows. It is
//! plain data and pure functions, so that every client selects the same way
//! and none needs the emulator for it.

use std::ops::Range;

use crate::snapshot::{CellFlags, Snapshot};

/// Where a pointer is on a screen: a cell, and which half of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointed {
    pub col: u16,
    pub row: u16,
    /// The pointer is in the right half of the cell: a selection made of
    /// cells starts or ends after that cell, not before it.
    pub right_half: bool,
}

/// What a selection is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Cells, from where the selection started to where the pointer is.
    Cell,
    /// Whole words: what a double click selects.
    Word,
    /// Whole lines, as the program wrote them: a line too long for the
    /// screen is one line, over the rows it fills.
    Line,
}

/// What is selected on a screen: from where a button went down to where the
/// pointer is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    anchor: Pointed,
    head: Pointed,
    unit: Unit,
}

impl Selection {
    /// A selection that starts at `at`. Made of cells, it holds nothing
    /// until it is extended; made of words or lines, it holds the one at
    /// `at`.
    pub fn new(at: Pointed, unit: Unit) -> Self {
        Self {
            anchor: at,
            head: at,
            unit,
        }
    }

    /// Moves the end of the selection that follows the pointer.
    pub fn extend(&mut self, to: Pointed) {
        self.head = to;
    }

    /// The cells selected on `screen`, as indexes into its cells, which go
    /// row after row. `None` when nothing is selected. A pointer outside
    /// the screen counts for the nearest cell.
    pub fn cells(&self, screen: &Snapshot) -> Option<Range<usize>> {
        let grid = Grid::of(screen)?;
        let range = match self.unit {
            Unit::Cell => {
                let boundary = |at: Pointed| grid.index(at) + usize::from(at.right_half);
                let (anchor, head) = (boundary(self.anchor), boundary(self.head));
                anchor.min(head)..anchor.max(head)
            }
            Unit::Word => join(
                grid.word(grid.index(self.anchor)),
                grid.word(grid.index(self.head)),
            ),
            Unit::Line => join(
                grid.line(grid.index(self.anchor)),
                grid.line(grid.index(self.head)),
            ),
        };
        let range = grid.whole_characters(range);
        (!range.is_empty()).then_some(range)
    }

    /// The selected columns of each row that has some, from the top.
    pub fn rows(&self, screen: &Snapshot) -> impl Iterator<Item = (u16, Range<u16>)> + use<> {
        let cols = usize::from(screen.size.cols);
        let range = self.cells(screen).unwrap_or(0..0);
        let rows = if range.is_empty() {
            0..0
        } else {
            range.start / cols..(range.end - 1) / cols + 1
        };
        rows.map(move |row| {
            let start = row * cols;
            let from = range.start.max(start) - start;
            let to = range.end.min(start + cols) - start;
            (row as u16, from as u16..to as u16)
        })
    }

    /// The text selected on `screen`, as it is to be copied: one line for
    /// each line the program wrote, without the blanks that only fill a row
    /// to its end. Empty when nothing is selected.
    pub fn text(&self, screen: &Snapshot) -> String {
        let (Some(grid), Some(range)) = (Grid::of(screen), self.cells(screen)) else {
            return String::new();
        };
        let cols = grid.cols;
        let mut text = String::new();
        let last_row = (range.end - 1) / cols;
        for row in range.start / cols..=last_row {
            let start = row * cols;
            let (from, to) = (range.start.max(start), range.end.min(start + cols));
            let line = text.len();
            for index in from..to {
                let cell = &screen.cells[index];
                if cell.flags.contains(CellFlags::WIDE_SPACER) {
                    continue;
                }
                text.push(cell.ch);
                let first = screen
                    .combining
                    .partition_point(|(at, _)| (*at as usize) < index);
                let marks = screen.combining[first..]
                    .iter()
                    .take_while(|(at, _)| *at as usize == index);
                text.extend(marks.map(|(_, mark)| *mark));
            }
            // Selected to the end of a row where the line ends too: what
            // is blank there was not written, and the next row is another
            // line. A row whose line goes on is taken as it is.
            if to == start + cols && !grid.wraps(row) {
                text.truncate(line + text[line..].trim_end_matches(' ').len());
                if row != last_row {
                    text.push('\n');
                }
            }
        }
        text
    }
}

fn join(one: Range<usize>, other: Range<usize>) -> Range<usize> {
    one.start.min(other.start)..one.end.max(other.end)
}

/// What stands between two words.
fn separates(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\''
                | '`'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '|'
                | '│'
                | ','
                | ';'
        )
}

/// The cells of a screen that has some, row after row.
struct Grid<'a> {
    screen: &'a Snapshot,
    cols: usize,
    rows: usize,
}

impl<'a> Grid<'a> {
    fn of(screen: &'a Snapshot) -> Option<Self> {
        let (cols, rows) = (usize::from(screen.size.cols), usize::from(screen.size.rows));
        (cols > 0 && rows > 0 && screen.cells.len() >= cols * rows).then_some(Self {
            screen,
            cols,
            rows,
        })
    }

    fn len(&self) -> usize {
        self.cols * self.rows
    }

    fn has(&self, index: usize, flag: CellFlags) -> bool {
        index < self.len() && self.screen.cells[index].flags.contains(flag)
    }

    /// The cell under a pointer, or the nearest one.
    fn index(&self, at: Pointed) -> usize {
        let row = usize::from(at.row).min(self.rows - 1);
        let col = usize::from(at.col).min(self.cols - 1);
        row * self.cols + col
    }

    /// Whether the line of `row` goes on in the next row.
    fn wraps(&self, row: usize) -> bool {
        self.has(row * self.cols + self.cols - 1, CellFlags::WRAPPED)
    }

    /// Whether the cell after `index` is in the same line as it.
    fn goes_on(&self, index: usize) -> bool {
        !(index + 1).is_multiple_of(self.cols) || self.wraps(index / self.cols)
    }

    /// Whether the cell at `index` stands between two words. The second
    /// half of a wide character is what its first half is.
    fn separates(&self, index: usize) -> bool {
        let second_half = index > 0
            && self.has(index, CellFlags::WIDE_SPACER)
            && self.has(index - 1, CellFlags::WIDE);
        let index = if second_half { index - 1 } else { index };
        separates(self.screen.cells[index].ch)
    }

    /// The word the cell at `index` is in, which can go over several rows,
    /// or that cell alone when it is in none.
    fn word(&self, index: usize) -> Range<usize> {
        if self.separates(index) {
            return index..index + 1;
        }
        let (mut start, mut end) = (index, index + 1);
        while start > 0 && self.goes_on(start - 1) && !self.separates(start - 1) {
            start -= 1;
        }
        while end < self.len() && self.goes_on(end - 1) && !self.separates(end) {
            end += 1;
        }
        start..end
    }

    /// The rows of the line the cell at `index` is in.
    fn line(&self, index: usize) -> Range<usize> {
        let (mut first, mut last) = (index / self.cols, index / self.cols);
        while first > 0 && self.wraps(first - 1) {
            first -= 1;
        }
        while last + 1 < self.rows && self.wraps(last) {
            last += 1;
        }
        first * self.cols..(last + 1) * self.cols
    }

    /// A range that cuts no wide character in two: one that is half
    /// selected is selected.
    fn whole_characters(&self, mut range: Range<usize>) -> Range<usize> {
        if range.is_empty() {
            return range;
        }
        let cut = |index: usize| {
            index > 0
                && self.has(index, CellFlags::WIDE_SPACER)
                && self.has(index - 1, CellFlags::WIDE)
        };
        if cut(range.start) {
            range.start -= 1;
        }
        if cut(range.end) {
            range.end += 1;
        }
        range
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Emulator, EmulatorConfig, GridSize};

    /// The screen of a terminal of `cols` by `rows` that was sent `output`.
    fn screen(cols: u16, rows: u16, output: &str) -> Snapshot {
        let mut emulator = Emulator::new(GridSize::new(cols, rows), EmulatorConfig::default());
        emulator.advance(output.as_bytes());
        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        snapshot
    }

    /// The left half of a cell.
    fn left(col: u16, row: u16) -> Pointed {
        Pointed {
            col,
            row,
            right_half: false,
        }
    }

    /// The right half of a cell.
    fn right(col: u16, row: u16) -> Pointed {
        Pointed {
            col,
            row,
            right_half: true,
        }
    }

    fn selected(screen: &Snapshot, unit: Unit, from: Pointed, to: Pointed) -> String {
        let mut selection = Selection::new(from, unit);
        selection.extend(to);
        selection.text(screen)
    }

    #[test]
    fn cells_are_selected_from_one_half_cell_to_another() {
        let screen = screen(20, 3, "hello world");
        let cells = |from, to| selected(&screen, Unit::Cell, from, to);

        // A press that did not move selects nothing.
        assert_eq!(Selection::new(left(2, 0), Unit::Cell).cells(&screen), None);
        assert_eq!(Selection::new(left(2, 0), Unit::Cell).text(&screen), "");
        // From the left half of a cell to its right half: that cell.
        assert_eq!(cells(left(0, 0), right(0, 0)), "h");
        assert_eq!(cells(left(0, 0), right(4, 0)), "hello");
        // A cell is in from its middle: the right half of the first one and
        // the left half of the last one leave both out.
        assert_eq!(cells(right(0, 0), left(4, 0)), "ell");
        // Backwards is the same selection.
        assert_eq!(cells(right(4, 0), left(0, 0)), "hello");
        assert_eq!(cells(left(6, 0), left(0, 0)), "hello ");
    }

    #[test]
    fn what_only_fills_a_row_is_not_copied() {
        let screen = screen(10, 4, "one\r\n  two  \r\n\r\nfour");
        let cells = |from, to| selected(&screen, Unit::Cell, from, to);

        // To the end of a row: without the blanks after its text.
        assert_eq!(cells(left(0, 0), right(9, 0)), "one");
        // Each row is a line, an empty one too, and the blanks before a
        // text are part of it.
        assert_eq!(cells(left(1, 0), right(9, 3)), "ne\n  two\n\nfour");
        // A selection that stops inside a row takes what is there, blank
        // or not.
        assert_eq!(cells(left(0, 1), left(8, 1)), "  two   ");
        assert_eq!(cells(left(2, 0), left(1, 1)), "e\n ");
        // A pointer outside the screen counts for the nearest cell.
        assert_eq!(cells(left(0, 3), right(40, 40)), "four");
    }

    #[test]
    fn a_line_cut_by_the_screen_is_copied_as_one_line() {
        let screen = screen(4, 4, "abcdefghij\r\nkl");
        assert_eq!(screen.text(), "abcd\nefgh\nij\nkl");

        let all = selected(&screen, Unit::Cell, left(0, 0), right(3, 3));
        assert_eq!(all, "abcdefghij\nkl");
        let part = selected(&screen, Unit::Cell, left(2, 0), right(0, 2));
        assert_eq!(part, "cdefghi");
    }

    #[test]
    fn wide_and_combining_characters_are_copied_whole() {
        let screen = screen(10, 1, "a日本e\u{301}z");
        let cells = |from, to| selected(&screen, Unit::Cell, from, to);

        assert_eq!(cells(left(0, 0), right(6, 0)), "a日本e\u{301}z");
        // A wide character that is half selected is selected, from either
        // side.
        assert_eq!(cells(left(0, 0), right(1, 0)), "a日");
        assert_eq!(cells(left(2, 0), right(3, 0)), "日本");
        assert_eq!(cells(left(2, 0), right(2, 0)), "日");
        // A combining mark goes with its character.
        assert_eq!(cells(left(5, 0), right(5, 0)), "e\u{301}");

        let selection = {
            let mut selection = Selection::new(left(2, 0), Unit::Cell);
            selection.extend(right(2, 0));
            selection
        };
        assert_eq!(selection.cells(&screen), Some(1..3));
    }

    #[test]
    fn a_double_click_selects_a_word() {
        let screen = screen(
            40,
            3,
            "see src/main.rs:42 (or \"x y\")\r\nhttps://example.org/a?b=1, 日本 ok",
        );
        let word = |col, row| selected(&screen, Unit::Word, left(col, row), left(col, row));

        assert_eq!(word(0, 0), "see");
        assert_eq!(word(2, 0), "see");
        // A path with its line number is one word, and so is an address.
        assert_eq!(word(6, 0), "src/main.rs:42");
        assert_eq!(word(3, 1), "https://example.org/a?b=1");
        // What stands between words is selected alone.
        assert_eq!(word(3, 0), " ");
        assert_eq!(word(19, 0), "(");
        assert_eq!(word(20, 0), "or");
        assert_eq!(word(24, 0), "x");
        // On either half of a wide character.
        assert_eq!(word(27, 1), "日本");
        assert_eq!(word(28, 1), "日本");

        // Dragged, it grows by whole words, either way.
        let dragged = |from, to| selected(&screen, Unit::Word, from, to);
        assert_eq!(dragged(left(1, 0), left(8, 0)), "see src/main.rs:42");
        assert_eq!(dragged(left(8, 0), left(1, 0)), "see src/main.rs:42");
    }

    #[test]
    fn a_word_and_a_line_go_over_the_rows_their_line_fills() {
        let screen = screen(8, 4, "ls /a/long/path x\r\nnext");
        assert_eq!(screen.text(), "ls /a/lo\nng/path\nx\nnext");
        // The second row is exactly full and its line goes on.
        let word = |col, row| selected(&screen, Unit::Word, left(col, row), left(col, row));
        assert_eq!(word(5, 0), "/a/long/path");
        assert_eq!(word(2, 1), "/a/long/path");
        assert_eq!(word(0, 0), "ls");

        let line = |row| selected(&screen, Unit::Line, left(0, row), left(0, row));
        for row in 0..3 {
            assert_eq!(line(row), "ls /a/long/path x", "row {row}");
        }
        assert_eq!(line(3), "next");
        // Dragged, it grows by whole lines.
        assert_eq!(
            selected(&screen, Unit::Line, left(3, 3), left(5, 1)),
            "ls /a/long/path x\nnext"
        );
    }

    #[test]
    fn the_rows_of_a_selection_are_what_a_client_highlights() {
        let screen = screen(6, 3, "abcdef\r\nghi\r\njkl");
        let rows = |unit, from, to| {
            let mut selection = Selection::new(from, unit);
            selection.extend(to);
            selection.rows(&screen).collect::<Vec<_>>()
        };

        assert_eq!(rows(Unit::Cell, left(2, 0), left(2, 0)), []);
        assert_eq!(rows(Unit::Cell, left(2, 0), right(3, 0)), [(0, 2..4)]);
        assert_eq!(
            rows(Unit::Cell, right(4, 0), left(1, 2)),
            [(0, 5..6), (1, 0..6), (2, 0..1)]
        );
        // To the very end of a row, the next row has nothing selected.
        assert_eq!(rows(Unit::Cell, left(0, 0), right(5, 0)), [(0, 0..6)]);
        assert_eq!(rows(Unit::Line, left(1, 1), left(1, 1)), [(1, 0..6)]);
    }

    #[test]
    fn a_screen_without_cells_has_nothing_to_select() {
        let empty = Snapshot::default();
        let mut selection = Selection::new(left(0, 0), Unit::Line);
        selection.extend(right(3, 3));
        assert_eq!(selection.cells(&empty), None);
        assert_eq!(selection.text(&empty), "");
        assert_eq!(selection.rows(&empty).count(), 0);
    }
}
