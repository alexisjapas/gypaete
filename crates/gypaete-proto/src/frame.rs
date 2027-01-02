//! Terminal frames: a whole screen, or what changed on it (ADR 0015).
//!
//! A [`Frame`] is built where the emulator runs, by comparing the screen with
//! what a client was last sent, and applied by the client to its own copy of
//! the screen. Both ends use the [`Snapshot`] type of `gypaete-term`, so what
//! a client draws is the same data as if the emulator ran in its process.

use std::fmt;

use gypaete_term::{
    Cell, CellFlags, Cursor, CursorShape, GridSize, LineNumbers, Modes, Rgb, Snapshot,
};

use crate::{lines, wire};

/// Bytes one cell takes on the wire (see `Row.cells` in the schema).
const CELL_BYTES: usize = 12;

/// Largest screen accepted from another process, in cells: more than an 8K
/// display holds at a tiny font size. Without a limit, a corrupted size would
/// become an allocation of gigabytes.
const MAX_CELLS: usize = 1 << 20;

// Flags and modes travel as the very bits `gypaete-term` uses. The schema
// fixes their values; these checks fail the build if a bit is ever moved.
const _: () = {
    assert!(CellFlags::BOLD.bits() == 1);
    assert!(CellFlags::ITALIC.bits() == 2);
    assert!(CellFlags::UNDERLINE.bits() == 4);
    assert!(CellFlags::STRIKEOUT.bits() == 8);
    assert!(CellFlags::WIDE.bits() == 16);
    assert!(CellFlags::WIDE_SPACER.bits() == 32);
    assert!(CellFlags::WRAPPED.bits() == 64);

    assert!(Modes::APP_CURSOR.bits() == 1);
    assert!(Modes::BRACKETED_PASTE.bits() == 2);
    assert!(Modes::ALT_SCREEN.bits() == 4);
    assert!(Modes::ALTERNATE_SCROLL.bits() == 8);
    assert!(Modes::MOUSE_CLICK.bits() == 16);
    assert!(Modes::MOUSE_DRAG.bits() == 32);
    assert!(Modes::MOUSE_MOTION.bits() == 64);
    assert!(Modes::MOUSE_SGR.bits() == 128);
    assert!(Modes::MOUSE_UTF8.bits() == 256);
    assert!(Modes::FOCUS.bits() == 512);
};

/// Why a frame received from another process cannot be applied.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("a screen of {cols} by {rows} cells is not accepted")]
    Size { cols: u32, rows: u32 },
    #[error("an update for a screen of another size")]
    NotFull,
    #[error("row {index} is outside the screen")]
    RowOutOfRange { index: u32 },
    #[error("row {index} holds {bytes} bytes of cells, which is not between 1 and {cols} cells")]
    RowCells { index: u32, bytes: usize, cols: u16 },
    #[error("row {index} has a combining character at column {col}, outside the screen")]
    Combining { index: u32, col: u32 },
}

/// A terminal screen, or what changed on it since the previous frame.
#[derive(Clone, PartialEq)]
pub struct Frame(pub(crate) wire::Frame);

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("full", &self.0.full)
            .field("size", &self.0.size)
            .field("rows", &self.0.rows.len())
            .finish_non_exhaustive()
    }
}

impl Frame {
    /// Describes `current` for a client whose copy of the screen is
    /// `previous`, or `None` when the two are identical and there is nothing
    /// to send. Without a previous screen, or after a resize, the frame holds
    /// every row.
    pub fn diff(previous: Option<&Snapshot>, current: &Snapshot) -> Option<Frame> {
        let previous = previous.filter(|previous| previous.size == current.size);
        if previous.is_some_and(|previous| shows_the_same(previous, current)) {
            return None;
        }

        let cols = usize::from(current.size.cols);
        let mut rows = Vec::new();
        for row in 0..current.size.rows {
            let changed = previous.is_none_or(|previous| {
                previous.row(row) != current.row(row)
                    || combining_in(previous, row) != combining_in(current, row)
            });
            if changed {
                rows.push(encode_row(current, row, cols));
            }
        }

        Some(Frame(wire::Frame {
            full: previous.is_none(),
            size: Some(wire::GridSize {
                cols: u32::from(current.size.cols),
                rows: u32::from(current.size.rows),
            }),
            rows,
            cursor: current.cursor.map(|cursor| wire::Cursor {
                col: u32::from(cursor.col),
                row: u32::from(cursor.row),
                shape: match cursor.shape {
                    CursorShape::Block => wire::CursorShape::Block,
                    CursorShape::HollowBlock => wire::CursorShape::HollowBlock,
                    CursorShape::Beam => wire::CursorShape::Beam,
                    CursorShape::Underline => wire::CursorShape::Underline,
                } as i32,
                color: rgb_to_wire(cursor.color),
            }),
            display_offset: u32::try_from(current.display_offset).unwrap_or(u32::MAX),
            foreground: rgb_to_wire(current.foreground),
            background: rgb_to_wire(current.background),
            modes: u32::from(current.modes.bits()),
            lines: current.lines.map(lines::numbers_to_wire),
        }))
    }

    /// Brings `snapshot` up to date. On an error the snapshot is left as it
    /// was: a frame is applied entirely or not at all.
    pub fn apply(&self, snapshot: &mut Snapshot) -> Result<(), FrameError> {
        let frame = &self.0;
        let size = size_from_wire(frame.size)?;
        // A screen that was never sent has a size too, and no cells.
        let has_screen = size == snapshot.size && snapshot.cells.len() == size.cell_count();
        if !frame.full && !has_screen {
            return Err(FrameError::NotFull);
        }
        let cols = usize::from(size.cols);
        for row in &frame.rows {
            check_row(row, size)?;
        }

        let foreground = rgb_from_wire(frame.foreground);
        let background = rgb_from_wire(frame.background);
        if frame.full {
            let blank = Cell {
                ch: ' ',
                fg: foreground,
                bg: background,
                flags: CellFlags::empty(),
            };
            snapshot.size = size;
            snapshot.cells.clear();
            snapshot.cells.resize(size.cell_count(), blank);
            snapshot.combining.clear();
        }

        for row in &frame.rows {
            let start = row.index as usize * cols;
            decode_cells(&row.cells, &mut snapshot.cells[start..start + cols]);
        }
        apply_combining(&frame.rows, cols, &mut snapshot.combining);

        snapshot.cursor = frame
            .cursor
            .and_then(|cursor| cursor_from_wire(cursor, size));
        snapshot.display_offset = frame.display_offset as usize;
        snapshot.lines = frame.lines.and_then(lines::numbers_from_wire);
        snapshot.foreground = foreground;
        snapshot.background = background;
        // Bits this version does not know are dropped.
        snapshot.modes = Modes::from_bits_truncate(frame.modes as u16);
        Ok(())
    }

    /// Whether the frame holds every row, rather than the changed ones.
    pub fn is_full(&self) -> bool {
        self.0.full
    }

    /// Number of rows the frame carries.
    pub fn row_count(&self) -> usize {
        self.0.rows.len()
    }
}

/// Whether a client that has one screen needs no frame for the other. Which
/// lines the rows are is not a reason for one: a program that prints the
/// same line over and over changes nothing on the screen.
fn shows_the_same(one: &Snapshot, other: &Snapshot) -> bool {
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
    } = one;
    let numbering = |lines: &Option<LineNumbers>| lines.map(|lines| lines.numbering);
    *size == other.size
        && *cursor == other.cursor
        && *display_offset == other.display_offset
        && numbering(lines) == numbering(&other.lines)
        && *foreground == other.foreground
        && *background == other.background
        && *modes == other.modes
        && *combining == other.combining
        && *cells == other.cells
}

/// The combining characters of one row of a snapshot.
fn combining_in(snapshot: &Snapshot, row: u16) -> &[(u32, char)] {
    let cols = u32::from(snapshot.size.cols);
    let start = u32::from(row) * cols;
    let first = snapshot.combining.partition_point(|(at, _)| *at < start);
    let end = snapshot
        .combining
        .partition_point(|(at, _)| *at < start + cols);
    &snapshot.combining[first..end]
}

fn encode_row(snapshot: &Snapshot, row: u16, cols: usize) -> wire::Row {
    let cells = snapshot.row(row);
    // A row usually ends with a run of identical cells, blank most of the
    // time: only the first cell of that run is sent.
    let sent = match cells.last() {
        Some(last) => cells
            .iter()
            .rposition(|cell| cell != last)
            .map_or(1, |index| index + 2),
        None => 0,
    };
    let mut bytes = Vec::with_capacity(sent * CELL_BYTES);
    for cell in &cells[..sent] {
        bytes.extend_from_slice(&u32::from(cell.ch).to_le_bytes());
        bytes.extend_from_slice(&[
            cell.fg.r, cell.fg.g, cell.fg.b, cell.bg.r, cell.bg.g, cell.bg.b,
        ]);
        bytes.extend_from_slice(&u16::from(cell.flags.bits()).to_le_bytes());
    }

    let start = u32::from(row) * cols as u32;
    wire::Row {
        index: u32::from(row),
        cells: bytes,
        combining: combining_in(snapshot, row)
            .iter()
            .map(|(at, character)| wire::Combining {
                col: at - start,
                character: u32::from(*character),
            })
            .collect(),
    }
}

fn check_row(row: &wire::Row, size: GridSize) -> Result<(), FrameError> {
    if row.index >= u32::from(size.rows) {
        return Err(FrameError::RowOutOfRange { index: row.index });
    }
    let bytes = row.cells.len();
    let cells = bytes / CELL_BYTES;
    if !bytes.is_multiple_of(CELL_BYTES) || cells == 0 || cells > usize::from(size.cols) {
        return Err(FrameError::RowCells {
            index: row.index,
            bytes,
            cols: size.cols,
        });
    }
    match row
        .combining
        .iter()
        .find(|combining| combining.col >= u32::from(size.cols))
    {
        Some(combining) => Err(FrameError::Combining {
            index: row.index,
            col: combining.col,
        }),
        None => Ok(()),
    }
}

/// Fills a row from its cells on the wire, already checked by [`check_row`].
fn decode_cells(bytes: &[u8], row: &mut [Cell]) {
    let (encoded, _) = bytes.as_chunks::<CELL_BYTES>();
    let mut last = None;
    for (cell, bytes) in row.iter_mut().zip(encoded) {
        *cell = Cell {
            // Anything that is not a character is shown as the replacement
            // character rather than refused.
            ch: char::from_u32(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                .unwrap_or(char::REPLACEMENT_CHARACTER),
            fg: Rgb::new(bytes[4], bytes[5], bytes[6]),
            bg: Rgb::new(bytes[7], bytes[8], bytes[9]),
            // Flags this version does not know are dropped.
            flags: CellFlags::from_bits_truncate(u16::from_le_bytes([bytes[10], bytes[11]]) as u8),
        };
        last = Some(*cell);
    }
    if let Some(last) = last {
        let sent = encoded.len().min(row.len());
        row[sent..].fill(last);
    }
}

/// Replaces the combining characters of the rows a frame carries.
fn apply_combining(rows: &[wire::Row], cols: usize, combining: &mut Vec<(u32, char)>) {
    if combining.is_empty() && rows.iter().all(|row| row.combining.is_empty()) {
        return;
    }
    let cols = cols as u32;
    combining.retain(|(at, _)| !rows.iter().any(|row| row.index == at / cols));
    for row in rows {
        combining.extend(row.combining.iter().map(|combining| {
            (
                row.index * cols + combining.col,
                char::from_u32(combining.character).unwrap_or(char::REPLACEMENT_CHARACTER),
            )
        }));
    }
    // Stable: the characters of one cell keep the order they apply in.
    combining.sort_by_key(|(at, _)| *at);
}

fn size_from_wire(size: Option<wire::GridSize>) -> Result<GridSize, FrameError> {
    let size = size.unwrap_or_default();
    let refused = FrameError::Size {
        cols: size.cols,
        rows: size.rows,
    };
    let (Ok(cols), Ok(rows)) = (u16::try_from(size.cols), u16::try_from(size.rows)) else {
        return Err(refused);
    };
    let size = GridSize::new(cols, rows);
    if cols == 0 || rows == 0 || size.cell_count() > MAX_CELLS {
        return Err(refused);
    }
    Ok(size)
}

/// A cursor outside the screen is treated as hidden.
fn cursor_from_wire(cursor: wire::Cursor, size: GridSize) -> Option<Cursor> {
    let col = u16::try_from(cursor.col)
        .ok()
        .filter(|col| *col < size.cols)?;
    let row = u16::try_from(cursor.row)
        .ok()
        .filter(|row| *row < size.rows)?;
    Some(Cursor {
        col,
        row,
        shape: match wire::CursorShape::try_from(cursor.shape) {
            Ok(wire::CursorShape::HollowBlock) => CursorShape::HollowBlock,
            Ok(wire::CursorShape::Beam) => CursorShape::Beam,
            Ok(wire::CursorShape::Underline) => CursorShape::Underline,
            // A shape this version does not know is drawn as a block.
            Ok(wire::CursorShape::Block | wire::CursorShape::Unspecified) | Err(_) => {
                CursorShape::Block
            }
        },
        color: rgb_from_wire(cursor.color),
    })
}

fn rgb_to_wire(color: Rgb) -> u32 {
    u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)
}

fn rgb_from_wire(color: u32) -> Rgb {
    Rgb::new((color >> 16) as u8, (color >> 8) as u8, color as u8)
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig};

    use super::*;

    fn emulator(cols: u16, rows: u16) -> Emulator {
        Emulator::new(GridSize::new(cols, rows), EmulatorConfig::default())
    }

    fn snapshot_of(emulator: &Emulator) -> Snapshot {
        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        snapshot
    }

    /// Sends `current` to a client holding `client`, as the two processes
    /// would, and returns the frame that travelled.
    fn sync(client: &mut Snapshot, known: Option<&Snapshot>, current: &Snapshot) -> Frame {
        let frame = Frame::diff(known, current).expect("the screens differ");
        frame.apply(client).expect("a frame we built applies");
        frame
    }

    #[test]
    fn a_first_frame_carries_the_whole_screen() {
        let mut emulator = emulator(20, 4);
        emulator.advance("plain \x1b[1;31mbold red\x1b[0m\r\nwide 日本 e\u{301}\u{302}".as_bytes());
        let screen = snapshot_of(&emulator);

        let mut client = Snapshot::default();
        let frame = sync(&mut client, None, &screen);

        assert!(frame.is_full());
        assert_eq!(frame.row_count(), 4);
        assert_eq!(client, screen);
        assert_eq!(client.row_text(1), "wide 日本 e\u{301}\u{302}");
    }

    #[test]
    fn where_a_line_is_cut_travels_with_its_row() {
        let mut emulator = emulator(4, 3);
        emulator.advance(b"abcdefg");
        let screen = snapshot_of(&emulator);

        let mut client = Snapshot::default();
        sync(&mut client, None, &screen);

        assert!(client.row(0)[3].flags.contains(CellFlags::WRAPPED));
        assert!(!client.row(1)[3].flags.contains(CellFlags::WRAPPED));
        assert_eq!(client, screen);
    }

    #[test]
    fn later_frames_carry_the_rows_that_changed() {
        let mut emulator = emulator(20, 4);
        emulator.advance(b"one\r\ntwo\r\nthree");
        let before = snapshot_of(&emulator);
        let mut client = Snapshot::default();
        sync(&mut client, None, &before);

        // Rewrite the middle row only.
        emulator.advance(b"\x1b[2;1HTWO");
        let after = snapshot_of(&emulator);
        let frame = sync(&mut client, Some(&before), &after);

        assert!(!frame.is_full());
        assert_eq!(frame.row_count(), 1);
        assert_eq!(client, after);
    }

    #[test]
    fn the_numbers_of_the_lines_travel_with_the_screen_they_are_of() {
        let mut emulator = emulator(20, 3);
        emulator.advance(b"same\r\nsame\r\nsame\r\nsame");
        let before = snapshot_of(&emulator);
        let mut client = Snapshot::default();
        sync(&mut client, None, &before);
        assert_eq!(client.lines, before.lines);
        assert_eq!(client.lines.map(|lines| lines.first), Some(1));

        // What shows did not change: there is nothing to send.
        emulator.advance(b"\r\nsame");
        let after = snapshot_of(&emulator);
        assert_ne!(after.lines, before.lines);
        assert_eq!(Frame::diff(Some(&before), &after), None);
        // Something did: the numbers go with it.
        emulator.advance(b"\r\nother");
        let after = snapshot_of(&emulator);
        sync(&mut client, Some(&before), &after);
        assert_eq!(client.lines.map(|lines| lines.first), Some(3));

        // Those the client has mean nothing any more: it is told.
        emulator.advance(b"\x1b[3J");
        let cleared = snapshot_of(&emulator);
        let frame = sync(&mut client, Some(&after), &cleared);
        assert_eq!(frame.row_count(), 0);
        assert_eq!(client, cleared);

        // A sender that knows no numbers.
        let mut old = frame;
        old.0.lines = None;
        old.apply(&mut client).expect("it applies");
        assert_eq!(client.lines, None);
    }

    #[test]
    fn a_cursor_that_moves_is_a_frame_without_rows() {
        let mut emulator = emulator(20, 4);
        emulator.advance(b"abc");
        let before = snapshot_of(&emulator);
        emulator.advance(b"\x1b[D");
        let after = snapshot_of(&emulator);

        let mut client = before.clone();
        let frame = sync(&mut client, Some(&before), &after);
        assert_eq!(frame.row_count(), 0);
        assert_eq!(client.cursor, after.cursor);
        assert_eq!(client, after);
    }

    #[test]
    fn identical_screens_need_no_frame() {
        let mut emulator = emulator(20, 4);
        emulator.advance(b"same");
        let screen = snapshot_of(&emulator);
        assert_eq!(Frame::diff(Some(&screen), &screen), None);
    }

    #[test]
    fn a_resize_sends_the_whole_screen_again() {
        let mut emulator = emulator(20, 4);
        emulator.advance(b"before");
        let before = snapshot_of(&emulator);
        let mut client = Snapshot::default();
        sync(&mut client, None, &before);

        emulator.resize(GridSize::new(30, 6), (0, 0));
        let after = snapshot_of(&emulator);
        let frame = sync(&mut client, Some(&before), &after);

        assert!(frame.is_full());
        assert_eq!(client, after);
    }

    #[test]
    fn modes_hidden_cursor_and_scroll_position_travel() {
        let mut emulator = emulator(20, 3);
        emulator
            .advance(b"1\r\n2\r\n3\r\n4\r\n5\x1b[?1h\x1b[?2004h\x1b[?1000h\x1b[?1006h\x1b[?1004h");
        emulator.scroll(2);
        let screen = snapshot_of(&emulator);
        assert_eq!(screen.display_offset, 2);
        assert_eq!(screen.cursor, None);

        let mut client = Snapshot::default();
        sync(&mut client, None, &screen);
        assert_eq!(client, screen);
        assert!(client.modes.contains(
            Modes::APP_CURSOR
                | Modes::BRACKETED_PASTE
                | Modes::MOUSE_CLICK
                | Modes::MOUSE_SGR
                | Modes::FOCUS
        ));
    }

    #[test]
    fn combining_characters_follow_their_row() {
        let mut emulator = emulator(10, 3);
        emulator.advance("a\u{301}\r\nb\u{302}\r\nc".as_bytes());
        let before = snapshot_of(&emulator);
        let mut client = Snapshot::default();
        sync(&mut client, None, &before);

        // The first row loses its accent, the second keeps its own.
        emulator.advance(b"\x1b[1;1Hx");
        let after = snapshot_of(&emulator);
        sync(&mut client, Some(&before), &after);
        assert_eq!(client, after);
        assert_eq!(client.row_text(0), "x");
        assert_eq!(client.row_text(1), "b\u{302}");
    }

    #[test]
    fn the_end_of_a_row_is_sent_once() {
        let mut emulator = emulator(80, 2);
        emulator.advance(b"hi");
        let screen = snapshot_of(&emulator);
        let frame = Frame::diff(None, &screen).expect("frame");
        // "hi" and the first blank; an empty row is one blank.
        assert_eq!(frame.0.rows[0].cells.len(), 3 * CELL_BYTES);
        assert_eq!(frame.0.rows[1].cells.len(), CELL_BYTES);

        // A row without any repetition at its end is sent whole.
        let mut emulator = super::tests::emulator(4, 1);
        emulator.advance(b"abcd");
        let frame = Frame::diff(None, &snapshot_of(&emulator)).expect("frame");
        assert_eq!(frame.0.rows[0].cells.len(), 4 * CELL_BYTES);
    }

    fn valid_frame() -> wire::Frame {
        let mut emulator = emulator(4, 2);
        emulator.advance(b"ab");
        Frame::diff(None, &snapshot_of(&emulator)).expect("frame").0
    }

    fn apply_to_blank(frame: wire::Frame) -> Result<Snapshot, FrameError> {
        let mut client = Snapshot::default();
        Frame(frame).apply(&mut client).map(|()| client)
    }

    #[test]
    fn frames_that_make_no_sense_are_refused() {
        assert!(apply_to_blank(valid_frame()).is_ok());

        let mut frame = valid_frame();
        frame.size = Some(wire::GridSize {
            cols: 60_000,
            rows: 60_000,
        });
        assert_eq!(
            apply_to_blank(frame),
            Err(FrameError::Size {
                cols: 60_000,
                rows: 60_000
            })
        );

        let mut frame = valid_frame();
        frame.size = None;
        assert!(matches!(
            apply_to_blank(frame),
            Err(FrameError::Size { .. })
        ));

        let mut frame = valid_frame();
        frame.rows[1].index = 2;
        assert_eq!(
            apply_to_blank(frame),
            Err(FrameError::RowOutOfRange { index: 2 })
        );

        for cells in [vec![], vec![0; 5], vec![0; 5 * CELL_BYTES]] {
            let mut frame = valid_frame();
            frame.rows[0].cells = cells;
            assert!(matches!(
                apply_to_blank(frame),
                Err(FrameError::RowCells { index: 0, .. })
            ));
        }

        let mut frame = valid_frame();
        frame.rows[0].combining.push(wire::Combining {
            col: 4,
            character: 0x301,
        });
        assert_eq!(
            apply_to_blank(frame),
            Err(FrameError::Combining { index: 0, col: 4 })
        );

        // An update, as opposed to a whole screen, for a client that has
        // another size.
        let mut frame = valid_frame();
        frame.full = false;
        assert_eq!(apply_to_blank(frame), Err(FrameError::NotFull));
        // Nor to one that was never sent, which has a size all the same.
        let mut never_sent = Snapshot::default();
        let mut frame = valid_frame();
        frame.full = false;
        frame.size = Some(wire::GridSize {
            cols: u32::from(never_sent.size.cols),
            rows: u32::from(never_sent.size.rows),
        });
        frame.rows.clear();
        assert_eq!(
            Frame(frame).apply(&mut never_sent),
            Err(FrameError::NotFull)
        );
    }

    #[test]
    fn a_refused_frame_leaves_the_screen_untouched() {
        let mut client = apply_to_blank(valid_frame()).expect("valid");
        let before = client.clone();

        let mut frame = valid_frame();
        frame.rows[0].cells[0] = b'X';
        frame.rows[1].index = 9;
        assert!(Frame(frame).apply(&mut client).is_err());
        assert_eq!(client, before);
    }

    #[test]
    fn what_this_version_does_not_know_is_tolerated() {
        let mut frame = valid_frame();
        // Not a character, unknown flags, unknown modes, an unknown cursor
        // shape, and a cursor outside the screen.
        frame.rows[0].cells[0..4].copy_from_slice(&0xD800u32.to_le_bytes());
        frame.rows[0].cells[10..12].copy_from_slice(&0xFF01u16.to_le_bytes());
        frame.modes = 0xFFFF_0001;
        frame.cursor = Some(wire::Cursor {
            col: 1,
            row: 1,
            shape: 99,
            color: 0x0010_2030,
        });
        let client = apply_to_blank(frame.clone()).expect("tolerated");
        assert_eq!(client.cells[0].ch, char::REPLACEMENT_CHARACTER);
        assert_eq!(client.cells[0].flags, CellFlags::BOLD);
        assert_eq!(client.modes, Modes::APP_CURSOR);
        assert_eq!(
            client.cursor,
            Some(Cursor {
                col: 1,
                row: 1,
                shape: CursorShape::Block,
                color: Rgb::new(0x10, 0x20, 0x30),
            })
        );

        frame.cursor = Some(wire::Cursor {
            col: 4,
            row: 0,
            shape: 1,
            color: 0,
        });
        assert_eq!(apply_to_blank(frame).expect("tolerated").cursor, None);
    }
}
