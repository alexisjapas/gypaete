//! The code that a phone reads with its camera (ADR 0070).

use qrcodegen::{QrCode as Drawn, QrCodeEcc};

/// A text as squares, dark or light.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrCode {
    side: usize,
    /// Row after row.
    dark: Vec<bool>,
}

impl QrCode {
    /// How many light squares a reader needs around it.
    pub const MARGIN: usize = 4;

    /// `None` for a text that is too long for one.
    pub fn of(text: &str) -> Option<Self> {
        // It is read from a screen: nothing of it is dirty or torn, and
        // fewer squares are larger.
        let drawn = Drawn::encode_text(text, QrCodeEcc::Low).ok()?;
        let side = drawn.size();
        let dark = (0..side)
            .flat_map(|y| (0..side).map(move |x| (x, y)))
            .map(|(x, y)| drawn.get_module(x, y))
            .collect();
        Some(Self {
            side: usize::try_from(side).ok()?,
            dark,
        })
    }

    /// How many squares it has on each side, without its margin.
    pub fn side(&self) -> usize {
        self.side
    }

    /// Whether a square is dark; those outside of it are not.
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.side && y < self.side && self.dark[y * self.side + x]
    }

    /// The code for a terminal, with its margin: two squares in each
    /// character, black on white whatever the colors of the terminal.
    pub fn in_a_terminal(&self) -> String {
        let all = self.side + 2 * Self::MARGIN;
        let is_dark = |x: usize, y: usize| {
            let (x, y) = (x.checked_sub(Self::MARGIN), y.checked_sub(Self::MARGIN));
            matches!((x, y), (Some(x), Some(y)) if self.is_dark(x, y))
        };
        let mut lines = String::new();
        for y in (0..all).step_by(2) {
            lines.push_str("\x1b[30;107m");
            for x in 0..all {
                lines.push(match (is_dark(x, y), is_dark(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                });
            }
            lines.push_str("\x1b[0m\n");
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_has_its_three_corners_and_a_margin_in_a_terminal() {
        let code = QrCode::of("gypaete-pair:abc").expect("short enough");
        let last = code.side() - 1;
        for (x, y) in [(0, 0), (last, 0), (0, last)] {
            assert!(code.is_dark(x, y), "{x} {y}");
        }
        assert!(!code.is_dark(code.side(), 0));
        let drawn = code.in_a_terminal();
        let all = code.side() + 2 * QrCode::MARGIN;
        assert_eq!(drawn.lines().count(), all.div_ceil(2));
        let first = drawn.lines().next().expect("a line");
        assert!(!first.contains(['█', '▀', '▄']), "{first}");
        assert!(QrCode::of(&"x".repeat(4000)).is_none());
    }
}
