//! Encoding of user input into the bytes a terminal program expects.
//!
//! This is the classic xterm encoding. The kitty keyboard protocol, which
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

/// Encodes wheel movement on the alternate screen as cursor keys, for
/// full-screen programs that scroll with arrows. `lines` is positive to
/// scroll up. Returns `None` when the mode does not apply.
pub fn encode_alternate_scroll(lines: i32, modes: Modes) -> Option<Vec<u8>> {
    if lines == 0 || !modes.contains(Modes::ALT_SCREEN | Modes::ALTERNATE_SCROLL) {
        return None;
    }
    let key = if lines > 0 { Key::Up } else { Key::Down };
    let one = encode_key(key, Modifiers::NONE, modes)?;
    Some(one.repeat(lines.unsigned_abs() as usize))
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
    fn wheel_becomes_cursor_keys_on_the_alternate_screen() {
        let modes = Modes::ALT_SCREEN | Modes::ALTERNATE_SCROLL;
        assert_eq!(
            encode_alternate_scroll(2, modes),
            Some(b"\x1b[A\x1b[A".to_vec())
        );
        assert_eq!(encode_alternate_scroll(-1, modes), Some(b"\x1b[B".to_vec()));
        assert_eq!(encode_alternate_scroll(0, modes), None);
        assert_eq!(encode_alternate_scroll(3, Modes::ALT_SCREEN), None);
    }
}
