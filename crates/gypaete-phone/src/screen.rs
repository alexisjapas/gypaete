//! A terminal on the screen of the phone: what changed of it since it was
//! last drawn, and what the user does in it.

use std::sync::Arc;

use gypaete_client::{Client, Holding, RemoteEvent, RemoteTerminal, SessionId};
use gypaete_term::input::{self, Key, Modifiers, Wheel};
use gypaete_term::{Cell, CellFlags, CursorShape, GridSize, Rgb, Snapshot};
use parking_lot::Mutex;

use crate::follow::{Hub, in_words};
use crate::view::computer_of_session;

/// Told of a terminal or of a conversation, on a thread of its own: it returns
/// quickly.
#[uniffi::export(with_foreign)]
pub trait ScreenWatcher: Send + Sync {
    /// There is something to draw: [`Screen::draw`], or [`crate::Talk::draw`].
    fn changed(&self);
    /// The program asks for the attention of the user.
    fn bell(&self);
    /// What is said in the place of the terminal, or beside it: its program
    /// ended, or its computer is lost. Empty once it goes on.
    fn said(&self, words: String);
}

/// A key that writes nothing by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PhoneKey {
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
}

/// What changed of a terminal since it was last drawn.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Drawing {
    pub cols: u16,
    pub rows: u16,
    pub background: u32,
    /// The rows that are not as they were, whole. Those that are not in it
    /// are to be kept, unless `anew`.
    pub lines: Vec<Line>,
    /// Nothing of before is kept: the size or the colors changed.
    pub anew: bool,
    pub cursor: Option<Cursor>,
    /// How many lines the view is above the last ones.
    pub scrolled_back: u32,
    /// The terminal has the size of another window, where it is used: it
    /// takes that of the phone once the user acts here.
    pub taken: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Line {
    pub row: u16,
    pub runs: Vec<Run>,
}

/// Characters that are drawn alike. Each is one cell wide, except when there
/// is only one, with what combines with it: that one is `cells` wide.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Run {
    pub col: u16,
    pub cells: u16,
    pub text: String,
    /// As `0xRRGGBB`.
    pub color: u32,
    /// `None` where it is the background of the terminal.
    pub background: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    /// It covers its cell, rather than being beside or under it.
    pub block: bool,
    pub color: u32,
}

/// A terminal that is open on the phone. Closing it leaves the session as it
/// is.
#[derive(uniffi::Object)]
pub struct Screen {
    attached: Arc<Attached>,
    drawn: Mutex<Drawn>,
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screen").finish_non_exhaustive()
    }
}

/// A session that is open on the phone, over one connection after the other.
pub(crate) struct Attached {
    computer: String,
    /// The session, by the name its daemon gives it.
    session: SessionId,
    watcher: Arc<dyn ScreenWatcher>,
    terminal: Mutex<Option<RemoteTerminal>>,
    /// What this phone had of the size of the session when its connection
    /// was lost.
    held: Mutex<Option<Holding>>,
    room: Mutex<Option<(GridSize, (u16, u16))>>,
}

/// What was last drawn, and what is to be: both keep their allocations.
#[derive(Default)]
struct Drawn {
    before: Snapshot,
    now: Snapshot,
}

impl Attached {
    /// Attaches to a session, by the name it has here, now and each time its
    /// computer answers again.
    pub(crate) fn open(hub: &Hub, session: &str, watcher: Arc<dyn ScreenWatcher>) -> Arc<Self> {
        let attached = Arc::new(Self {
            computer: computer_of_session(session).unwrap_or_default().to_owned(),
            session: SessionId::new(gypaete_client::names::bare(session)),
            watcher,
            terminal: Mutex::new(None),
            held: Mutex::new(None),
            room: Mutex::new(None),
        });
        hub.keep_attached(&attached);
        match hub.client(&attached.computer) {
            Ok(client) => attached.attach(&client),
            Err(error) => attached.watcher.said(in_words(&error)),
        }
        attached
    }

    pub(crate) fn session(&self) -> &SessionId {
        &self.session
    }

    pub(crate) fn computer(&self) -> &str {
        &self.computer
    }

    /// Attaches to the session over `client`.
    pub(crate) fn attach(self: &Arc<Self>, client: &Client) {
        // First, for the whole screen is sent once: what was attached before
        // would take it, were it drawn meanwhile.
        let before = self.terminal.lock().take();
        if let Some(before) = before {
            let mut held = self.held.lock();
            held.get_or_insert_with(|| before.holding());
        }
        let weak = Arc::downgrade(self);
        let attached = client.attach(&self.session, move |event| {
            if let Some(attached) = weak.upgrade() {
                attached.heard(event);
            }
        });
        match attached {
            Ok(terminal) => {
                if let Some(held) = self.held.lock().take() {
                    terminal.resume(held);
                }
                if let Some((size, cell)) = *self.room.lock() {
                    terminal.resize(size, cell);
                }
                *self.terminal.lock() = Some(terminal);
                self.watcher.said(String::new());
                self.watcher.changed();
            }
            Err(error) => self.watcher.said(in_words(&error)),
        }
    }

    fn heard(&self, event: RemoteEvent) {
        match event {
            RemoteEvent::Screen | RemoteEvent::Conversation => self.watcher.changed(),
            RemoteEvent::Bell => self.watcher.bell(),
            RemoteEvent::Exited(exit) => self.watcher.said(match exit.code {
                Some(0) => "Its program ended.".to_owned(),
                Some(code) => format!("Its program ended with the code {code}."),
                None => "Its program was ended.".to_owned(),
            }),
            RemoteEvent::Stopped => self.watcher.said("It is stopped.".to_owned()),
            RemoteEvent::Closed => self.watcher.said("It is closed.".to_owned()),
            RemoteEvent::Disconnected => {
                if let Some(terminal) = &*self.terminal.lock() {
                    *self.held.lock() = Some(terminal.holding());
                }
                self.watcher
                    .said(format!("{} does not answer", self.computer));
            }
            // What a program puts on the clipboard of its user is for the
            // computer it runs on.
            RemoteEvent::Title(_) | RemoteEvent::ClipboardStore(_) => {}
        }
    }

    pub(crate) fn with<T>(&self, act: impl FnOnce(&RemoteTerminal) -> T) -> Option<T> {
        self.terminal.lock().as_ref().map(act)
    }
}

impl Screen {
    pub(crate) fn open(hub: &Hub, session: &str, watcher: Arc<dyn ScreenWatcher>) -> Arc<Self> {
        Arc::new(Self {
            attached: Attached::open(hub, session, watcher),
            drawn: Mutex::new(Drawn::default()),
        })
    }
}

#[uniffi::export]
impl Screen {
    /// What changed since the last time; `None` when nothing did, or before
    /// the first screen came.
    pub fn draw(&self) -> Option<Drawing> {
        let mut drawn = self.drawn.lock();
        let Drawn { before, now } = &mut *drawn;
        let taken = self.attached.with(|terminal| {
            terminal.snapshot(now);
            terminal.is_taken()
        })?;
        if now.cells.is_empty() {
            return None;
        }
        let drawing = drawing(before, now, taken);
        before.clone_from(now);
        Some(drawing)
    }

    /// How many cells there is room for, and the size of one in pixels.
    pub fn resize(&self, cols: u16, rows: u16, cell_width: u16, cell_height: u16) {
        let room = (GridSize::new(cols, rows), (cell_width, cell_height));
        *self.attached.room.lock() = Some(room);
        self.attached
            .with(|terminal| terminal.resize(room.0, room.1));
    }

    /// Gives the terminal the size of the phone, as when the user acts.
    pub fn take(&self) {
        self.attached.with(RemoteTerminal::take);
    }

    /// Writes what the user wrote, as if pasted, without sending it.
    pub fn write(&self, text: String) {
        self.attached.with(|terminal| {
            terminal.take();
            terminal.send_input(input::encode_paste(&text, terminal.modes()));
        });
    }

    /// Presses a key.
    pub fn press(&self, key: PhoneKey, shift: bool) {
        let key = match key {
            PhoneKey::Enter => Key::Enter,
            PhoneKey::Backspace => Key::Backspace,
            PhoneKey::Tab => Key::Tab,
            PhoneKey::Escape => Key::Escape,
            PhoneKey::Up => Key::Up,
            PhoneKey::Down => Key::Down,
            PhoneKey::Left => Key::Left,
            PhoneKey::Right => Key::Right,
            PhoneKey::PageUp => Key::PageUp,
            PhoneKey::PageDown => Key::PageDown,
        };
        let held = Modifiers {
            shift,
            ..Modifiers::NONE
        };
        self.send_key(key, held);
    }

    /// Types one character, with Control held or not.
    pub fn type_character(&self, character: String, control: bool) {
        let Some(character) = character.chars().next() else {
            return;
        };
        let held = Modifiers {
            control,
            ..Modifiers::NONE
        };
        self.send_key(Key::Char(character), held);
    }

    /// Scrolls by so many lines over a cell, back in time when positive: as
    /// the wheel of a mouse does, for a program that follows it too.
    pub fn scroll(&self, lines: i32, col: u16, row: u16) {
        self.attached.with(|terminal| {
            match input::wheel(lines, col, row, Modifiers::NONE, terminal.modes()) {
                Wheel::Input(bytes) => terminal.send_report(bytes),
                Wheel::History(lines) => terminal.scroll(lines),
                Wheel::Ignored => {}
            }
        });
    }
}

impl Screen {
    fn send_key(&self, key: Key, held: Modifiers) {
        self.attached.with(|terminal| {
            if let Some(bytes) = input::encode_key(key, held, terminal.modes()) {
                terminal.take();
                terminal.send_input(bytes);
            }
        });
    }
}

fn hex(color: Rgb) -> u32 {
    (u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)
}

/// What is to be drawn to go from a screen to another.
fn drawing(before: &Snapshot, now: &Snapshot, taken: bool) -> Drawing {
    let anew = before.size != now.size || before.background != now.background;
    let combined = |screen: &Snapshot, row: u16| -> Vec<(u32, char)> {
        let cols = u32::from(screen.size.cols);
        let first = u32::from(row) * cols;
        let of_row = screen
            .combining
            .iter()
            .filter(|(at, _)| (first..first + cols).contains(at));
        of_row.copied().collect()
    };
    let lines = (0..now.size.rows)
        .filter(|row| {
            anew || before.row(*row) != now.row(*row)
                || combined(before, *row) != combined(now, *row)
        })
        .map(|row| Line {
            row,
            runs: runs(now.row(row), &combined(now, row), row, now),
        })
        .collect();
    Drawing {
        cols: now.size.cols,
        rows: now.size.rows,
        background: hex(now.background),
        lines,
        anew,
        cursor: now.cursor.map(|cursor| Cursor {
            col: cursor.col,
            row: cursor.row,
            block: cursor.shape == CursorShape::Block,
            color: hex(cursor.color),
        }),
        scrolled_back: u32::try_from(now.display_offset).unwrap_or(u32::MAX),
        taken,
    }
}

fn runs(cells: &[Cell], combining: &[(u32, char)], row: u16, screen: &Snapshot) -> Vec<Run> {
    const LOOK: CellFlags = CellFlags::BOLD
        .union(CellFlags::ITALIC)
        .union(CellFlags::UNDERLINE)
        .union(CellFlags::STRIKEOUT);
    let first = u32::from(row) * u32::from(screen.size.cols);
    let mut runs: Vec<Run> = Vec::new();
    // Whether the last run can be made longer, and with what look.
    let mut open: Option<(Rgb, Rgb, CellFlags)> = None;
    for (col, cell) in (0_u16..).zip(cells) {
        if cell.flags.contains(CellFlags::WIDE_SPACER) {
            continue;
        }
        let at = first + u32::from(col);
        let with = combining.iter().filter(|(of, _)| *of == at);
        let mut text = String::from(cell.ch);
        text.extend(with.map(|(_, character)| *character));
        let look = (cell.fg, cell.bg, cell.flags & LOOK);
        let is_wide = cell.flags.contains(CellFlags::WIDE);
        let is_alone = is_wide || text.chars().nth(1).is_some();
        if !is_alone
            && open == Some(look)
            && let Some(last) = runs.last_mut()
        {
            last.text.push(cell.ch);
            last.cells += 1;
            continue;
        }
        open = (!is_alone).then_some(look);
        runs.push(Run {
            col,
            cells: if is_wide { 2 } else { 1 },
            text,
            color: hex(cell.fg),
            background: (cell.bg != screen.background).then(|| hex(cell.bg)),
            bold: cell.flags.contains(CellFlags::BOLD),
            italic: cell.flags.contains(CellFlags::ITALIC),
            underline: cell.flags.contains(CellFlags::UNDERLINE),
            strikeout: cell.flags.contains(CellFlags::STRIKEOUT),
        });
    }
    // Blanks that show nothing are not drawn.
    runs.retain(|run| {
        run.background.is_some()
            || run.underline
            || run.strikeout
            || run.text.chars().any(|character| character != ' ')
    });
    runs
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig};

    use super::*;

    fn screen(cols: u16, rows: u16, written: &str) -> Snapshot {
        let mut emulator = Emulator::new(GridSize::new(cols, rows), EmulatorConfig::default());
        emulator.advance(written.as_bytes());
        let mut screen = Snapshot::default();
        emulator.snapshot(&mut screen);
        screen
    }

    fn texts(line: &Line) -> Vec<(u16, u16, &str)> {
        line.runs
            .iter()
            .map(|run| (run.col, run.cells, run.text.as_str()))
            .collect()
    }

    #[test]
    fn characters_that_look_alike_are_drawn_at_once_and_blanks_are_not() {
        let now = screen(20, 2, "plain \x1b[1mbold\x1b[0m\r\n");
        let drawn = drawing(&Snapshot::default(), &now, false);
        assert!(drawn.anew);
        assert_eq!(drawn.lines.len(), 2);
        assert_eq!(texts(&drawn.lines[0]), [(0, 6, "plain "), (6, 4, "bold")]);
        assert!(drawn.lines[0].runs[1].bold);
        assert!(drawn.lines[1].runs.is_empty());
    }

    #[test]
    fn what_is_not_one_cell_wide_is_drawn_alone() {
        let now = screen(20, 1, "a漢b e\u{301}f");
        let drawn = drawing(&Snapshot::default(), &now, false);
        assert_eq!(
            texts(&drawn.lines[0]),
            [
                (0, 1, "a"),
                (1, 2, "漢"),
                (3, 2, "b "),
                (5, 1, "e\u{301}"),
                (6, 14, "f             ")
            ]
        );
    }

    #[test]
    fn only_the_rows_that_changed_are_drawn_again() {
        let (one, two) = (screen(10, 3, "a\r\nb\r\nc"), screen(10, 3, "a\r\nB\r\nc"));
        let drawn = drawing(&one, &two, false);
        assert!(!drawn.anew);
        assert_eq!(
            drawn.lines.iter().map(|line| line.row).collect::<Vec<_>>(),
            [1]
        );
        assert!(drawing(&two, &two, false).lines.is_empty());
        // Another size: nothing of before is where it was.
        let wider = screen(12, 3, "a\r\nB\r\nc");
        assert_eq!(drawing(&two, &wider, false).lines.len(), 3);
    }
}
