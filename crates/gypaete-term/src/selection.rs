//! What a user selected in a terminal, and the text of it.
//!
//! A selection is made on the screens a client shows, one [`Snapshot`] after
//! the other: it starts on one, and can be extended on another that shows
//! other lines. It is attached to the text, by the numbers of its lines
//! ([`crate::LineNumbers`]), and not to a place on the screen.
//!
//! It is of the text that was there when it was made. It keeps that text,
//! line by line, and compares it with what the terminal shows from then on:
//! once the program wrote something else there, the selection is over. So
//! what is highlighted, what was selected and what is copied are the same.
//!
//! The lines that no screen showed are asked of whoever has the terminal:
//! [`Selection::wants`] says which, and [`Selection::fill`] takes them in.
//!
//! It is plain data and pure functions, so that every client selects the
//! same way and none needs the emulator for it.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::lines::{FILLER, LineNumbers, LineText, SECOND_HALF};
use crate::snapshot::Snapshot;

/// The most lines asked for at once: a long selection is read in parts, and
/// none of them keeps the terminal busy.
const LINES_AT_ONCE: u64 = 1000;

/// And the most cells.
const CELLS_AT_ONCE: u64 = 1 << 20;

/// How many lines are asked for to find where a line starts or ends that
/// goes on past those that are known.
const LINES_AROUND: u64 = 50;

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

/// The text a selection was made on is no longer there: it was written
/// over, the history forgot it, or its lines cannot be followed any more.
/// The selection is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the text that was selected is no longer there")]
pub struct Lost;

/// What is selected in a terminal: from where a button went down to where
/// the pointer is now.
#[derive(Clone, Debug)]
pub struct Selection {
    unit: Unit,
    anchor: Spot,
    head: Spot,
    /// The cells between the two, by whole words or lines if it is made of
    /// those. Follows from the rest.
    range: Range<Place>,
    /// The lines it covers and those next to them, as far as they are
    /// known.
    known: BTreeMap<u64, Known>,
    numbering: u32,
    cols: u16,
    /// The lines the terminal held when it was last seen.
    held: Range<u64>,
}

/// A cell of the terminal, wherever it is shown, and which half of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Spot {
    line: u64,
    col: u16,
    right_half: bool,
}

/// Between two cells of a line: before the one at `col`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    line: u64,
    col: u16,
}

#[derive(Clone, Debug)]
struct Known {
    text: LineText,
    /// It is what the terminal holds, as far as can be told. A line that
    /// went out of sight may have been written over since it was seen.
    sure: bool,
}

impl Selection {
    /// A selection that starts at `at` on `screen`. Made of cells, it holds
    /// nothing until it is extended; made of words or lines, it holds the
    /// one at `at`. `None` on a screen without cells.
    pub fn new(screen: &Snapshot, at: Pointed, unit: Unit) -> Option<Self> {
        let screen = Screen::of(screen)?;
        let spot = screen.spot(at);
        let start = spot.boundary();
        let mut selection = Self {
            unit,
            anchor: spot,
            head: spot,
            range: start..start,
            known: BTreeMap::new(),
            numbering: screen.numbers.numbering,
            cols: screen.cols(),
            held: screen.held(),
        };
        selection.look_at(&screen);
        selection.settle();
        Some(selection)
    }

    /// Moves the end that follows the pointer to `to`, on `screen`: the one
    /// that was last given to [`Self::follow`]. Returns whether it moved.
    pub fn extend(&mut self, screen: &Snapshot, to: Pointed) -> bool {
        let Some(screen) = Screen::of(screen).filter(|screen| self.is_on(screen)) else {
            return false;
        };
        let spot = screen.spot(to);
        if spot == self.head {
            return false;
        }
        self.head = spot;
        self.look_at(&screen);
        self.settle();
        true
    }

    /// Follows the text to where `screen` shows it, if it does, and checks
    /// that it is still what was selected. To be called with each screen
    /// that is shown while there is a selection.
    pub fn follow(&mut self, screen: &Snapshot) -> Result<(), Lost> {
        let screen = Screen::of(screen).ok_or(Lost)?;
        if !self.is_on(&screen) {
            return Err(Lost);
        }
        self.held = screen.held();
        let shown = screen.lines().map(|line| (line, screen.text(line)));
        self.take_in(shown)
    }

    /// The selected columns of each row of `screen` that has some, from the
    /// top: what a client highlights.
    pub fn rows(&self, screen: &Snapshot) -> impl Iterator<Item = (u16, Range<u16>)> + use<> {
        let shown = Screen::of(screen)
            .filter(|screen| self.is_on(screen) && !self.is_empty())
            .map_or(0..0, |screen| screen.lines());
        let (range, cols) = (self.range.clone(), self.cols);
        let first = shown.start;
        let lines = shown.start.max(range.start.line)..shown.end.min(range.end.line + 1);
        lines.map(move |line| ((line - first) as u16, columns(&range, line, cols)))
    }

    /// Nothing is selected: a button went down, and the pointer did not
    /// move.
    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }

    /// What the numbers in [`Self::wants`] belong to.
    pub fn numbering(&self) -> u32 {
        self.numbering
    }

    /// Doubts the lines that `screen` does not show: the program may have
    /// written over them since they were seen. They are wanted again.
    pub fn doubt(&mut self, screen: &Snapshot) {
        let shown = Screen::of(screen)
            .filter(|screen| self.is_on(screen))
            .map_or(0..0, |screen| screen.lines());
        // Nobody can be asked: what was seen is all there is.
        if self.numbering == 0 {
            return;
        }
        for (line, known) in &mut self.known {
            known.sure = shown.contains(line);
        }
    }

    /// The lines that have to be read for the text to be complete, or some
    /// of them: it is asked again once they were given to [`Self::fill`].
    /// `None` when nothing is missing.
    pub fn wants(&self) -> Option<Range<u64>> {
        if self.is_empty() {
            return None;
        }
        let (first, last) = (self.range.start.line, self.range.end.line);
        let most = lines_at_once(self.cols);
        let around = LINES_AROUND.min(most);
        if self.may_start_above() {
            let from = first.saturating_sub(around).max(self.held.start);
            return Some(from..first);
        }
        if self.may_end_below() {
            return Some(last + 1..(last + 1 + around).min(self.held.end));
        }
        let unsure = |line: &u64| self.known.get(line).is_none_or(|known| !known.sure);
        let from = (first..=last).find(unsure)?;
        let end = (from + most).min(last + 1);
        let to = (from..end).find(|line| !unsure(line)).unwrap_or(end);
        Some(from..to)
    }

    /// Takes in the lines that were read from the terminal for `wanted`,
    /// which [`Self::wants`] gave: from its first line on, as many as there
    /// are. None at all means that the terminal does not hold them any more.
    pub fn fill(&mut self, wanted: &Range<u64>, lines: Vec<LineText>) -> Result<(), Lost> {
        if lines.is_empty() {
            return Err(Lost);
        }
        self.take_in((wanted.start..).zip(lines))?;
        // An answer that brings nothing would be asked for again for ever.
        if self.wants().as_ref() == Some(wanted) {
            return Err(Lost);
        }
        Ok(())
    }

    /// The text selected, as it is to be copied: one line for each line the
    /// program wrote, without the blanks that only fill a row to its end.
    /// `None` as long as some of it is wanted.
    pub fn text(&self) -> Option<String> {
        if self.wants().is_some() {
            return None;
        }
        let mut copied = String::new();
        if self.is_empty() {
            return Some(copied);
        }
        let last = self.range.end.line;
        for line in self.range.start.line..=last {
            let text = &self.known.get(&line)?.text;
            let cols = columns(&self.range, line, self.cols);
            let start = copied.len();
            let mut marks = text.marks(cols.clone()).iter().peekable();
            for col in cols.clone() {
                let cell = text.cell(col);
                if cell != SECOND_HALF && cell != FILLER {
                    copied.push(cell);
                }
                while let Some((_, mark)) = marks.next_if(|(at, _)| *at == col) {
                    copied.push(*mark);
                }
            }
            // Selected past the end of the line: what is blank there was
            // not written, and the next row is another line. A row whose
            // line goes on is taken as it is.
            if !text.goes_on {
                if usize::from(cols.end) > text.cells.len() {
                    copied.truncate(start + copied[start..].trim_end_matches(' ').len());
                }
                if line != last {
                    copied.push('\n');
                }
            }
        }
        Some(copied)
    }

    /// Whether the numbers of `screen` are those of this selection.
    fn is_on(&self, screen: &Screen<'_>) -> bool {
        screen.numbers.numbering == self.numbering && screen.cols() == self.cols
    }

    /// Learns the lines `screen` shows, without a look at what they were:
    /// for a screen that was followed already.
    fn look_at(&mut self, screen: &Screen<'_>) {
        for line in screen.lines() {
            let text = screen.text(line);
            self.known.insert(line, Known { text, sure: true });
        }
    }

    /// Learns lines as the terminal holds them now, unless what is selected
    /// there is not what it was.
    fn take_in(&mut self, lines: impl Iterator<Item = (u64, LineText)>) -> Result<(), Lost> {
        let first = if self.is_empty() {
            self.anchor.line
        } else {
            self.range.start.line
        };
        if first < self.held.start {
            return Err(Lost);
        }
        let covered = self.range.start.line..=self.range.end.line;
        let (above, below) = (self.may_start_above(), self.may_end_below());
        for (line, text) in lines {
            if let Some(known) = self.known.get(&line)
                && !self.is_empty()
                && covered.contains(&line)
                && !same(
                    &known.text,
                    &text,
                    columns(&self.range, line, self.cols),
                    self.cols,
                )
            {
                return Err(Lost);
            }
            self.known.insert(line, Known { text, sure: true });
        }
        // What is selected is as it was. A word or a line can turn out to
        // go further than what was known of it, and nowhere else.
        let before = self.range.clone();
        self.settle();
        if (self.range.start != before.start && !above) || (self.range.end != before.end && !below)
        {
            return Err(Lost);
        }
        Ok(())
    }
}

impl Selection {
    /// Finds the cells that are selected from where the selection starts
    /// and ends, and forgets the lines that are of no use to it.
    fn settle(&mut self) {
        let (from, to) = match self.unit {
            Unit::Cell => {
                let (one, other) = (self.anchor.boundary(), self.head.boundary());
                (one.min(other), one.max(other))
            }
            Unit::Word => both(self.word(self.anchor), self.word(self.head)),
            Unit::Line => both(self.line(self.anchor), self.line(self.head)),
        };
        self.range = self.whole_characters(from, to);

        let ends = [self.anchor.line, self.head.line];
        let first = self.range.start.line.min(ends[0]).min(ends[1]);
        let last = self.range.end.line.max(ends[0]).max(ends[1]);
        self.known = self.known.split_off(&first.saturating_sub(1));
        self.known.split_off(&(last + 2));
    }

    /// The range from one place to another, that cuts no wide character in
    /// two: one that is half selected is selected.
    fn whole_characters(&self, from: Place, to: Place) -> Range<Place> {
        // The end of a row and the start of the next one are one place: a
        // range starts and ends on a row it has cells of.
        let mut range = from..to;
        if range.start.col >= self.cols {
            range.start = Place {
                line: from.line + 1,
                col: 0,
            };
        }
        if range.end.col == 0 && range.end.line > from.line {
            range.end = Place {
                line: to.line - 1,
                col: self.cols,
            };
        }
        if range.is_empty() {
            return from..from;
        }
        if self.cell(range.start) == Some(SECOND_HALF) {
            range.start.col = range.start.col.saturating_sub(1);
        }
        if range.end.col < self.cols && self.cell(range.end) == Some(SECOND_HALF) {
            range.end.col += 1;
        }
        range
    }

    /// The word is not known to start where it does: it does at the start
    /// of a row, and the row above was not seen.
    fn may_start_above(&self) -> bool {
        let start = self.range.start;
        self.unit != Unit::Cell
            && start.col == 0
            && start.line > self.held.start
            && !self.known.contains_key(&(start.line - 1))
    }

    /// The line goes on past the last row that is known of it.
    fn may_end_below(&self) -> bool {
        let end = self.range.end;
        self.unit != Unit::Cell
            && end.col == self.cols
            && end.line + 1 < self.held.end
            && self.goes_on(end.line)
            && !self.known.contains_key(&(end.line + 1))
    }

    fn cell(&self, at: Place) -> Option<char> {
        Some(self.known.get(&at.line)?.text.cell(at.col))
    }

    /// Whether `line` is known to go on in the next row.
    fn goes_on(&self, line: u64) -> bool {
        self.known
            .get(&line)
            .is_some_and(|known| known.text.goes_on)
    }

    /// The cell before `at` in the same line, over the rows it fills.
    fn before(&self, at: Place) -> Option<Place> {
        if at.col > 0 {
            return Some(Place {
                col: at.col - 1,
                ..at
            });
        }
        let line = at.line.checked_sub(1)?;
        self.goes_on(line).then_some(Place {
            line,
            col: self.cols - 1,
        })
    }

    /// The cell after `at` in the same line, over the rows it fills.
    fn after(&self, at: Place) -> Option<Place> {
        if at.col + 1 < self.cols {
            return Some(Place {
                col: at.col + 1,
                ..at
            });
        }
        self.goes_on(at.line).then_some(Place {
            line: at.line + 1,
            col: 0,
        })
    }

    /// Whether the cell at `at` is in a word. The second half of a wide
    /// character is what its first half is. A line that is not known has
    /// no words.
    fn is_in_a_word(&self, at: Place) -> bool {
        match self.cell(at) {
            Some(SECOND_HALF) => self
                .before(at)
                .and_then(|at| self.cell(at))
                .is_some_and(|ch| !separates(ch)),
            Some(ch) => !separates(ch),
            None => false,
        }
    }

    /// The word the cell at `spot` is in, which can go over several rows, or
    /// that cell alone when it is in none.
    fn word(&self, spot: Spot) -> Range<Place> {
        let (mut first, mut last) = (spot.cell(), spot.cell());
        if self.is_in_a_word(first) {
            while let Some(before) = self.before(first).filter(|at| self.is_in_a_word(*at)) {
                first = before;
            }
            while let Some(after) = self.after(last).filter(|at| self.is_in_a_word(*at)) {
                last = after;
            }
        }
        first..Place {
            col: last.col + 1,
            ..last
        }
    }

    /// The rows of the line the cell at `spot` is in, as far as they are
    /// known.
    fn line(&self, spot: Spot) -> Range<Place> {
        let (mut first, mut last) = (spot.line, spot.line);
        while first > 0 && self.goes_on(first - 1) {
            first -= 1;
        }
        while self.goes_on(last) && self.known.contains_key(&(last + 1)) {
            last += 1;
        }
        Place {
            line: first,
            col: 0,
        }..Place {
            line: last,
            col: self.cols,
        }
    }
}

impl Spot {
    fn cell(self) -> Place {
        Place {
            line: self.line,
            col: self.col,
        }
    }

    /// Where a selection made of cells starts or ends for this spot.
    fn boundary(self) -> Place {
        Place {
            line: self.line,
            col: self.col + u16::from(self.right_half),
        }
    }
}

fn both(one: Range<Place>, other: Range<Place>) -> (Place, Place) {
    (one.start.min(other.start), one.end.max(other.end))
}

/// The columns of `line` that are in `range`, on rows of `cols` columns.
fn columns(range: &Range<Place>, line: u64, cols: u16) -> Range<u16> {
    let from = if line == range.start.line {
        range.start.col
    } else {
        0
    };
    let to = if line == range.end.line {
        range.end.col
    } else {
        cols
    };
    from..to
}

/// Whether two texts are the same in the columns `within`, of `cols`. Where
/// a line ends counts for what is selected up to there.
fn same(one: &LineText, other: &LineText, within: Range<u16>, cols: u16) -> bool {
    (within.end < cols || one.goes_on == other.goes_on)
        && one.marks(within.clone()) == other.marks(within.clone())
        && within
            .into_iter()
            .all(|col| one.cell(col) == other.cell(col))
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

/// How many lines can be read at once from a terminal of `cols` columns:
/// what keeps an answer well below the size a message can have, however
/// wide the terminal.
pub fn lines_at_once(cols: u16) -> u64 {
    (CELLS_AT_ONCE / u64::from(cols.max(1))).clamp(1, LINES_AT_ONCE)
}

/// A screen that has cells, with the numbers of its lines.
struct Screen<'a> {
    screen: &'a Snapshot,
    /// Those of a screen that has none are its rows: a selection then stays
    /// where it was made, and is over when the text there moves.
    numbers: LineNumbers,
}

impl<'a> Screen<'a> {
    fn of(screen: &'a Snapshot) -> Option<Self> {
        let cells = screen.size.cell_count();
        (cells > 0 && screen.cells.len() >= cells).then(|| Self {
            screen,
            numbers: screen.lines.unwrap_or_default(),
        })
    }

    fn cols(&self) -> u16 {
        self.screen.size.cols
    }

    /// The lines it shows.
    fn lines(&self) -> Range<u64> {
        let first = self.numbers.first;
        first..first + u64::from(self.screen.size.rows)
    }

    /// The lines the terminal holds.
    fn held(&self) -> Range<u64> {
        let below = match self.screen.lines {
            Some(_) => self.screen.display_offset as u64,
            None => 0,
        };
        self.numbers.oldest..self.lines().end + below
    }

    fn text(&self, line: u64) -> LineText {
        LineText::of(self.screen, (line - self.numbers.first) as u16)
    }

    /// Where a pointer is. One outside the screen counts for the nearest
    /// cell.
    fn spot(&self, at: Pointed) -> Spot {
        let size = self.screen.size;
        Spot {
            line: self.numbers.first + u64::from(at.row.min(size.rows - 1)),
            col: at.col.min(size.cols - 1),
            right_half: at.right_half,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellFlags, Emulator, EmulatorConfig, GridSize};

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
        let mut selection = Selection::new(screen, from, unit).expect("the screen has cells");
        selection.extend(screen, to);
        selection.text().expect("the screen shows all of it")
    }

    #[test]
    fn cells_are_selected_from_one_half_cell_to_another() {
        let screen = screen(20, 3, "hello world");
        let cells = |from, to| selected(&screen, Unit::Cell, from, to);

        // A press that did not move selects nothing.
        assert_eq!(cells(left(2, 0), left(2, 0)), "");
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
        // A selection that stops past the text of a row too, and one that
        // stops before its end takes what is there, blank or not.
        assert_eq!(cells(left(0, 1), left(8, 1)), "  two");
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

        let mut selection =
            Selection::new(&screen, left(2, 0), Unit::Cell).expect("the screen has cells");
        selection.extend(&screen, right(2, 0));
        assert_eq!(selection.rows(&screen).collect::<Vec<_>>(), [(0, 1..3)]);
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
            let mut selection = Selection::new(&screen, from, unit).expect("the screen has cells");
            selection.extend(&screen, to);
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
        assert!(Selection::new(&empty, left(0, 0), Unit::Line).is_none());
    }

    /// What a client and the host of a session do: a terminal, and the
    /// screens a client is shown of it.
    struct Shown {
        emulator: Emulator,
        screen: Snapshot,
    }

    impl Shown {
        fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Self {
            let config = EmulatorConfig {
                scrollback_lines,
                ..EmulatorConfig::default()
            };
            let mut shown = Self {
                emulator: Emulator::new(GridSize::new(cols, rows), config),
                screen: Snapshot::default(),
            };
            shown.print("");
            shown
        }

        /// A terminal of 10 by 4 that holds `line 1` to `line <count>`, the
        /// cursor on the row below the last one.
        fn lines(count: usize) -> Self {
            let mut shown = Self::new(10, 4, 10_000);
            for line in 1..=count {
                shown.print(&format!("line {line}\r\n"));
            }
            shown
        }

        fn print(&mut self, output: &str) {
            self.emulator.advance(output.as_bytes());
            self.emulator.snapshot(&mut self.screen);
        }

        fn scroll_to(&mut self, offset: usize) {
            self.emulator.scroll_to(offset);
            self.emulator.snapshot(&mut self.screen);
        }

        fn select(&self, unit: Unit, at: Pointed) -> Selection {
            Selection::new(&self.screen, at, unit).expect("the screen has cells")
        }

        /// Reads what the selection wants, and returns its text.
        fn text(&self, selection: &mut Selection) -> Result<String, Lost> {
            while let Some(wanted) = selection.wants() {
                let count = (wanted.end - wanted.start) as usize;
                let lines = self
                    .emulator
                    .read_lines(selection.numbering(), wanted.start, count);
                selection.fill(&wanted, lines)?;
            }
            Ok(selection.text().expect("nothing is wanted any more"))
        }

        /// As when it is copied: what is out of sight is looked at again.
        fn copy(&self, selection: &mut Selection) -> Result<String, Lost> {
            selection.doubt(&self.screen);
            self.text(selection)
        }

        fn highlighted(&self, selection: &Selection) -> Vec<(u16, Range<u16>)> {
            selection.rows(&self.screen).collect()
        }
    }

    #[test]
    fn a_selection_stays_on_its_text_when_the_terminal_scrolls() {
        let mut shown = Shown::lines(6);
        assert_eq!(shown.screen.text(), "line 4\nline 5\nline 6");
        let mut selection = shown.select(Unit::Cell, left(0, 1));
        selection.extend(&shown.screen, right(5, 2));
        assert_eq!(selection.text().as_deref(), Some("line 5\nline 6"));

        // The program prints: the text goes up, and then out of sight.
        shown.print("line 7\r\n");
        selection.follow(&shown.screen).expect("still there");
        assert_eq!(shown.highlighted(&selection), [(0, 0..10), (1, 0..6)]);
        shown.print("line 8\r\nline 9\r\nline 10\r\n");
        selection.follow(&shown.screen).expect("still there");
        assert_eq!(shown.highlighted(&selection), []);
        assert_eq!(shown.copy(&mut selection).as_deref(), Ok("line 5\nline 6"));

        // Scrolled back to, it is where it was made.
        shown.scroll_to(3);
        selection.follow(&shown.screen).expect("still there");
        assert_eq!(shown.screen.row_text(0), "line 5");
        assert_eq!(shown.highlighted(&selection), [(0, 0..10), (1, 0..6)]);
    }

    #[test]
    fn a_selection_goes_over_lines_no_screen_showed() {
        let mut shown = Shown::lines(5000);
        let mut selection = shown.select(Unit::Cell, right(8, 2));
        // Far back in the history at once, as with Shift and a click.
        shown.scroll_to(4990);
        selection.follow(&shown.screen).expect("still there");
        assert_eq!(shown.screen.row_text(0), "line 8");
        assert!(selection.extend(&shown.screen, left(5, 0)));

        assert_eq!(selection.text(), None, "most of it is not known");
        let wanted = selection.wants().expect("the lines between");
        assert_eq!(wanted.end - wanted.start, LINES_AT_ONCE);
        let text = shown.copy(&mut selection).expect("still there");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 5000 - 7);
        assert_eq!(lines[0], "8");
        assert_eq!(lines[1], "line 9");
        assert_eq!(lines[4992], "line 5000");

        // Brought back near its start, it forgets what it does not need.
        shown.scroll_to(0);
        selection.follow(&shown.screen).expect("still there");
        assert!(selection.extend(&shown.screen, left(0, 1)));
        assert_eq!(
            shown.copy(&mut selection).as_deref(),
            Ok("line 4999\nline 5000")
        );
        assert!(selection.known.len() < 6);
    }

    #[test]
    fn a_word_and_a_line_are_found_whole_past_the_edges_of_the_screen() {
        // One line over nine rows, of which the screen shows four.
        let mut shown = Shown::new(10, 4, 10_000);
        let word = "abcdefgh/".repeat(9);
        shown.print(&format!(
            "before\r\nls {word} x\r\nafter\r\n1\r\n2\r\n3\r\n4"
        ));
        shown.scroll_to(7);
        assert!(shown.screen.row(0)[9].flags.contains(CellFlags::WRAPPED));
        assert!(shown.screen.row(3)[9].flags.contains(CellFlags::WRAPPED));

        let mut selection = shown.select(Unit::Word, left(4, 1));
        assert_eq!(shown.highlighted(&selection).len(), 4);
        assert_eq!(selection.text(), None);
        assert_eq!(shown.text(&mut selection), Ok(word.clone()));
        let mut selection = shown.select(Unit::Line, left(4, 1));
        assert_eq!(shown.text(&mut selection), Ok(format!("ls {word} x")));
        // They are still what they were for the next screen.
        shown.scroll_to(6);
        selection.follow(&shown.screen).expect("still there");
        assert_eq!(shown.copy(&mut selection), Ok(format!("ls {word} x")));

        // Seen by scrolling rather than read, it is found as well.
        shown.scroll_to(7);
        let mut selection = shown.select(Unit::Word, left(4, 1));
        for offset in [8, 10, 6, 4] {
            shown.scroll_to(offset);
            selection.follow(&shown.screen).expect("still there");
        }
        assert_eq!(selection.wants(), None);
        assert_eq!(selection.text(), Some(word));
    }

    #[test]
    fn a_selection_is_over_when_its_text_is_written_over() {
        let mut shown = Shown::lines(6);
        let mut selection = shown.select(Unit::Word, left(0, 1));
        assert_eq!(selection.text().as_deref(), Some("line"));

        // Elsewhere, on the same row too: nothing happens to it.
        shown.print("\x1b[1;1HLINE\x1b[2;6H9\x1b[4;1H");
        assert_eq!(shown.screen.row_text(1), "line 9");
        assert_eq!(selection.follow(&shown.screen), Ok(()));
        assert_eq!(shown.copy(&mut selection).as_deref(), Ok("line"));
        // On it, with what would be another word.
        shown.print("\x1b[2;2Ho\x1b[4;1H");
        assert_eq!(selection.follow(&shown.screen), Err(Lost));

        // The word that was selected is not one any more.
        let mut selection = shown.select(Unit::Word, left(0, 2));
        shown.print("\x1b[3;5H_\x1b[4;1H");
        assert_eq!(selection.follow(&shown.screen), Err(Lost));

        // Cleared, the screen is pushed into the history with its text.
        let mut selection = shown.select(Unit::Line, left(0, 1));
        shown.print("\x1b[2J");
        assert_eq!(selection.follow(&shown.screen), Ok(()));
        assert_eq!(shown.copy(&mut selection).as_deref(), Ok("lone 9"));
    }

    #[test]
    fn a_selection_written_over_out_of_sight_is_not_copied() {
        let mut shown = Shown::lines(20);
        // From the history down to the last line, which is on the screen of
        // the program, and back up.
        let mut selection = shown.select(Unit::Cell, right(6, 2));
        shown.scroll_to(10);
        selection.follow(&shown.screen).expect("still there");
        selection.extend(&shown.screen, left(0, 0));
        let text = shown.copy(&mut selection).expect("still there");
        assert!(text.starts_with("line 8\n") && text.ends_with("\nline 20"));

        // The program writes there: this screen does not show it.
        shown.print("\x1b[3;1HLINE\x1b[4;1H");
        assert_eq!(selection.follow(&shown.screen), Ok(()));
        assert_eq!(shown.copy(&mut selection), Err(Lost));
    }

    #[test]
    fn a_selection_is_over_when_the_history_forgets_its_text() {
        let mut shown = Shown::new(10, 4, 20);
        for line in 1..=22 {
            shown.print(&format!("line {line}\r\n"));
        }
        // The two oldest lines there are.
        shown.scroll_to(20);
        assert_eq!(shown.screen.row_text(0), "line 1");
        let mut selection = shown.select(Unit::Cell, left(0, 0));
        selection.extend(&shown.screen, right(5, 1));
        shown.scroll_to(0);
        shown.print("more\r\n");
        assert_eq!(selection.follow(&shown.screen), Ok(()));
        assert_eq!(shown.copy(&mut selection).as_deref(), Ok("line 1\nline 2"));
        // The first of them goes: the selection does, not a part of it.
        shown.print("more\r\n");
        assert_eq!(shown.copy(&mut selection.clone()), Err(Lost));
        assert_eq!(selection.follow(&shown.screen), Err(Lost));
    }

    #[test]
    fn a_selection_is_over_when_its_lines_cannot_be_followed() {
        let over = |what: &str, change: &dyn Fn(&mut Shown)| {
            let mut shown = Shown::lines(20);
            shown.scroll_to(5);
            let mut selection = shown.select(Unit::Line, left(0, 0));
            assert_eq!(shown.copy(&mut selection).as_deref(), Ok("line 13"));
            change(&mut shown);
            // Whether it is a frame or a copy that comes first.
            let mut copied = selection.clone();
            copied.doubt(&Snapshot::default());
            assert_eq!(shown.text(&mut copied), Err(Lost), "{what}");
            assert_eq!(selection.follow(&shown.screen), Err(Lost), "{what}");
        };
        let resize = |shown: &mut Shown, cols, rows| {
            shown.emulator.resize(GridSize::new(cols, rows), (0, 0));
            shown.print("");
        };
        over("narrower", &|shown| resize(shown, 5, 4));
        over("wider", &|shown| resize(shown, 30, 4));
        over("shorter", &|shown| resize(shown, 10, 2));
        over("higher", &|shown| resize(shown, 10, 8));
        over("alternate screen", &|shown| shown.print("\x1b[?1049h"));
        over("alternate screen, left", &|shown| {
            shown.print("\x1b[?1049h");
            shown.print("\x1b[?1049l");
        });
        over("history cleared", &|shown| shown.print("\x1b[3J"));
        over("cleared, and written to again", &|shown| {
            shown.print("\x1b[H\x1b[2J\x1b[3J");
            shown.print(&"line 13\r\n".repeat(20));
        });
        over("reset", &|shown| shown.print("\x1bc"));
    }

    #[test]
    fn without_numbers_a_selection_is_of_the_screen_it_was_made_on() {
        let mut shown = Shown::lines(6);
        shown.screen.lines = None;
        let mut selection = shown.select(Unit::Line, left(0, 1));
        assert_eq!(selection.wants(), None);
        assert_eq!(selection.text().as_deref(), Some("line 5"));
        // Nobody could be asked for a line.
        selection.doubt(&shown.screen);
        assert_eq!(selection.wants(), None);

        // The screen changes elsewhere.
        shown.print("x");
        shown.screen.lines = None;
        assert_eq!(selection.follow(&shown.screen), Ok(()));
        assert_eq!(shown.highlighted(&selection), [(1, 0..10)]);
        // It scrolls: the text is not there any more.
        shown.print("\r\n");
        shown.screen.lines = None;
        assert_eq!(selection.follow(&shown.screen), Err(Lost));
    }

    #[test]
    fn blanks_past_the_end_of_a_line_are_not_copied() {
        let screen = screen(10, 3, "one two\r\n\r\nend");
        let cells = |from, to| selected(&screen, Unit::Cell, from, to);
        assert_eq!(cells(left(0, 0), right(3, 0)), "one ");
        assert_eq!(cells(left(4, 0), right(8, 0)), "two");
        assert_eq!(cells(left(4, 0), right(5, 1)), "two\n");
        assert_eq!(cells(left(8, 0), right(5, 1)), "\n");
        assert_eq!(cells(left(2, 1), right(5, 1)), "");
    }

    #[test]
    fn a_wide_character_that_did_not_fit_does_not_cut_a_word() {
        let screen = screen(4, 3, "abc日本 x");
        assert_eq!(screen.text(), "abc\n日本\n x");
        let word = selected(&screen, Unit::Word, left(1, 0), left(1, 0));
        assert_eq!(word, "abc日本");
    }

    #[test]
    fn an_answer_that_brings_nothing_ends_the_selection() {
        let mut shown = Shown::lines(20);
        let mut selection = shown.select(Unit::Cell, right(6, 2));
        shown.scroll_to(10);
        selection.follow(&shown.screen).expect("still there");
        selection.extend(&shown.screen, left(0, 0));
        let wanted = selection.wants().expect("lines between");
        assert_eq!(selection.clone().fill(&wanted, Vec::new()), Err(Lost));
        // Fewer than asked for is a start.
        let some = shown
            .emulator
            .read_lines(selection.numbering(), wanted.start, 2);
        assert_eq!(selection.fill(&wanted, some), Ok(()));
        assert_eq!(selection.wants(), Some(wanted.start + 2..wanted.end));
        assert_eq!(lines_at_once(100), LINES_AT_ONCE);
        assert!(lines_at_once(u16::MAX) < 20);
    }
}
