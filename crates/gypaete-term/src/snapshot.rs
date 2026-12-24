//! Plain-data view of a terminal screen.
//!
//! Nothing here depends on the emulator: a [`Snapshot`] is what a client
//! needs to draw a terminal, whether the emulator runs in the same process or
//! on another machine.

use bitflags::bitflags;

use crate::color::Rgb;
use crate::lines::LineNumbers;

/// Size of a terminal grid, in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

impl GridSize {
    /// Smallest grid a program can reasonably draw into.
    pub const MIN: GridSize = GridSize { cols: 2, rows: 1 };

    pub const fn new(cols: u16, rows: u16) -> Self {
        Self { cols, rows }
    }

    /// Returns this size, raised to [`GridSize::MIN`] where it is smaller.
    #[must_use]
    pub fn at_least_min(self) -> Self {
        Self {
            cols: self.cols.max(Self::MIN.cols),
            rows: self.rows.max(Self::MIN.rows),
        }
    }

    pub fn cell_count(self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }
}

impl Default for GridSize {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

bitflags! {
    /// How a cell is drawn. Inverse video, dim and hidden text are already
    /// applied to the cell's colors, so a client has nothing to compute.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct CellFlags: u8 {
        const BOLD = 1;
        const ITALIC = 1 << 1;
        const UNDERLINE = 1 << 2;
        const STRIKEOUT = 1 << 3;
        /// The character is two cells wide; the next cell is its spacer.
        const WIDE = 1 << 4;
        /// Second half of a wide character: nothing to draw.
        const WIDE_SPACER = 1 << 5;
        /// On the last cell of a row: the line was too long for the screen
        /// and goes on in the next row. Nothing to draw; it is what tells a
        /// line that was cut from two lines, when text is copied.
        const WRAPPED = 1 << 6;
    }
}

/// One cell of the grid, with its colors fully resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Rgb,
    pub flags: CellFlags,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Beam,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub shape: CursorShape,
    pub color: Rgb,
}

bitflags! {
    /// Terminal modes that change how input must be encoded or routed.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Modes: u16 {
        /// Cursor keys send application sequences (`ESC O A`).
        const APP_CURSOR = 1;
        /// Pasted text must be wrapped in bracketed-paste markers.
        const BRACKETED_PASTE = 1 << 1;
        /// The alternate screen is active (full-screen programs).
        const ALT_SCREEN = 1 << 2;
        /// On the alternate screen, the wheel sends cursor keys.
        const ALTERNATE_SCROLL = 1 << 3;
        /// The program asked for mouse presses and releases.
        const MOUSE_CLICK = 1 << 4;
        /// The program also asked for movement while a button is held.
        const MOUSE_DRAG = 1 << 5;
        /// The program also asked for every movement.
        const MOUSE_MOTION = 1 << 6;
        /// Mouse events use the SGR encoding, which has no limit on the
        /// coordinates and tells which button was released.
        const MOUSE_SGR = 1 << 7;
        /// Without SGR, large coordinates are sent as UTF-8 characters.
        const MOUSE_UTF8 = 1 << 8;
        /// The program asked to be told when the terminal gains and loses
        /// the focus.
        const FOCUS = 1 << 9;
        /// The program asked for mouse events of some kind.
        const MOUSE = Self::MOUSE_CLICK.bits() | Self::MOUSE_DRAG.bits() | Self::MOUSE_MOTION.bits();
    }
}

/// The visible part of a terminal at one instant.
///
/// A snapshot is refilled in place (see [`crate::Emulator::snapshot`]) so a
/// client that redraws every frame allocates nothing once warmed up.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub size: GridSize,
    /// `size.rows` rows of `size.cols` cells, row by row.
    pub cells: Vec<Cell>,
    /// Combining characters, as `(cell index, character)` sorted by index.
    /// Kept out of [`Cell`] so the common case stays a flat, copyable array.
    pub combining: Vec<(u32, char)>,
    /// `None` when the cursor is hidden or scrolled out of view.
    pub cursor: Option<Cursor>,
    /// Number of lines the view is scrolled back into history.
    pub display_offset: usize,
    /// Which lines these rows are. `None` when whoever sent the screen does
    /// not say: a host or a daemon built before lines had numbers.
    pub lines: Option<LineNumbers>,
    pub foreground: Rgb,
    pub background: Rgb,
    pub modes: Modes,
}

// Written out so that `clone_from` reuses the allocations of the snapshot it
// overwrites: a process that keeps the last screen it sent copies one
// snapshot over another at every frame.
impl Clone for Snapshot {
    fn clone(&self) -> Self {
        let mut copy = Snapshot::default();
        copy.clone_from(self);
        copy
    }

    fn clone_from(&mut self, source: &Self) {
        let Snapshot {
            size,
            cells,
            combining,
            cursor,
            display_offset,
            lines,
            foreground,
            background,
            modes,
        } = source;
        self.size = *size;
        self.cells.clone_from(cells);
        self.combining.clone_from(combining);
        self.cursor = *cursor;
        self.display_offset = *display_offset;
        self.lines = *lines;
        self.foreground = *foreground;
        self.background = *background;
        self.modes = *modes;
    }
}

impl Snapshot {
    /// Returns the cells of `row`, or an empty slice if it is out of range.
    pub fn row(&self, row: u16) -> &[Cell] {
        let cols = usize::from(self.size.cols);
        let start = usize::from(row) * cols;
        self.cells.get(start..start + cols).unwrap_or(&[])
    }

    /// Returns the text of `row` with trailing blanks removed. Meant for tests
    /// and debugging, not for rendering.
    pub fn row_text(&self, row: u16) -> String {
        let cols = usize::from(self.size.cols);
        let start = usize::from(row) * cols;
        let mut text = String::new();
        for (offset, cell) in self.row(row).iter().enumerate() {
            if cell.flags.contains(CellFlags::WIDE_SPACER) {
                continue;
            }
            text.push(cell.ch);
            let index = (start + offset) as u32;
            let first = self.combining.partition_point(|(at, _)| *at < index);
            for (_, ch) in self.combining[first..]
                .iter()
                .take_while(|(at, _)| *at == index)
            {
                text.push(*ch);
            }
        }
        text.truncate(text.trim_end().len());
        text
    }

    /// Returns the visible text, one line per row, trailing blank rows removed.
    pub fn text(&self) -> String {
        let rows: Vec<String> = (0..self.size.rows).map(|row| self.row_text(row)).collect();
        let used = rows
            .iter()
            .rposition(|row| !row.is_empty())
            .map_or(0, |last| last + 1);
        rows[..used].join("\n")
    }
}
