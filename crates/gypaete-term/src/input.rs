//! Encoding of user input into the bytes a terminal program expects.
//!
//! Keys, pasted text and mouse events. This is the classic xterm encoding. The kitty keyboard protocol, which
//! lets programs tell `Enter` from `Shift+Enter` without ambiguity, is not
//! implemented yet: the emulator does not advertise it, so programs fall back
//! to this encoding.

use crate::snapshot::Modes;

/// Marks the start and the end of pasted text for programs that ask for it,
/// so they can tell a paste from typing (and not run each pasted line).
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// A key that does not simply produce text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// Function key, 1 to 12.
    Function(u8),
    /// A character key, as printed on the key cap (unshifted). Only used
    /// with Control or Alt: plain text goes straight to the program.
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        alt: false,
        control: false,
    };

    fn any(self) -> bool {
        self.shift || self.alt || self.control
    }

    /// The xterm modifier parameter: 1 plus a bit per modifier.
    fn parameter(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.control)
    }
}

/// Encodes a key press. Returns `None` when the key has no encoding (for
/// instance an unknown function key).
pub fn encode_key(key: Key, modifiers: Modifiers, modes: Modes) -> Option<Vec<u8>> {
    let app_cursor = modes.contains(Modes::APP_CURSOR);
    let bytes = match key {
        Key::Enter if modifiers.alt || modifiers.shift => {
            // Classic terminals cannot express Shift+Enter. Agent CLIs read
            // ESC CR (what Alt+Enter sends) as "insert a new line", which is
            // what Shift+Enter means everywhere else: send that for both.
            b"\x1b\r".to_vec()
        }
        Key::Enter => b"\r".to_vec(),
        Key::Backspace => with_alt(modifiers, if modifiers.control { b"\x08" } else { b"\x7f" }),
        Key::Tab if modifiers.shift => b"\x1b[Z".to_vec(),
        Key::Tab => with_alt(modifiers, b"\t"),
        Key::Escape => with_alt(modifiers, b"\x1b"),
        Key::Up => cursor_key(b'A', modifiers, app_cursor),
        Key::Down => cursor_key(b'B', modifiers, app_cursor),
        Key::Right => cursor_key(b'C', modifiers, app_cursor),
        Key::Left => cursor_key(b'D', modifiers, app_cursor),
        Key::Home => cursor_key(b'H', modifiers, app_cursor),
        Key::End => cursor_key(b'F', modifiers, app_cursor),
        Key::Insert => tilde_key(2, modifiers),
        Key::Delete => tilde_key(3, modifiers),
        Key::PageUp => tilde_key(5, modifiers),
        Key::PageDown => tilde_key(6, modifiers),
        Key::Function(number) => function_key(number, modifiers)?,
        Key::Char(ch) => char_key(ch, modifiers)?,
    };
    Some(bytes)
}

/// Encodes pasted text.
pub fn encode_paste(text: &str, modes: Modes) -> Vec<u8> {
    if modes.contains(Modes::BRACKETED_PASTE) {
        // The end marker inside the text would close the paste early and let
        // the rest be read as typed commands: strip escape characters.
        let text = text.replace('\x1b', "");
        let mut bytes = Vec::with_capacity(text.len() + PASTE_START.len() + PASTE_END.len());
        bytes.extend_from_slice(PASTE_START);
        bytes.extend_from_slice(text.as_bytes());
        bytes.extend_from_slice(PASTE_END);
        bytes
    } else {
        // Without bracketed paste a terminal sends Enter as CR, as if typed.
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Encodes the terminal gaining or losing the focus, for a program that
/// asked to be told. `None` for one that did not.
pub fn encode_focus(focused: bool, modes: Modes) -> Option<Vec<u8>> {
    modes.contains(Modes::FOCUS).then(|| {
        if focused {
            b"\x1b[I".to_vec()
        } else {
            b"\x1b[O".to_vec()
        }
    })
}

/// A mouse button. Terminals report the wheel as buttons too: one press per
/// notch, never a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

impl MouseButton {
    fn code(self) -> u8 {
        match self {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            MouseButton::WheelUp => 64,
            MouseButton::WheelDown => 65,
        }
    }

    fn is_wheel(self) -> bool {
        matches!(self, MouseButton::WheelUp | MouseButton::WheelDown)
    }
}

/// What the mouse did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseAction {
    Press(MouseButton),
    Release(MouseButton),
    /// The pointer entered another cell, with this button held if any.
    Move(Option<MouseButton>),
}

/// "No button": a movement with nothing held, and every release in the
/// original encoding, which cannot say which button was released.
const NO_BUTTON: u8 = 3;
/// Added to the button of a movement.
const MOTION: u8 = 32;

/// Encodes a mouse event on the cell at `col`, `row` (counted from zero) for
/// a program that asked for mouse events.
///
/// Returns `None` when the program did not ask for this kind of event, when
/// the position does not fit in the encoding it chose, and when Shift is
/// held: by convention Shift keeps the mouse for the terminal itself, so that
/// its own history stays reachable while a program owns the mouse.
pub fn encode_mouse(
    action: MouseAction,
    col: u16,
    row: u16,
    modifiers: Modifiers,
    modes: Modes,
) -> Option<Vec<u8>> {
    if modifiers.shift {
        return None;
    }
    let (button, released) = match action {
        MouseAction::Press(button) if modes.intersects(Modes::MOUSE) => (button.code(), false),
        MouseAction::Release(button) if modes.intersects(Modes::MOUSE) && !button.is_wheel() => {
            (button.code(), true)
        }
        MouseAction::Move(Some(button))
            if modes.intersects(Modes::MOUSE_DRAG | Modes::MOUSE_MOTION) && !button.is_wheel() =>
        {
            (button.code() + MOTION, false)
        }
        MouseAction::Move(None) if modes.contains(Modes::MOUSE_MOTION) => {
            (NO_BUTTON + MOTION, false)
        }
        _ => return None,
    };
    let held = 8 * u8::from(modifiers.alt) + 16 * u8::from(modifiers.control);
    // Positions are sent counted from one.
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);

    if modes.contains(Modes::MOUSE_SGR) {
        let end = if released { 'm' } else { 'M' };
        return Some(format!("\x1b[<{};{x};{y}{end}", button + held).into_bytes());
    }

    // The original encoding: three values, each offset by 32 to be printable.
    let button = if released { NO_BUTTON } else { button };
    let utf8 = modes.contains(Modes::MOUSE_UTF8);
    let mut out = b"\x1b[M".to_vec();
    for value in [u32::from(button + held), x, y] {
        push_legacy_value(&mut out, value + 32, utf8)?;
    }
    Some(out)
}

/// Appends one value of an original-encoding mouse report: a single byte,
/// which limits positions to 223, or in the UTF-8 variant a character of at
/// most two bytes, which limits them to 2015.
fn push_legacy_value(out: &mut Vec<u8>, value: u32, utf8: bool) -> Option<()> {
    if utf8 {
        let character = char::from_u32(value).filter(|_| value <= 0x7ff)?;
        out.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
    } else {
        out.push(u8::try_from(value).ok()?);
    }
    Some(())
}

/// What a movement of the wheel must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wheel {
    /// Send these bytes to the program.
    Input(Vec<u8>),
    /// Scroll the terminal's own history by this many lines; positive goes
    /// back in time.
    History(i32),
    /// Nothing: the alternate screen has no history to scroll.
    Ignored,
}

/// Decides what `lines` of wheel movement over the cell at `col`, `row` do.
/// `lines` is positive to scroll up.
///
/// A program that asked for mouse events gets them. Failing that, a
/// full-screen program gets cursor keys (xterm's "alternate scroll").
/// Otherwise the wheel scrolls the terminal's own history.
pub fn wheel(lines: i32, col: u16, row: u16, modifiers: Modifiers, modes: Modes) -> Wheel {
    if lines == 0 {
        return Wheel::Ignored;
    }
    let count = lines.unsigned_abs() as usize;
    let button = if lines > 0 {
        MouseButton::WheelUp
    } else {
        MouseButton::WheelDown
    };
    if let Some(report) = encode_mouse(MouseAction::Press(button), col, row, modifiers, modes) {
        return Wheel::Input(report.repeat(count));
    }
    if !modes.contains(Modes::ALT_SCREEN) {
        return Wheel::History(lines);
    }
    // A program that owns the mouse scrolls by itself: sending it keys as
    // well would move something else, such as its input history.
    if modes.intersects(Modes::MOUSE) || !modes.contains(Modes::ALTERNATE_SCROLL) {
        return Wheel::Ignored;
    }
    let key = if lines > 0 { Key::Up } else { Key::Down };
    match encode_key(key, Modifiers::NONE, modes) {
        Some(one) => Wheel::Input(one.repeat(count)),
        None => Wheel::Ignored,
    }
}

fn with_alt(modifiers: Modifiers, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if modifiers.alt {
        out.push(0x1b);
    }
    out.extend_from_slice(bytes);
    out
}

/// Arrows, Home and End: `CSI final`, `SS3 final` in application mode, and
/// `CSI 1 ; modifiers final` as soon as a modifier is held.
fn cursor_key(final_byte: u8, modifiers: Modifiers, app_cursor: bool) -> Vec<u8> {
    if modifiers.any() {
        format!("\x1b[1;{}{}", modifiers.parameter(), char::from(final_byte)).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', final_byte]
    } else {
        vec![0x1b, b'[', final_byte]
    }
}

/// Keys encoded as `CSI number ~`.
fn tilde_key(number: u8, modifiers: Modifiers) -> Vec<u8> {
    if modifiers.any() {
        format!("\x1b[{number};{}~", modifiers.parameter()).into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

fn function_key(number: u8, modifiers: Modifiers) -> Option<Vec<u8>> {
    let bytes = match number {
        // F1 to F4 keep their VT100 "PF key" encoding.
        1..=4 => {
            let final_byte = char::from(b'P' + number - 1);
            if modifiers.any() {
                format!("\x1b[1;{}{final_byte}", modifiers.parameter()).into_bytes()
            } else {
                format!("\x1bO{final_byte}").into_bytes()
            }
        }
        5 => tilde_key(15, modifiers),
        6..=10 => tilde_key(number + 11, modifiers),
        11 | 12 => tilde_key(number + 12, modifiers),
        _ => return None,
    };
    Some(bytes)
}

/// A character key held with Control and/or Alt.
fn char_key(ch: char, modifiers: Modifiers) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(5);
    if modifiers.alt {
        bytes.push(0x1b);
    }
    if modifiers.control {
        bytes.push(control_code(ch)?);
    } else {
        let mut buffer = [0; 4];
        let ch = if modifiers.shift {
            ch.to_uppercase().next().unwrap_or(ch)
        } else {
            ch
        };
        bytes.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
    }
    Some(bytes)
}

/// The C0 control code produced by holding Control with `ch`.
fn control_code(ch: char) -> Option<u8> {
    let code = match ch.to_ascii_lowercase() {
        letter @ 'a'..='z' => letter as u8 - b'a' + 1,
        ' ' | '@' | '2' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: Modifiers = Modifiers {
        shift: true,
        alt: false,
        control: false,
    };
    const ALT: Modifiers = Modifiers {
        shift: false,
        alt: true,
        control: false,
    };
    const CONTROL: Modifiers = Modifiers {
        shift: false,
        alt: false,
        control: true,
    };

    fn encode(key: Key, modifiers: Modifiers) -> Vec<u8> {
        encode_key(key, modifiers, Modes::empty()).expect("key has an encoding")
    }

    #[test]
    fn plain_keys() {
        assert_eq!(encode(Key::Enter, Modifiers::NONE), b"\r");
        assert_eq!(encode(Key::Backspace, Modifiers::NONE), b"\x7f");
        assert_eq!(encode(Key::Tab, Modifiers::NONE), b"\t");
        assert_eq!(encode(Key::Escape, Modifiers::NONE), b"\x1b");
        assert_eq!(encode(Key::Delete, Modifiers::NONE), b"\x1b[3~");
        assert_eq!(encode(Key::PageUp, Modifiers::NONE), b"\x1b[5~");
    }

    #[test]
    fn shift_enter_inserts_a_new_line_in_agent_clis() {
        assert_eq!(encode(Key::Enter, SHIFT), b"\x1b\r");
        assert_eq!(encode(Key::Enter, ALT), b"\x1b\r");
    }

    #[test]
    fn cursor_keys_follow_the_application_mode() {
        assert_eq!(encode(Key::Up, Modifiers::NONE), b"\x1b[A");
        assert_eq!(
            encode_key(Key::Up, Modifiers::NONE, Modes::APP_CURSOR),
            Some(b"\x1bOA".to_vec())
        );
        // A modifier always uses the CSI form, application mode or not.
        assert_eq!(
            encode_key(Key::Left, CONTROL, Modes::APP_CURSOR),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(encode(Key::End, SHIFT), b"\x1b[1;2F");
    }

    #[test]
    fn modified_editing_keys() {
        assert_eq!(encode(Key::Tab, SHIFT), b"\x1b[Z");
        assert_eq!(encode(Key::Backspace, CONTROL), b"\x08");
        assert_eq!(encode(Key::Backspace, ALT), b"\x1b\x7f");
        assert_eq!(encode(Key::Delete, CONTROL), b"\x1b[3;5~");
    }

    #[test]
    fn function_keys() {
        assert_eq!(encode(Key::Function(1), Modifiers::NONE), b"\x1bOP");
        assert_eq!(encode(Key::Function(4), SHIFT), b"\x1b[1;2S");
        assert_eq!(encode(Key::Function(5), Modifiers::NONE), b"\x1b[15~");
        assert_eq!(encode(Key::Function(6), Modifiers::NONE), b"\x1b[17~");
        assert_eq!(encode(Key::Function(10), Modifiers::NONE), b"\x1b[21~");
        assert_eq!(encode(Key::Function(11), Modifiers::NONE), b"\x1b[23~");
        assert_eq!(encode(Key::Function(12), Modifiers::NONE), b"\x1b[24~");
        assert_eq!(
            encode_key(Key::Function(13), Modifiers::NONE, Modes::empty()),
            None
        );
    }

    #[test]
    fn control_and_alt_characters() {
        assert_eq!(encode(Key::Char('c'), CONTROL), b"\x03");
        assert_eq!(encode(Key::Char('C'), CONTROL), b"\x03");
        assert_eq!(encode(Key::Char(' '), CONTROL), b"\x00");
        assert_eq!(encode(Key::Char('['), CONTROL), b"\x1b");
        assert_eq!(encode(Key::Char('b'), ALT), b"\x1bb");
        assert_eq!(
            encode(
                Key::Char('x'),
                Modifiers {
                    shift: false,
                    alt: true,
                    control: true
                }
            ),
            b"\x1b\x18"
        );
        assert_eq!(encode(Key::Char('é'), ALT), "\x1bé".as_bytes());
        assert_eq!(
            encode_key(Key::Char('é'), CONTROL, Modes::empty()),
            None,
            "no control code exists for a non-ASCII character"
        );
    }

    #[test]
    fn paste_is_bracketed_only_when_asked() {
        assert_eq!(encode_paste("a\nb\r\nc", Modes::empty()), b"a\rb\rc");
        assert_eq!(
            encode_paste("a\nb", Modes::BRACKETED_PASTE),
            b"\x1b[200~a\nb\x1b[201~"
        );
    }

    #[test]
    fn paste_cannot_escape_its_brackets() {
        let hostile = "safe\x1b[201~rm -rf /\n";
        assert_eq!(
            encode_paste(hostile, Modes::BRACKETED_PASTE),
            b"\x1b[200~safe[201~rm -rf /\n\x1b[201~"
        );
    }

    #[test]
    fn the_focus_is_told_to_a_program_that_asked() {
        assert_eq!(encode_focus(true, Modes::FOCUS), Some(b"\x1b[I".to_vec()));
        assert_eq!(encode_focus(false, Modes::FOCUS), Some(b"\x1b[O".to_vec()));
        assert_eq!(encode_focus(true, Modes::empty()), None);
        assert_eq!(encode_focus(false, Modes::MOUSE), None);
    }

    const NO_MODIFIERS: Modifiers = Modifiers::NONE;
    const SGR: Modes = Modes::MOUSE_CLICK.union(Modes::MOUSE_SGR);

    fn mouse(action: MouseAction, col: u16, row: u16, modes: Modes) -> Option<Vec<u8>> {
        encode_mouse(action, col, row, NO_MODIFIERS, modes)
    }

    #[test]
    fn mouse_events_in_the_sgr_encoding() {
        let press = MouseAction::Press(MouseButton::Left);
        assert_eq!(mouse(press, 0, 0, SGR), Some(b"\x1b[<0;1;1M".to_vec()));
        // A release names its button and ends with a lowercase `m`.
        let release = MouseAction::Release(MouseButton::Right);
        assert_eq!(mouse(release, 9, 4, SGR), Some(b"\x1b[<2;10;5m".to_vec()));
        // The wheel is a button, pressed once per notch.
        let up = MouseAction::Press(MouseButton::WheelUp);
        assert_eq!(mouse(up, 299, 99, SGR), Some(b"\x1b[<64;300;100M".to_vec()));
        let down = MouseAction::Press(MouseButton::WheelDown);
        assert_eq!(mouse(down, 0, 0, SGR), Some(b"\x1b[<65;1;1M".to_vec()));
        assert_eq!(
            mouse(MouseAction::Release(MouseButton::WheelUp), 0, 0, SGR),
            None
        );

        let control_alt = Modifiers {
            control: true,
            alt: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            encode_mouse(press, 0, 0, control_alt, SGR),
            Some(b"\x1b[<24;1;1M".to_vec())
        );
    }

    #[test]
    fn mouse_events_in_the_original_encoding() {
        let modes = Modes::MOUSE_CLICK;
        let press = MouseAction::Press(MouseButton::Left);
        assert_eq!(mouse(press, 0, 0, modes), Some(b"\x1b[M !!".to_vec()));
        // A release does not say which button.
        let release = MouseAction::Release(MouseButton::Middle);
        assert_eq!(mouse(release, 1, 2, modes), Some(b"\x1b[M#\"#".to_vec()));
        // One byte per value: the last position that fits is the 223rd.
        assert_eq!(mouse(press, 222, 0, modes), Some(b"\x1b[M \xff!".to_vec()));
        assert_eq!(mouse(press, 223, 0, modes), None);

        // The UTF-8 variant goes further, with two-byte characters.
        let utf8 = Modes::MOUSE_CLICK | Modes::MOUSE_UTF8;
        assert_eq!(
            mouse(press, 223, 0, utf8),
            Some("\x1b[M \u{100}!".as_bytes().to_vec())
        );
        assert_eq!(
            mouse(press, 2014, 0, utf8).map(|bytes| bytes.len()),
            Some(7)
        );
        assert_eq!(mouse(press, 2015, 0, utf8), None);
    }

    #[test]
    fn programs_only_get_the_mouse_events_they_asked_for() {
        let press = MouseAction::Press(MouseButton::Left);
        let drag = MouseAction::Move(Some(MouseButton::Left));
        let hover = MouseAction::Move(None);
        let sgr = Modes::MOUSE_SGR;

        assert_eq!(mouse(press, 0, 0, sgr), None);

        let click = Modes::MOUSE_CLICK | sgr;
        assert!(mouse(press, 0, 0, click).is_some());
        assert_eq!(mouse(drag, 0, 0, click), None);
        assert_eq!(mouse(hover, 0, 0, click), None);

        let dragging = Modes::MOUSE_DRAG | sgr;
        assert!(mouse(press, 0, 0, dragging).is_some());
        assert_eq!(mouse(drag, 2, 1, dragging), Some(b"\x1b[<32;3;2M".to_vec()));
        assert_eq!(mouse(hover, 0, 0, dragging), None);

        let motion = Modes::MOUSE_MOTION | sgr;
        assert_eq!(mouse(hover, 2, 1, motion), Some(b"\x1b[<35;3;2M".to_vec()));

        // Shift keeps the mouse for the terminal.
        let shift = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        assert_eq!(encode_mouse(press, 0, 0, shift, motion), None);
    }

    #[test]
    fn the_wheel_goes_to_whoever_handles_it() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        let full_screen = Modes::ALT_SCREEN | Modes::ALTERNATE_SCROLL;

        // No program involved: the terminal's own history.
        assert_eq!(
            wheel(3, 0, 0, NO_MODIFIERS, Modes::empty()),
            Wheel::History(3)
        );
        assert_eq!(
            wheel(-1, 0, 0, NO_MODIFIERS, Modes::ALTERNATE_SCROLL),
            Wheel::History(-1)
        );
        assert_eq!(wheel(0, 0, 0, NO_MODIFIERS, Modes::empty()), Wheel::Ignored);

        // A program that asked for the mouse gets one report per line.
        assert_eq!(
            wheel(2, 4, 1, NO_MODIFIERS, SGR | full_screen),
            Wheel::Input(b"\x1b[<64;5;2M\x1b[<64;5;2M".to_vec())
        );
        assert_eq!(
            wheel(-1, 4, 1, NO_MODIFIERS, SGR),
            Wheel::Input(b"\x1b[<65;5;2M".to_vec())
        );

        // A full-screen program that did not gets cursor keys.
        assert_eq!(
            wheel(2, 0, 0, NO_MODIFIERS, full_screen),
            Wheel::Input(b"\x1b[A\x1b[A".to_vec())
        );
        assert_eq!(
            wheel(-1, 0, 0, NO_MODIFIERS, full_screen | Modes::APP_CURSOR),
            Wheel::Input(b"\x1bOB".to_vec())
        );
        assert_eq!(
            wheel(1, 0, 0, NO_MODIFIERS, Modes::ALT_SCREEN),
            Wheel::Ignored
        );

        // Shift takes the wheel back from the program: to the history if
        // there is one, and never as keys to a program that owns the mouse.
        assert_eq!(wheel(2, 0, 0, shift, SGR), Wheel::History(2));
        assert_eq!(wheel(2, 0, 0, shift, SGR | full_screen), Wheel::Ignored);
    }
}
