//! Draws the screen of a session on the terminal `gypaete attach` runs in,
//! which this module calls the outer terminal.
//!
//! The session's screen arrives as a grid of cells. It is turned back into
//! escape sequences: the rows that changed are redrawn, and the modes that
//! decide how keys and the mouse are encoded are set on the outer terminal
//! as well, so that what the user types can be passed on as it comes.

use std::io::Write as _;

use gypaete_term::{Cell, CellFlags, CursorShape, GridSize, Modes, Rgb, Snapshot};

/// The modes of a session that are set on the outer terminal too, with the
/// number of the private mode that sets each.
const MIRRORED: [(Modes, u16); 7] = [
    (Modes::APP_CURSOR, 1),
    (Modes::BRACKETED_PASTE, 2004),
    (Modes::MOUSE_CLICK, 1000),
    (Modes::MOUSE_DRAG, 1002),
    (Modes::MOUSE_MOTION, 1003),
    (Modes::MOUSE_SGR, 1006),
    (Modes::MOUSE_UTF8, 1005),
];

/// The attributes that differ from one cell to the next.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Pen {
    fg: Rgb,
    bg: Rgb,
    style: CellFlags,
}

impl Pen {
    const STYLE: CellFlags = CellFlags::BOLD
        .union(CellFlags::ITALIC)
        .union(CellFlags::UNDERLINE)
        .union(CellFlags::STRIKEOUT);

    fn of(cell: &Cell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            style: cell.flags & Self::STYLE,
        }
    }

    /// Colors are always given in full: the session has its own palette,
    /// which is not the one of the outer terminal.
    fn select(self, out: &mut Vec<u8>) {
        out.extend_from_slice(b"\x1b[0");
        for (style, code) in [
            (CellFlags::BOLD, ";1"),
            (CellFlags::ITALIC, ";3"),
            (CellFlags::UNDERLINE, ";4"),
            (CellFlags::STRIKEOUT, ";9"),
        ] {
            if self.style.contains(style) {
                out.extend_from_slice(code.as_bytes());
            }
        }
        let (fg, bg) = (self.fg, self.bg);
        put(
            out,
            format_args!(
                ";38;2;{};{};{};48;2;{};{};{}m",
                fg.r, fg.g, fg.b, bg.r, bg.g, bg.b
            ),
        );
    }
}

/// Appends formatted text. Writing to a vector cannot fail.
fn put(out: &mut Vec<u8>, text: std::fmt::Arguments<'_>) {
    let _ = out.write_fmt(text);
}

#[derive(Debug)]
pub(crate) struct Renderer {
    /// The size of the outer terminal. A session that is larger is cut off;
    /// around one that is smaller the outer terminal stays empty.
    outer: GridSize,
    /// What the outer terminal shows, unless `stale`.
    shown: Snapshot,
    /// Nothing is known of what the outer terminal shows: draw everything.
    stale: bool,
    /// The mirrored modes that are set on the outer terminal.
    modes: Modes,
    cursor_shape: Option<CursorShape>,
    /// A line for the user, drawn over the last row.
    notice: Option<String>,
}

impl Renderer {
    pub(crate) fn new(outer: GridSize) -> Self {
        Self {
            outer,
            shown: Snapshot::default(),
            stale: true,
            modes: Modes::empty(),
            cursor_shape: None,
            notice: None,
        }
    }

    /// Takes over the outer terminal: its title is saved, and the session is
    /// drawn on the alternate screen, so that what was there comes back.
    pub(crate) fn enter(out: &mut Vec<u8>) {
        out.extend_from_slice(b"\x1b[22;2t\x1b[?1049h\x1b[0m\x1b[2J\x1b[H");
    }

    /// Gives the outer terminal back as it was found.
    pub(crate) fn leave(&mut self, out: &mut Vec<u8>) {
        self.mirror(Modes::empty(), out);
        out.extend_from_slice(b"\x1b[0m\x1b[0 q\x1b[?25h\x1b[?1049l\x1b[23;2t");
        self.stale = true;
    }

    pub(crate) fn set_outer(&mut self, outer: GridSize) {
        self.outer = outer;
        self.stale = true;
    }

    pub(crate) fn set_notice(&mut self, notice: String) {
        self.notice = Some(notice);
        self.stale = true;
    }

    /// Appends to `out` what makes the outer terminal show `screen`.
    pub(crate) fn draw(&mut self, screen: &Snapshot, out: &mut Vec<u8>) {
        let cols = screen.size.cols.min(self.outer.cols);
        let rows = screen.size.rows.min(self.outer.rows);
        let everything = self.stale || self.shown.size != screen.size;

        // Shown at once by the terminals that know how to, instead of row
        // after row.
        out.extend_from_slice(b"\x1b[?2026h");
        if everything {
            out.extend_from_slice(b"\x1b[?25l\x1b[0m\x1b[2J");
        }
        let mut pen = None;
        let mut drawn = everything;
        for row in 0..rows {
            if !everything && same_row(&self.shown, screen, row) {
                continue;
            }
            if !drawn {
                // The cursor would be seen jumping from row to row.
                out.extend_from_slice(b"\x1b[?25l");
                drawn = true;
            }
            put(out, format_args!("\x1b[{};1H", row + 1));
            draw_row(screen, row, cols, &mut pen, out);
        }
        if pen.is_some() {
            out.extend_from_slice(b"\x1b[0m");
        }

        if let Some(notice) = &self.notice {
            let width = usize::from(self.outer.cols);
            put(
                out,
                format_args!(
                    "\x1b[{};1H\x1b[0;7m{:width$.width$}\x1b[0m",
                    self.outer.rows, notice
                ),
            );
        }

        // Under a notice no program listens any more: the keys and the mouse
        // of the outer terminal go back to their plain encoding.
        let modes = if self.notice.is_some() {
            Modes::empty()
        } else {
            screen.modes
        };
        self.mirror(modes, out);

        let cursor = screen
            .cursor
            .filter(|cursor| cursor.col < cols && cursor.row < rows && self.notice.is_none());
        match cursor {
            Some(cursor) => {
                if self.cursor_shape != Some(cursor.shape) {
                    let shape = match cursor.shape {
                        CursorShape::Block | CursorShape::HollowBlock => 2,
                        CursorShape::Underline => 4,
                        CursorShape::Beam => 6,
                    };
                    put(out, format_args!("\x1b[{shape} q"));
                    self.cursor_shape = Some(cursor.shape);
                }
                put(
                    out,
                    format_args!("\x1b[{};{}H\x1b[?25h", cursor.row + 1, cursor.col + 1),
                );
            }
            None => out.extend_from_slice(b"\x1b[?25l"),
        }
        out.extend_from_slice(b"\x1b[?2026l");

        self.shown.clone_from(screen);
        self.stale = false;
    }

    /// Sets on the outer terminal the modes the program of the session set,
    /// and resets those it reset.
    fn mirror(&mut self, wanted: Modes, out: &mut Vec<u8>) {
        // Resets first: on some terminals, resetting one way of reporting the
        // mouse stops the reports, whichever way was last asked for.
        for (mode, number) in MIRRORED {
            if self.modes.contains(mode) && !wanted.contains(mode) {
                put(out, format_args!("\x1b[?{number}l"));
            }
        }
        for (mode, number) in MIRRORED {
            if wanted.contains(mode) && !self.modes.contains(mode) {
                put(out, format_args!("\x1b[?{number}h"));
            }
        }
        self.modes = MIRRORED
            .iter()
            .filter(|(mode, _)| wanted.contains(*mode))
            .fold(Modes::empty(), |modes, (mode, _)| modes | *mode);
    }
}

/// The combining characters of one row.
fn combining_of(screen: &Snapshot, row: u16) -> &[(u32, char)] {
    let cols = u32::from(screen.size.cols);
    let first = u32::from(row) * cols;
    let start = screen
        .combining
        .partition_point(|(index, _)| *index < first);
    let end = screen
        .combining
        .partition_point(|(index, _)| *index < first + cols);
    &screen.combining[start..end]
}

/// Whether two screens of the same size show the same thing on a row.
fn same_row(shown: &Snapshot, screen: &Snapshot, row: u16) -> bool {
    shown.row(row) == screen.row(row) && combining_of(shown, row) == combining_of(screen, row)
}

fn draw_row(screen: &Snapshot, row: u16, cols: u16, pen: &mut Option<Pen>, out: &mut Vec<u8>) {
    let first = u32::from(row) * u32::from(screen.size.cols);
    let mut combining = combining_of(screen, row).iter().peekable();
    let mut utf8 = [0; 4];

    for (col, cell) in (0..cols).zip(screen.row(row)) {
        if cell.flags.contains(CellFlags::WIDE_SPACER) {
            continue;
        }
        let wanted = Pen::of(cell);
        if *pen != Some(wanted) {
            wanted.select(out);
            *pen = Some(wanted);
        }

        let index = first + u32::from(col);
        while combining.next_if(|(at, _)| *at < index).is_some() {}
        let wide = cell.flags.contains(CellFlags::WIDE);
        // A blank stands for what cannot be shown: a control character, or a
        // wide character whose second half is cut off.
        if cell.ch.is_control() || (wide && col + 1 >= cols) {
            out.push(b' ');
            continue;
        }
        out.extend_from_slice(cell.ch.encode_utf8(&mut utf8).as_bytes());
        let mut composed = false;
        while let Some((_, mark)) = combining.next_if(|(at, _)| *at == index) {
            out.extend_from_slice(mark.encode_utf8(&mut utf8).as_bytes());
            composed = true;
        }
        // Terminals do not all agree on the width of such characters: say
        // where the next one goes rather than trust the outer terminal.
        let next = col + if wide { 2 } else { 1 };
        if (wide || composed) && next < cols {
            put(out, format_args!("\x1b[{}G", next + 1));
        }
    }
}

/// The sequence that sets the title of the outer terminal's window.
pub(crate) fn title(title: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b]2;");
    let mut utf8 = [0; 4];
    for ch in title.chars().filter(|ch| !ch.is_control()) {
        out.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
    }
    out.extend_from_slice(b"\x1b\\");
}

/// The sequence that asks the outer terminal to copy `text` to the
/// clipboard, as the program of the session asked.
pub(crate) fn clipboard(text: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b]52;c;");
    base64(text.as_bytes(), out);
    out.extend_from_slice(b"\x1b\\");
}

fn base64(bytes: &[u8], out: &mut Vec<u8>) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .chain(&[0, 0])
            .take(3)
            .fold(0_usize, |group, byte| group << 8 | usize::from(*byte));
        for position in 0..4 {
            if position <= chunk.len() {
                out.push(ALPHABET[group >> (18 - 6 * position) & 0x3f]);
            } else {
                out.push(b'=');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig};

    use super::*;

    const SIZE: GridSize = GridSize::new(20, 5);

    /// A screen as a program draws it.
    fn screen_of(size: GridSize, bytes: &[u8]) -> Snapshot {
        let mut emulator = Emulator::new(size, EmulatorConfig::default());
        emulator.advance(bytes);
        let mut screen = Snapshot::default();
        emulator.snapshot(&mut screen);
        screen
    }

    /// An outer terminal that the renderer draws on.
    struct Outer {
        emulator: Emulator,
        renderer: Renderer,
    }

    impl Outer {
        fn new(size: GridSize) -> Self {
            let mut emulator = Emulator::new(size, EmulatorConfig::default());
            let mut out = Vec::new();
            Renderer::enter(&mut out);
            emulator.advance(&out);
            Self {
                emulator,
                renderer: Renderer::new(size),
            }
        }

        /// Draws `screen` and returns what was sent and what is shown.
        fn draw(&mut self, screen: &Snapshot) -> (String, Snapshot) {
            let mut out = Vec::new();
            self.renderer.draw(screen, &mut out);
            self.emulator.advance(&out);
            let mut shown = Snapshot::default();
            self.emulator.snapshot(&mut shown);
            (String::from_utf8(out).expect("valid UTF-8"), shown)
        }
    }

    #[test]
    fn the_outer_terminal_shows_what_the_session_shows() {
        let screen = screen_of(
            SIZE,
            concat!(
                "plain \x1b[1;31mbold red\x1b[0m\r\n",
                "\x1b[3;4;9;38;2;1;2;3;48;2;4;5;6mstyled\x1b[0m\r\n",
                "\x1b[7minverse\x1b[0m \x1b[2mdim\x1b[0m\r\n",
                "wide 日本 e\u{301} end\r\n",
                "\x1b[5 qlast",
            )
            .as_bytes(),
        );
        let mut outer = Outer::new(SIZE);
        let (_, shown) = outer.draw(&screen);

        assert_eq!(shown.text(), screen.text());
        assert_eq!(shown.cells, screen.cells);
        assert_eq!(shown.combining, screen.combining);
        assert_eq!(shown.cursor, screen.cursor);
    }

    #[test]
    fn only_the_rows_that_changed_are_drawn_again() {
        let mut outer = Outer::new(SIZE);
        let first = screen_of(SIZE, b"one\r\ntwo\r\nthree");
        outer.draw(&first);

        let second = screen_of(SIZE, b"one\r\nTWO\r\nthree");
        let (sent, shown) = outer.draw(&second);
        assert_eq!(shown.cells, second.cells);
        assert!(sent.contains("\x1b[2;1H"), "row 2 is drawn: {sent:?}");
        assert!(!sent.contains("\x1b[1;1H"), "row 1 is not: {sent:?}");
        assert!(!sent.contains("\x1b[2J"), "nothing is erased: {sent:?}");

        // Nothing changed: only the cursor is put back in its place.
        let (sent, _) = outer.draw(&second);
        assert_eq!(sent, "\x1b[?2026h\x1b[3;6H\x1b[?25h\x1b[?2026l");
    }

    #[test]
    fn a_session_larger_than_the_outer_terminal_is_cut_off() {
        let screen = screen_of(
            GridSize::new(30, 8),
            "0123456789abcdefghijKLMNO\r\nsecond 日".as_bytes(),
        );
        let mut outer = Outer::new(SIZE);
        let (_, shown) = outer.draw(&screen);
        assert_eq!(shown.row_text(0), "0123456789abcdefghij");
        assert_eq!(shown.row_text(1), "second 日");

        // A wide character cut in two is left out.
        let screen = screen_of(GridSize::new(30, 8), b"0123456789abcdefghi\xe6\x97\xa5");
        let (_, shown) = outer.draw(&screen);
        assert_eq!(shown.row_text(0), "0123456789abcdefghi");
    }

    #[test]
    fn a_session_smaller_than_the_outer_terminal_leaves_the_rest_empty() {
        let mut outer = Outer::new(SIZE);
        outer.draw(&screen_of(
            SIZE,
            b"aaaaaaaaaaaaaaaaaaaa\r\nbbbb\r\ncccc\r\ndddd",
        ));
        // The session shrinks: what was drawn beyond it must go.
        let (_, shown) = outer.draw(&screen_of(GridSize::new(10, 2), b"small"));
        assert_eq!(shown.text().trim_end(), "small");
    }

    #[test]
    fn the_modes_of_the_program_are_set_on_the_outer_terminal() {
        let mut outer = Outer::new(SIZE);
        let screen = screen_of(SIZE, b"\x1b[?1h\x1b[?2004h\x1b[?1000h\x1b[?1006h");
        let (sent, shown) = outer.draw(&screen);
        let mirrored =
            Modes::APP_CURSOR | Modes::BRACKETED_PASTE | Modes::MOUSE_CLICK | Modes::MOUSE_SGR;
        assert!(shown.modes.contains(mirrored), "{sent:?}");

        // From clicks to every movement: one is reset before the other is set.
        let screen = screen_of(SIZE, b"\x1b[?1003h\x1b[?1006h");
        let (sent, shown) = outer.draw(&screen);
        let reset = sent.find("\x1b[?1000l").expect("clicks are reset");
        let set = sent.find("\x1b[?1003h").expect("movement is set");
        assert!(reset < set);
        assert!(shown.modes.contains(Modes::MOUSE_MOTION | Modes::MOUSE_SGR));
        assert!(
            !shown
                .modes
                .intersects(Modes::MOUSE_CLICK | Modes::APP_CURSOR)
        );

        // The alternate screen of the program is not the outer one's affair.
        assert!(!sent.contains("1049"));
    }

    #[test]
    fn leaving_gives_the_outer_terminal_back() {
        let mut outer = Outer::new(SIZE);
        outer.emulator.advance(b"");
        let before = {
            // What the user had on screen before attaching.
            let mut emulator = Emulator::new(SIZE, EmulatorConfig::default());
            emulator.advance(b"$ gypaete attach 1\r\n");
            let mut out = Vec::new();
            Renderer::enter(&mut out);
            emulator.advance(&out);
            outer.emulator = emulator;
            screen_of(SIZE, b"$ gypaete attach 1\r\n")
        };
        outer.draw(&screen_of(SIZE, b"\x1b[?1h\x1b[?1002h\x1b[?25lsession"));

        let mut out = Vec::new();
        outer.renderer.leave(&mut out);
        outer.emulator.advance(&out);
        let mut shown = Snapshot::default();
        outer.emulator.snapshot(&mut shown);
        assert_eq!(shown.text(), before.text());
        assert_eq!(shown.modes, before.modes);
        assert_eq!(shown.cursor, before.cursor);
    }

    #[test]
    fn a_notice_covers_the_last_row_and_hides_the_cursor() {
        let mut outer = Outer::new(SIZE);
        let screen = screen_of(SIZE, b"1\r\n2\r\n3\r\n4\r\n5");
        outer.renderer.set_notice("the program exited".to_owned());
        let (_, shown) = outer.draw(&screen);
        assert_eq!(shown.row_text(3), "4");
        assert_eq!(shown.row_text(4), "the program exited");
        assert_eq!(shown.cursor, None);

        // Longer than the terminal is wide: cut, not wrapped.
        outer
            .renderer
            .set_notice("a notice that is much longer than twenty cells".to_owned());
        let (_, shown) = outer.draw(&screen);
        assert_eq!(shown.row_text(3), "4");
        assert_eq!(shown.row_text(4), "a notice that is muc");
    }

    #[test]
    fn titles_and_clipboard_requests_are_passed_on_safely() {
        let mut out = Vec::new();
        title("agent \x1b]52;c;AAAA\x07 one", &mut out);
        assert_eq!(out, b"\x1b]2;agent ]52;c;AAAA one\x1b\\");

        for (text, encoded) in [
            ("", ""),
            ("a", "YQ=="),
            ("ab", "YWI="),
            ("abc", "YWJj"),
            ("copied", "Y29waWVk"),
            ("\u{e9}t\u{e9}?>", "w6l0w6k/Pg=="),
        ] {
            let mut out = Vec::new();
            clipboard(text, &mut out);
            assert_eq!(
                String::from_utf8(out).expect("ASCII"),
                format!("\x1b]52;c;{encoded}\x1b\\")
            );
        }
    }
}
