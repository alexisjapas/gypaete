//! Terminal emulation: bytes in, grid of cells out.
//!
//! The emulation itself is `alacritty_terminal` (ADR 0005). This module is the
//! only place that knows about it: everything it exposes is plain data from
//! [`crate::snapshot`], so the emulator can be swapped or moved to another
//! process without touching a client.

use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    Color, CursorShape as AnsiCursorShape, NamedColor, Processor, Rgb as AnsiRgb,
};
use parking_lot::Mutex;

use crate::color::{Palette, Rgb};
use crate::scheme::{self, Listener};
use crate::snapshot::{Cell, CellFlags, Cursor, CursorShape, GridSize, Modes, Snapshot};

/// How far dim text is pulled toward the background.
const DIM_AMOUNT: f32 = 0.34;

/// Settings of an [`Emulator`].
#[derive(Clone, Debug)]
pub struct EmulatorConfig {
    /// Number of lines kept above the screen.
    pub scrollback_lines: usize,
    pub palette: Palette,
}

impl Default for EmulatorConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: 10_000,
            palette: Palette::default(),
        }
    }
}

/// Something the emulator needs from its owner after consuming output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmulatorEvent {
    /// Bytes to send back to the program: answers to the queries it made
    /// (device attributes, cursor position, colors...). Full-screen programs
    /// wait for these, so they must reach the pseudo-terminal promptly.
    Reply(Vec<u8>),
    /// The program set the window title, or reset it with `None`.
    Title(Option<String>),
    Bell,
    /// The program asked to copy this text to the clipboard (OSC 52).
    ClipboardStore(String),
}

/// A terminal emulator with no pseudo-terminal attached.
pub struct Emulator {
    term: Term<EventQueue>,
    parser: Processor,
    queue: EventQueue,
    pending: Vec<EmulatorEvent>,
    palette: Palette,
    /// What the program wants to know of whether it is dark or light.
    scheme: Listener,
    size: GridSize,
    /// Cell size in pixels, reported to programs that ask for it.
    cell_pixels: (u16, u16),
}

impl fmt::Debug for Emulator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Emulator")
            .field("size", &self.size)
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

impl Emulator {
    pub fn new(size: GridSize, config: EmulatorConfig) -> Self {
        let size = size.at_least_min();
        let queue = EventQueue::default();
        let term_config = Config {
            scrolling_history: config.scrollback_lines,
            ..Config::default()
        };
        let term = Term::new(term_config, &TermSize(size), queue.clone());
        Self {
            term,
            parser: Processor::new(),
            queue,
            pending: Vec::new(),
            palette: config.palette,
            scheme: Listener::default(),
            size,
            cell_pixels: (0, 0),
        }
    }

    /// Resolves colors with `palette` from here on, and answers with it the
    /// programs that ask for colors. Returns the palette it replaces.
    ///
    /// The emulator keeps which color was asked for, not what it looked
    /// like: what is on the screen already changes too. The colors a
    /// program gave as red, green and blue stay what they are.
    pub fn set_palette(&mut self, palette: Palette) -> Palette {
        std::mem::replace(&mut self.palette, palette)
    }

    /// Goes to `palette` as [`Self::set_palette`] does, for good: a program
    /// that asked to be told of it is. Returns what to send to it.
    #[must_use = "the program waits for it"]
    pub fn change_palette(&mut self, palette: Palette) -> Option<Vec<u8>> {
        let replaced = self.set_palette(palette);
        (self.scheme.on && replaced != self.palette).then(|| scheme::report(self.palette.is_dark()))
    }

    /// Feeds program output to the emulator.
    pub fn advance(&mut self, bytes: &[u8]) {
        let asked = self.scheme.read(bytes);
        self.parser.advance(&mut self.term, bytes);
        self.collect_events();
        for _ in 0..asked {
            let answer = scheme::report(self.palette.is_dark());
            self.pending.push(EmulatorEvent::Reply(answer));
        }
    }

    /// Takes the events produced since the last call.
    pub fn take_events(&mut self) -> Vec<EmulatorEvent> {
        std::mem::take(&mut self.pending)
    }

    /// When a synchronized update is in progress, returns the instant after
    /// which it must be forced to end (see [`Emulator::end_expired_sync`]).
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Ends a synchronized update whose deadline has passed.
    ///
    /// A program may open a synchronized update (output is buffered so the
    /// screen never shows a half-drawn frame) and then stall or die. Without
    /// this, the screen would stay frozen until its next byte. Returns `true`
    /// if the screen changed.
    pub fn end_expired_sync(&mut self, now: Instant) -> bool {
        match self.sync_deadline() {
            Some(deadline) if deadline <= now => {
                self.parser.stop_sync(&mut self.term);
                self.collect_events();
                true
            }
            _ => false,
        }
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Resizes the grid. `cell_pixels` is the size of one cell, for programs
    /// that ask for pixel dimensions; pass `(0, 0)` when unknown.
    pub fn resize(&mut self, size: GridSize, cell_pixels: (u16, u16)) {
        let size = size.at_least_min();
        self.cell_pixels = cell_pixels;
        if size != self.size {
            self.size = size;
            self.term.resize(TermSize(size));
        }
    }

    /// Scrolls the view by `lines`: positive moves back into history.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
        self.forget_scrolling();
    }

    /// Places the view `offset` lines back into the history, or at the
    /// start of the history when it is shorter than that.
    ///
    /// An emulator has one view. Whoever shows the screen to several
    /// clients, each at its own place in the history, moves it for each
    /// reading: see [`Emulator::display_offset`] for what to leave it on.
    pub fn scroll_to(&mut self, offset: usize) {
        let offset = offset.min(self.history_size());
        if offset == self.display_offset() {
            return;
        }
        self.term.scroll_display(Scroll::Bottom);
        if offset != 0 {
            let lines = i32::try_from(offset).unwrap_or(i32::MAX);
            self.term.scroll_display(Scroll::Delta(lines));
        }
        self.forget_scrolling();
    }

    /// How many lines back into the history the view is.
    ///
    /// A view that is scrolled back stays on the same lines while the
    /// program writes: it moves back by as many lines as are added below
    /// it, until it reaches the start of the history. The difference with
    /// where it was placed is therefore how many lines were added.
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// How many lines the history holds, the screen not counted.
    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Scrolling makes the terminal announce that the pointer may be over
    /// something else. Nothing here uses that, and what is not taken away
    /// would pile up until the program next writes.
    fn forget_scrolling(&mut self) {
        self.queue
            .0
            .lock()
            .retain(|event| !matches!(event, Event::MouseCursorDirty));
    }

    pub fn modes(&self) -> Modes {
        convert_modes(*self.term.mode())
    }

    /// What the terminal holds, its history and then its screen, as bytes
    /// that write it again: an emulator that is given them shows the same
    /// lines, with their colors, and has its cursor below them.
    ///
    /// It is what a program could have printed, and nothing else: text and
    /// the sequences that set colors and styles. So it can be kept in a
    /// file, read by another version, and looked at with `cat`.
    ///
    /// The lines are those of the main screen. A program that draws on the
    /// alternate one, as an editor does, is taken off it first: what it
    /// showed there is not kept, and it draws again when it is started.
    pub fn contents(&mut self) -> Vec<u8> {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            self.advance(b"\x1b[?1049l");
        }
        let grid = self.term.grid();
        let columns = grid.columns();
        let top = -i32::try_from(grid.history_size()).unwrap_or(i32::MAX);
        let bottom = i32::try_from(grid.screen_lines()).unwrap_or(i32::MAX);
        // Where a line ends: after its last cell that shows something, or
        // at the edge of the screen when it goes on in the next row.
        let end_of = |line: i32| {
            let row = &grid[Line(line)];
            if columns > 0 && row[Column(columns - 1)].flags.contains(Flags::WRAPLINE) {
                return (columns, true);
            }
            let used = (0..columns)
                .rev()
                .find(|column| !is_blank(&row[Column(*column)]))
                .map_or(0, |last| last + 1);
            (used, false)
        };
        // The rows below the last one that shows something are not lines.
        let Some(last) = (top..bottom).rev().find(|line| end_of(*line).0 > 0) else {
            return Vec::new();
        };

        let mut out = String::new();
        let mut look = Look::PLAIN;
        for line in top..=last {
            let row = &grid[Line(line)];
            let (end, wrapped) = end_of(line);
            for column in 0..end {
                let cell = &row[Column(column)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let wanted = Look::of(cell);
                if wanted != look {
                    wanted.write(&mut out);
                    look = wanted;
                }
                // Where a tab was written the emulator keeps a tab, for
                // copying text out; what shows there is a blank.
                out.push(if cell.c == '\t' { ' ' } else { cell.c });
                out.extend(cell.zerowidth().into_iter().flatten());
            }
            // A line that goes on is not ended: the emulator that reads
            // this cuts it again, where its own screen ends.
            if !wrapped {
                // The background of the last cell would be that of the
                // rest of the row.
                if look != Look::PLAIN {
                    Look::PLAIN.write(&mut out);
                    look = Look::PLAIN;
                }
                out.push_str("\r\n");
            }
        }
        if look != Look::PLAIN {
            Look::PLAIN.write(&mut out);
        }
        out.into_bytes()
    }

    /// Fills `out` with the visible screen, reusing its allocations.
    pub fn snapshot(&self, out: &mut Snapshot) {
        let content = self.term.renderable_content();
        let cols = usize::from(self.size.cols);
        let rows = usize::from(self.size.rows);
        let display_offset = content.display_offset;

        let foreground = self.resolve(Color::Named(NamedColor::Foreground), content.colors);
        let background = self.resolve(Color::Named(NamedColor::Background), content.colors);
        let blank = Cell {
            ch: ' ',
            fg: foreground,
            bg: background,
            flags: CellFlags::empty(),
        };

        out.size = self.size;
        out.display_offset = display_offset;
        out.foreground = foreground;
        out.background = background;
        out.modes = convert_modes(content.mode);
        out.combining.clear();
        out.cells.clear();
        out.cells.resize(cols * rows, blank);

        // Grid lines are numbered from the top of the screen, history being
        // negative: shifting by the scroll offset gives the row in the view.
        let view_row = |line: i32| usize::try_from(i64::from(line) + display_offset as i64).ok();

        for indexed in content.display_iter {
            let Some(row) = view_row(indexed.point.line.0) else {
                continue;
            };
            let col = indexed.point.column.0;
            if row >= rows || col >= cols {
                continue;
            }
            let index = row * cols + col;
            out.cells[index] = self.convert_cell(indexed.cell, content.colors);
            if let Some(extra) = indexed.cell.zerowidth() {
                out.combining
                    .extend(extra.iter().map(|ch| (index as u32, *ch)));
            }
        }

        out.cursor = None;
        let shape = match content.cursor.shape {
            AnsiCursorShape::Block => Some(CursorShape::Block),
            AnsiCursorShape::HollowBlock => Some(CursorShape::HollowBlock),
            AnsiCursorShape::Beam => Some(CursorShape::Beam),
            AnsiCursorShape::Underline => Some(CursorShape::Underline),
            AnsiCursorShape::Hidden => None,
        };
        if let (Some(shape), Some(row)) = (shape, view_row(content.cursor.point.line.0)) {
            let col = content.cursor.point.column.0;
            if row < rows && col < cols {
                out.cursor = Some(Cursor {
                    col: col as u16,
                    row: row as u16,
                    shape,
                    color: self.resolve(Color::Named(NamedColor::Cursor), content.colors),
                });
            }
        }
    }

    fn convert_cell(&self, cell: &TermCell, colors: &Colors) -> Cell {
        let mut fg = self.resolve(cell.fg, colors);
        let mut bg = self.resolve(cell.bg, colors);
        if cell.flags.contains(Flags::DIM) {
            fg = fg.mix(bg, DIM_AMOUNT);
        }
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }

        let mut flags = CellFlags::empty();
        flags.set(CellFlags::BOLD, cell.flags.contains(Flags::BOLD));
        flags.set(CellFlags::ITALIC, cell.flags.contains(Flags::ITALIC));
        flags.set(
            CellFlags::UNDERLINE,
            cell.flags.intersects(Flags::ALL_UNDERLINES),
        );
        flags.set(CellFlags::STRIKEOUT, cell.flags.contains(Flags::STRIKEOUT));
        flags.set(CellFlags::WIDE, cell.flags.contains(Flags::WIDE_CHAR));
        flags.set(
            CellFlags::WIDE_SPACER,
            cell.flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER),
        );
        flags.set(CellFlags::WRAPPED, cell.flags.contains(Flags::WRAPLINE));

        Cell {
            // The emulator remembers where a tab was written, for copying
            // text out; on screen a tab is only the blank it left.
            ch: if cell.c == '\t' { ' ' } else { cell.c },
            fg,
            bg,
            flags,
        }
    }

    /// Resolves a color to RGB: a value set by the program wins over the
    /// palette.
    fn resolve(&self, color: Color, colors: &Colors) -> Rgb {
        match color {
            Color::Spec(rgb) => from_ansi(rgb),
            Color::Indexed(index) => {
                colors[usize::from(index)].map_or_else(|| self.palette.indexed(index), from_ansi)
            }
            Color::Named(name) => {
                colors[name].map_or_else(|| self.default_color(name as usize), from_ansi)
            }
        }
    }

    /// Palette color for an index of the emulator's color table: 0-255 are
    /// the indexed colors, the rest are the named colors above them.
    fn default_color(&self, index: usize) -> Rgb {
        let palette = &self.palette;
        const BACKGROUND: usize = NamedColor::Background as usize;
        const CURSOR: usize = NamedColor::Cursor as usize;
        const DIM_BLACK: usize = NamedColor::DimBlack as usize;
        const DIM_WHITE: usize = NamedColor::DimWhite as usize;
        const DIM_FOREGROUND: usize = NamedColor::DimForeground as usize;
        match index {
            0..=255 => palette.indexed(index as u8),
            BACKGROUND => palette.background,
            CURSOR => palette.cursor,
            DIM_BLACK..=DIM_WHITE => {
                palette.ansi[index - DIM_BLACK].mix(palette.background, DIM_AMOUNT)
            }
            DIM_FOREGROUND => palette.foreground.mix(palette.background, DIM_AMOUNT),
            // The foreground itself, its bright variant, and anything unknown.
            _ => palette.foreground,
        }
    }

    fn collect_events(&mut self) {
        let events = std::mem::take(&mut *self.queue.0.lock());
        for event in events {
            match event {
                Event::PtyWrite(text) if text == scheme::MODE_UNKNOWN => {
                    let answer = scheme::mode_report(self.scheme.on);
                    self.pending.push(EmulatorEvent::Reply(answer));
                }
                Event::PtyWrite(text) => self.pending.push(EmulatorEvent::Reply(text.into_bytes())),
                Event::ColorRequest(index, format) => {
                    let color = self.term.colors()[index]
                        .map_or_else(|| self.default_color(index), from_ansi);
                    let reply = format(AnsiRgb {
                        r: color.r,
                        g: color.g,
                        b: color.b,
                    });
                    self.pending.push(EmulatorEvent::Reply(reply.into_bytes()));
                }
                Event::TextAreaSizeRequest(format) => {
                    let reply = format(WindowSize {
                        num_lines: self.size.rows,
                        num_cols: self.size.cols,
                        cell_width: self.cell_pixels.0,
                        cell_height: self.cell_pixels.1,
                    });
                    self.pending.push(EmulatorEvent::Reply(reply.into_bytes()));
                }
                Event::Title(title) => self.pending.push(EmulatorEvent::Title(Some(title))),
                Event::ResetTitle => self.pending.push(EmulatorEvent::Title(None)),
                Event::Bell => self.pending.push(EmulatorEvent::Bell),
                Event::ClipboardStore(_, text) => {
                    self.pending.push(EmulatorEvent::ClipboardStore(text));
                }
                // Reading the clipboard on a program's request would let any
                // program running in the terminal exfiltrate it: not answered.
                Event::ClipboardLoad(..) => {}
                // Redraw and lifecycle are driven by the owner, not by these.
                Event::Wakeup
                | Event::MouseCursorDirty
                | Event::CursorBlinkingChange
                | Event::Exit
                | Event::ChildExit(_) => {}
            }
        }
    }
}

/// Whether a cell shows nothing: what is past the last cell of a line that
/// does is not part of the line.
fn is_blank(cell: &TermCell) -> bool {
    (cell.c == ' ' || cell.c == '\t')
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell
            .flags
            .intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
        && cell.zerowidth().is_none()
}

/// How a cell is drawn, as a program sets it: its colors as they were
/// named, not as a palette resolves them.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    fg: Color,
    bg: Color,
    flags: Flags,
}

impl Look {
    /// What a terminal draws with before a program said anything.
    const PLAIN: Look = Look {
        fg: Color::Named(NamedColor::Foreground),
        bg: Color::Named(NamedColor::Background),
        flags: Flags::empty(),
    };

    /// The flags that say how a cell is drawn; the others say what a cell
    /// is, such as half of a wide character.
    const DRAWN: Flags = Flags::BOLD
        .union(Flags::DIM)
        .union(Flags::ITALIC)
        .union(Flags::ALL_UNDERLINES)
        .union(Flags::INVERSE)
        .union(Flags::HIDDEN)
        .union(Flags::STRIKEOUT);

    fn of(cell: &TermCell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags.intersection(Self::DRAWN),
        }
    }

    /// Writes the sequence that sets this look, whatever the one before
    /// was.
    fn write(self, out: &mut String) {
        use std::fmt::Write as _;

        out.push_str("\x1b[0");
        let styles = [
            (Flags::BOLD, ";1"),
            (Flags::DIM, ";2"),
            (Flags::ITALIC, ";3"),
            (Flags::UNDERLINE, ";4"),
            (Flags::DOUBLE_UNDERLINE, ";4:2"),
            (Flags::UNDERCURL, ";4:3"),
            (Flags::DOTTED_UNDERLINE, ";4:4"),
            (Flags::DASHED_UNDERLINE, ";4:5"),
            (Flags::INVERSE, ";7"),
            (Flags::HIDDEN, ";8"),
            (Flags::STRIKEOUT, ";9"),
        ];
        for (flag, code) in styles {
            if self.flags.contains(flag) {
                out.push_str(code);
            }
        }
        // The codes of the foreground; those of the background are ten
        // above. Writing to a string does not fail.
        for (color, shift) in [(self.fg, 0), (self.bg, 10)] {
            let _ = match color {
                Color::Named(name) => match name as usize {
                    index @ 0..=7 => write!(out, ";{}", 30 + shift + index),
                    index @ 8..=15 => write!(out, ";{}", 82 + shift + index),
                    // The color a terminal has without being told.
                    _ => Ok(()),
                },
                Color::Indexed(index) => write!(out, ";{};5;{index}", 38 + shift),
                Color::Spec(rgb) => {
                    write!(out, ";{};2;{};{};{}", 38 + shift, rgb.r, rgb.g, rgb.b)
                }
            };
        }
        out.push('m');
    }
}

/// Receives the events `alacritty_terminal` emits while parsing. They are
/// queued and handled once parsing returns, when `&mut Term` is free again.
#[derive(Clone, Default)]
struct EventQueue(Arc<Mutex<Vec<Event>>>);

impl EventListener for EventQueue {
    fn send_event(&self, event: Event) {
        self.0.lock().push(event);
    }
}

struct TermSize(GridSize);

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.0.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.0.cols)
    }
}

fn from_ansi(rgb: AnsiRgb) -> Rgb {
    Rgb::new(rgb.r, rgb.g, rgb.b)
}

fn convert_modes(mode: TermMode) -> Modes {
    let mut modes = Modes::empty();
    modes.set(Modes::APP_CURSOR, mode.contains(TermMode::APP_CURSOR));
    modes.set(
        Modes::BRACKETED_PASTE,
        mode.contains(TermMode::BRACKETED_PASTE),
    );
    modes.set(Modes::ALT_SCREEN, mode.contains(TermMode::ALT_SCREEN));
    modes.set(
        Modes::ALTERNATE_SCROLL,
        mode.contains(TermMode::ALTERNATE_SCROLL),
    );
    modes.set(
        Modes::MOUSE_CLICK,
        mode.contains(TermMode::MOUSE_REPORT_CLICK),
    );
    modes.set(Modes::MOUSE_DRAG, mode.contains(TermMode::MOUSE_DRAG));
    modes.set(Modes::MOUSE_MOTION, mode.contains(TermMode::MOUSE_MOTION));
    modes.set(Modes::MOUSE_SGR, mode.contains(TermMode::SGR_MOUSE));
    modes.set(Modes::MOUSE_UTF8, mode.contains(TermMode::UTF8_MOUSE));
    modes.set(Modes::FOCUS, mode.contains(TermMode::FOCUS_IN_OUT));
    modes
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn emulator(cols: u16, rows: u16) -> Emulator {
        Emulator::new(GridSize::new(cols, rows), EmulatorConfig::default())
    }

    fn snapshot(emulator: &Emulator) -> Snapshot {
        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        snapshot
    }

    #[test]
    fn prints_text_and_moves_the_cursor() {
        let mut emulator = emulator(20, 4);
        emulator.advance(b"hello\r\nworld");

        let snapshot = snapshot(&emulator);
        assert_eq!(snapshot.text(), "hello\nworld");
        let cursor = snapshot.cursor.expect("cursor is visible by default");
        assert_eq!((cursor.col, cursor.row), (5, 1));
        assert_eq!(snapshot.cells.len(), 20 * 4);
    }

    #[test]
    fn resolves_colors_and_attributes() {
        let mut emulator = emulator(20, 2);
        // Bold red, then truecolor on an indexed background, then inverse.
        emulator.advance(b"\x1b[1;31mA\x1b[0m");
        emulator.advance(b"\x1b[38;2;1;2;3;48;5;196mB\x1b[0m");
        emulator.advance(b"\x1b[7mC\x1b[0m");

        let snapshot = snapshot(&emulator);
        let palette = Palette::default();
        let row = snapshot.row(0);

        assert_eq!(row[0].ch, 'A');
        assert_eq!(row[0].fg, palette.ansi[1]);
        assert!(row[0].flags.contains(CellFlags::BOLD));

        assert_eq!(row[1].fg, Rgb::new(1, 2, 3));
        assert_eq!(row[1].bg, Rgb::new(255, 0, 0));

        // Inverse video is applied for the client.
        assert_eq!(row[2].fg, palette.background);
        assert_eq!(row[2].bg, palette.foreground);
    }

    #[test]
    fn wide_and_combining_characters() {
        let mut emulator = emulator(10, 1);
        emulator.advance("日e\u{301}x".as_bytes());

        let snapshot = snapshot(&emulator);
        let row = snapshot.row(0);
        assert!(row[0].flags.contains(CellFlags::WIDE));
        assert!(row[1].flags.contains(CellFlags::WIDE_SPACER));
        assert_eq!(row[2].ch, 'e');
        assert_eq!(snapshot.combining, vec![(2, '\u{301}')]);
        assert_eq!(snapshot.row_text(0), "日e\u{301}x");
    }

    #[test]
    fn a_line_too_long_for_the_screen_is_marked_where_it_is_cut() {
        let mut emulator = emulator(4, 6);
        emulator.advance(b"abcdefghij\r\nkl\r\nmnop\r\nq");

        let snapshot = snapshot(&emulator);
        assert_eq!(snapshot.text(), "abcd\nefgh\nij\nkl\nmnop\nq");
        let wrapped = |row: u16| {
            let cells = snapshot.row(row);
            // Only the last cell of a row says it.
            assert!(
                cells[..3]
                    .iter()
                    .all(|cell| !cell.flags.contains(CellFlags::WRAPPED))
            );
            cells[3].flags.contains(CellFlags::WRAPPED)
        };
        // The first line fills two rows and goes on in a third. A row that
        // is exactly full and ends its line, the fifth, is not marked.
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(wrapped),
            [true, true, false, false, false, false]
        );
    }

    #[test]
    fn answers_queries_from_the_program() {
        let mut emulator = emulator(80, 24);
        // Primary device attributes, then cursor position report.
        emulator.advance(b"\x1b[c");
        emulator.advance(b"ab\x1b[6n");

        let replies: Vec<Vec<u8>> = emulator
            .take_events()
            .into_iter()
            .filter_map(|event| match event {
                EmulatorEvent::Reply(bytes) => Some(bytes),
                _ => None,
            })
            .collect();
        assert_eq!(replies.len(), 2);
        assert!(replies[0].starts_with(b"\x1b[?"));
        assert_eq!(replies[1], b"\x1b[1;3R");
        assert!(emulator.take_events().is_empty());
    }

    #[test]
    fn answers_color_queries_from_the_palette() {
        let mut emulator = emulator(80, 24);
        // OSC 11: what is the background color?
        emulator.advance(b"\x1b]11;?\x07");

        let events = emulator.take_events();
        let [EmulatorEvent::Reply(reply)] = events.as_slice() else {
            panic!("expected one reply, got {events:?}");
        };
        let reply = String::from_utf8_lossy(reply);
        assert!(reply.starts_with("\x1b]11;rgb:1818/1818/1818"), "{reply:?}");
    }

    #[test]
    fn another_palette_changes_what_is_on_the_screen_already() {
        let mut emulator = emulator(80, 24);
        // The second color of the palette, then one given in full.
        emulator.advance(b"\x1b[31ma\x1b[38;2;1;2;3mb");
        assert_eq!(emulator.set_palette(Palette::marble()), Palette::default());

        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        let palette = Palette::marble();
        assert_eq!(snapshot.background, palette.background);
        assert_eq!(snapshot.row(0)[0].fg, palette.ansi[1]);
        assert_eq!(snapshot.row(0)[1].fg, Rgb::new(1, 2, 3));

        emulator.advance(b"\x1b]11;?\x07");
        let events = emulator.take_events();
        let [EmulatorEvent::Reply(reply)] = events.as_slice() else {
            panic!("expected one reply, got {events:?}");
        };
        let reply = String::from_utf8_lossy(reply);
        assert!(reply.starts_with("\x1b]11;rgb:fafa/f7f7/f4f4"), "{reply:?}");
    }

    #[test]
    fn a_program_that_asked_to_be_is_told_of_another_palette() {
        let mut emulator = emulator(80, 24);
        // One that did not ask is left alone.
        assert_eq!(emulator.change_palette(Palette::marble()), None);
        emulator.advance(b"\x1b[?2031h");
        let told = |told: &[u8]| Some(told.to_vec());
        assert_eq!(emulator.change_palette(Palette::marble()), None);
        assert_eq!(
            emulator.change_palette(Palette::porphyry()),
            told(b"\x1b[?997;1n")
        );
        assert_eq!(
            emulator.change_palette(Palette::marble()),
            told(b"\x1b[?997;2n")
        );
        // To read the screen in other colors changes nothing for it.
        emulator.set_palette(Palette::porphyry());
        emulator.set_palette(Palette::marble());
        assert_eq!(emulator.take_events(), []);
        emulator.advance(b"\x1b[?2031l");
        assert_eq!(emulator.change_palette(Palette::porphyry()), None);
    }

    #[test]
    fn a_program_can_ask_whether_the_terminal_is_dark() {
        let mut emulator = emulator(80, 24);
        let reply = |bytes: &[u8]| EmulatorEvent::Reply(bytes.to_vec());
        emulator.advance(b"\x1b[?996n\x1b[?2031$p");
        assert_eq!(
            emulator.take_events(),
            [reply(b"\x1b[?2031;2$y"), reply(b"\x1b[?997;1n")]
        );
        emulator.advance(b"\x1b[?2031h\x1b[?2031$p");
        assert_eq!(emulator.take_events(), [reply(b"\x1b[?2031;1$y")]);
    }

    #[test]
    fn reports_title_and_bell() {
        let mut emulator = emulator(80, 24);
        emulator.advance(b"\x1b]0;agent\x07\x07");

        assert_eq!(
            emulator.take_events(),
            vec![
                EmulatorEvent::Title(Some("agent".to_owned())),
                EmulatorEvent::Bell
            ]
        );
    }

    #[test]
    fn tracks_input_modes() {
        let mut emulator = emulator(80, 24);
        // Alternate scroll is on until a program turns it off, as in xterm.
        assert_eq!(emulator.modes(), Modes::ALTERNATE_SCROLL);

        // Application cursor keys, bracketed paste, alternate screen.
        emulator.advance(b"\x1b[?1h\x1b[?2004h\x1b[?1049h");
        let modes = emulator.modes();
        assert!(modes.contains(Modes::APP_CURSOR | Modes::BRACKETED_PASTE | Modes::ALT_SCREEN));

        emulator.advance(b"\x1b[?1049l");
        assert!(!emulator.modes().contains(Modes::ALT_SCREEN));

        // Mouse: presses with the SGR encoding, then movement while dragging.
        assert!(!emulator.modes().intersects(Modes::MOUSE));
        emulator.advance(b"\x1b[?1000h\x1b[?1006h");
        let modes = emulator.modes();
        assert!(modes.contains(Modes::MOUSE_CLICK | Modes::MOUSE_SGR));
        assert!(!modes.intersects(Modes::MOUSE_DRAG | Modes::MOUSE_MOTION));
        emulator.advance(b"\x1b[?1002h");
        assert!(emulator.modes().contains(Modes::MOUSE_DRAG));
        emulator.advance(b"\x1b[?1000l\x1b[?1002l");
        assert!(!emulator.modes().intersects(Modes::MOUSE));

        // Being told about the focus.
        assert!(!emulator.modes().contains(Modes::FOCUS));
        emulator.advance(b"\x1b[?1004h");
        assert!(emulator.modes().contains(Modes::FOCUS));
        emulator.advance(b"\x1b[?1004l");
        assert!(!emulator.modes().contains(Modes::FOCUS));
    }

    #[test]
    fn scrolls_back_into_history() {
        let mut emulator = emulator(10, 3);
        for line in 1..=6 {
            emulator.advance(format!("line{line}\r\n").as_bytes());
        }
        assert_eq!(snapshot(&emulator).row_text(0), "line5");

        emulator.scroll(2);
        let scrolled = snapshot(&emulator);
        assert_eq!(scrolled.display_offset, 2);
        assert_eq!(scrolled.row_text(0), "line3");
        // The cursor sits below the visible rows once scrolled back.
        assert_eq!(scrolled.cursor, None);

        emulator.scroll_to(0);
        assert_eq!(snapshot(&emulator).display_offset, 0);
    }

    #[test]
    fn the_view_is_placed_anywhere_in_the_history() {
        let mut emulator = emulator(10, 3);
        for line in 1..=6 {
            emulator.advance(format!("line{line}\r\n").as_bytes());
        }
        // Six lines and the one the cursor is on, three of them on screen.
        assert_eq!(emulator.history_size(), 4);
        assert_eq!(emulator.display_offset(), 0);

        emulator.scroll_to(3);
        assert_eq!(emulator.display_offset(), 3);
        assert_eq!(snapshot(&emulator).row_text(0), "line2");
        // From anywhere to anywhere, not from where it was.
        emulator.scroll_to(1);
        assert_eq!(emulator.display_offset(), 1);
        assert_eq!(snapshot(&emulator).row_text(0), "line4");
        // No further than the history goes.
        emulator.scroll_to(50);
        assert_eq!(emulator.display_offset(), 4);
        assert_eq!(snapshot(&emulator).row_text(0), "line1");
        emulator.scroll_to(0);
        assert_eq!(emulator.display_offset(), 0);
        assert_eq!(snapshot(&emulator).row_text(0), "line5");

        // Where it is placed tells how many lines are added afterwards.
        emulator.scroll_to(2);
        emulator.advance(b"line7\r\nline8\r\nline9\r\n");
        assert_eq!(emulator.display_offset(), 5);
        assert_eq!(emulator.history_size(), 7);
        // Nothing of all this is left for the owner to find.
        assert_eq!(emulator.take_events(), []);
        assert!(emulator.queue.0.lock().is_empty());
    }

    #[test]
    fn output_does_not_move_a_view_that_is_scrolled_back() {
        let mut emulator = emulator(10, 3);
        emulator.advance(b"line1\r\nline2\r\nline3\r\nline4\r\nline5");
        emulator.scroll(2);
        let before = snapshot(&emulator);
        assert_eq!(before.text(), "line1\nline2\nline3");

        // What is printed goes below, and the view stays on the same
        // lines: a selection can be made there while a program writes.
        emulator.advance(b"\r\nline6\r\nline7");
        let after = snapshot(&emulator);
        assert_eq!(after.text(), before.text());
        assert_eq!(after.display_offset, 4);
    }

    #[test]
    fn resize_changes_the_grid() {
        let mut emulator = emulator(10, 3);
        emulator.advance(b"abc");
        emulator.resize(GridSize::new(40, 10), (8, 16));

        let snapshot = snapshot(&emulator);
        assert_eq!(snapshot.size, GridSize::new(40, 10));
        assert_eq!(snapshot.cells.len(), 400);
        assert_eq!(snapshot.row_text(0), "abc");
    }

    #[test]
    fn synchronized_update_is_buffered_until_it_ends() {
        let mut emulator = emulator(20, 2);
        emulator.advance(b"\x1b[?2026hpartial");
        assert_eq!(snapshot(&emulator).text(), "");
        assert!(emulator.sync_deadline().is_some());

        emulator.advance(b" frame\x1b[?2026l");
        assert_eq!(snapshot(&emulator).text(), "partial frame");
        assert!(emulator.sync_deadline().is_none());
    }

    #[test]
    fn stalled_synchronized_update_is_forced_to_end() {
        let mut emulator = emulator(20, 2);
        emulator.advance(b"\x1b[?2026hstalled");
        let deadline = emulator.sync_deadline().expect("update is in progress");

        assert!(!emulator.end_expired_sync(deadline - Duration::from_millis(1)));
        assert_eq!(snapshot(&emulator).text(), "");

        assert!(emulator.end_expired_sync(deadline));
        assert_eq!(snapshot(&emulator).text(), "stalled");
    }

    /// Every line an emulator holds, from the start of its history to the
    /// last row that shows something.
    fn lines(emulator: &mut Emulator) -> Vec<Vec<Cell>> {
        let history = emulator.history_size();
        let rows = usize::from(emulator.size().rows);
        let mut lines = Vec::new();
        for line in 0..history + rows {
            emulator.scroll_to(history.saturating_sub(line));
            let row = line.saturating_sub(history);
            lines.push(snapshot(emulator).row(row as u16).to_vec());
        }
        emulator.scroll_to(0);
        let shows = |row: &Vec<Cell>| {
            row.iter()
                .any(|cell| cell.ch != ' ' || cell.bg != row[0].bg || !cell.flags.is_empty())
        };
        let used = lines.iter().rposition(shows).map_or(0, |last| last + 1);
        lines.truncate(used);
        lines
    }

    #[test]
    fn what_a_terminal_holds_is_written_again_from_its_contents() {
        let mut first = emulator(20, 5);
        first.advance("\x1b[31mred\x1b[0m plain \x1b[1;4;38;5;208mbold\x1b[0m\r\n".as_bytes());
        first.advance("\x1b[3;9;48;2;10;20;30m on a background    \x1b[0m\r\n".as_bytes());
        first.advance("a line that is longer than the screen is wide, and goes on\r\n".as_bytes());
        first.advance("wide: 日本語, e\u{301}, \x1b[7minverse\x1b[0m\r\n".as_bytes());
        first.advance("\x1b[4:3;92mcurly\x1b[0m \x1b[2;100mdim\x1b[0m\ttab\r\n\r\n".as_bytes());
        for line in 0..12 {
            first.advance(format!("line {line}\r\n").as_bytes());
        }
        first.advance(b"the last line, which is not ended");
        assert!(first.history_size() > 10, "the history is part of it");

        let contents = first.contents();
        let mut second = emulator(20, 5);
        second.advance(&contents);
        assert_eq!(lines(&mut second), lines(&mut first));
        // Nothing in it asks anything of a terminal.
        assert_eq!(second.take_events(), Vec::new());
        // The program that is started next writes below.
        second.advance(b"$ ");
        let all = lines(&mut second);
        let text = |row: &Vec<Cell>| row.iter().map(|cell| cell.ch).collect::<String>();
        assert_eq!(text(&all[all.len() - 1]).trim_end(), "$");
        assert_eq!(text(&all[all.len() - 2]).trim_end(), " is not ended");

        // On a screen of another width, a long line is cut elsewhere.
        let mut wider = emulator(40, 5);
        wider.advance(&contents);
        let all = lines(&mut wider);
        assert_eq!(text(&all[2]), "a line that is longer than the screen is");
        assert_eq!(text(&all[3]).trim_end(), " wide, and goes on");
    }

    #[test]
    fn the_contents_are_those_of_the_main_screen() {
        let mut emulator_with_an_editor = emulator(20, 4);
        emulator_with_an_editor.advance(b"kept\r\n\x1b[?1049h\x1b[2J\x1b[Hthe editor");
        let contents = String::from_utf8(emulator_with_an_editor.contents()).expect("text");
        assert_eq!(contents, "kept\r\n");

        // A terminal nothing was written to holds nothing.
        assert_eq!(emulator(20, 4).contents(), Vec::new());
        // Blank rows between two lines are lines; those below the last one
        // are not.
        let mut spaced = emulator(20, 6);
        spaced.advance(b"one\r\n\r\ntwo\r\n\r\n\r\n");
        assert_eq!(
            String::from_utf8(spaced.contents()).expect("text"),
            "one\r\n\r\ntwo\r\n"
        );
    }
}
