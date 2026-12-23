//! Telling programs whether their terminal is dark or light (mode 2031).
//!
//! A program can ask its terminal for its background once, and pick its own
//! colors for it. One that also turns mode 2031 on is told when the terminal
//! goes from dark to light or back, and picks them again. It can also ask
//! which it is (`CSI ? 996 n`). The answer is the same in both cases:
//! `CSI ? 997 ; 1 n` for dark, `CSI ? 997 ; 2 n` for light.
//!
//! The emulation library knows neither, and drops them without telling. The
//! output of the program is therefore looked through for these sequences
//! only, next to the library, which still reads all of it.

/// The mode that asks for notifications.
const MODE: u32 = 2031;
/// The status report that asks which it is now.
const ASKED: u32 = 996;

/// What the library answers to a program that asks whether it knows the
/// mode: that it does not.
pub(crate) const MODE_UNKNOWN: &str = "\x1b[?2031;0$y";

/// The longest parameters that are read: a sequence that is longer sets
/// more modes at once than any program does.
const LONGEST: usize = 64;

/// What is said to a program, given whether the terminal is dark.
pub(crate) fn report(dark: bool) -> Vec<u8> {
    let scheme = if dark { 1 } else { 2 };
    format!("\x1b[?997;{scheme}n").into_bytes()
}

/// What is said to a program that asks whether the mode is known, and on.
pub(crate) fn mode_report(on: bool) -> Vec<u8> {
    let state = if on { 1 } else { 2 };
    format!("\x1b[?{MODE};{state}$y").into_bytes()
}

/// Where the reading is in a sequence.
#[derive(Debug, Default)]
enum At {
    #[default]
    Outside,
    /// After an escape.
    Escape,
    /// After `CSI`.
    Start,
    /// In the parameters of a private sequence, `CSI ?`.
    Parameters,
}

/// Follows the output of a program for what it says of the mode.
#[derive(Debug, Default)]
pub(crate) struct Listener {
    at: At,
    parameters: Vec<u8>,
    /// The program wants to be told.
    pub(crate) on: bool,
}

impl Listener {
    /// Reads what the program wrote, which can stop in the middle of a
    /// sequence. Returns how many times it asked which it is now.
    pub(crate) fn read(&mut self, mut bytes: &[u8]) -> usize {
        let mut asked = 0;
        loop {
            // Most output holds no sequence: go from one to the next.
            if matches!(self.at, At::Outside) {
                let Some(escape) = bytes.iter().position(|&byte| byte == 0x1b) else {
                    return asked;
                };
                bytes = &bytes[escape + 1..];
                self.at = At::Escape;
            }
            let Some((&byte, rest)) = bytes.split_first() else {
                return asked;
            };
            bytes = rest;
            self.at = match (&self.at, byte) {
                (_, 0x1b) => At::Escape,
                (At::Escape, b'[') => At::Start,
                // A full reset takes the mode away as it does the others.
                (At::Escape, b'c') => {
                    self.on = false;
                    At::Outside
                }
                (At::Start, b'?') => {
                    self.parameters.clear();
                    At::Parameters
                }
                (At::Parameters, b'0'..=b'9' | b';') if self.parameters.len() < LONGEST => {
                    self.parameters.push(byte);
                    At::Parameters
                }
                (At::Parameters, b'h') => {
                    self.on |= self.names(MODE);
                    At::Outside
                }
                (At::Parameters, b'l') => {
                    self.on &= !self.names(MODE);
                    At::Outside
                }
                (At::Parameters, b'n') => {
                    asked += usize::from(self.names(ASKED));
                    At::Outside
                }
                _ => At::Outside,
            };
        }
    }

    fn names(&self, number: u32) -> bool {
        self.parameters
            .split(|&byte| byte == b';')
            .filter_map(|parameter| std::str::from_utf8(parameter).ok()?.parse().ok())
            .any(|parameter: u32| parameter == number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_followed_wherever_the_output_is_cut() {
        let output = b"text\x1b[31m\x1b[?1004;2031hmore\x1b[?2004l";
        for cut in 0..=output.len() {
            let mut listener = Listener::default();
            assert_eq!(listener.read(&output[..cut]), 0);
            assert_eq!(listener.read(&output[cut..]), 0);
            assert!(listener.on, "cut at {cut}");
            listener.read(b"\x1b[?2031l");
            assert!(!listener.on);
        }
    }

    #[test]
    fn only_these_sequences_count() {
        let mut listener = Listener::default();
        for other in [
            &b"\x1b[2031h"[..],
            b"[?2031h",
            b"\x1b[?20310h",
            b"\x1b[?2031$p",
            b"\x1b[?2031\x1b[?1h",
            b"\x1b]0;\x1b\\?2031h",
        ] {
            assert_eq!(listener.read(other), 0);
            assert!(!listener.on, "{other:?}");
        }
        // Far too long to be meant.
        listener.read(b"\x1b[?");
        listener.read(&[b'1'; 500]);
        listener.read(b";2031h");
        assert!(!listener.on);

        listener.read(b"\x1b[?2031h");
        assert!(listener.on);
        listener.read(b"\x1bc");
        assert!(!listener.on);
    }

    #[test]
    fn a_question_is_counted() {
        let mut listener = Listener::default();
        assert_eq!(listener.read(b"\x1b[?996n\x1b[6n\x1b[?996n"), 2);
        assert!(!listener.on);
    }
}
