//! Whether the line an agent takes its requests on is there and empty, as
//! its terminal shows it (ADR 0033).
//!
//! What an agent does is told by its hooks, and never read on its screen.
//! This is the one thing no hook tells: that the user began to type a
//! request, or opened a dialog, which a message written to the terminal
//! would end up in. It is read to hold a message back, so an agent that
//! draws its line in another way one day is written nothing, rather than
//! written to at the wrong moment.

use gypaete_term::{Cell, Rgb, Snapshot};

/// What Claude Code draws before what is typed, and above and below it.
const MARK: char = '❯';
const RULE: char = '─';

/// How far apart the channels of a color can be between those of the text
/// and of the background, for it to be the same color, dimmed.
const SAME_HUE: f32 = 0.1;

/// Whether Claude Code shows its line, with nothing typed on it.
///
/// Observed with Claude Code 2.1.347: the line is `❯` and what is typed,
/// between two rules, with the cursor in it. An empty one can show a
/// suggestion, which is dimmed. Its dialogs, its menus and the transcript
/// hide the cursor, or the line.
pub(crate) fn claude_shows_an_empty_one(screen: &Snapshot) -> bool {
    let Some(cursor) = screen.cursor.filter(|cursor| cursor.col == 2) else {
        return false;
    };
    let is_rule = |row: u16| screen.row(row).first().is_some_and(|cell| cell.ch == RULE);
    let [mark, space, typed @ ..] = screen.row(cursor.row) else {
        return false;
    };
    let is_not_typed = |cells: &[Cell]| {
        cells
            .iter()
            .all(|cell| is_blank(cell) || is_dimmed(cell.fg, mark.fg, screen.background))
    };
    // A suggestion can be longer than the line. A row with nothing on it is
    // one that was typed.
    let Some(end) = (cursor.row + 1..screen.size.rows).find(|row| is_rule(*row)) else {
        return false;
    };
    mark.ch == MARK
        && is_blank(space)
        && cursor.row.checked_sub(1).is_some_and(is_rule)
        && is_not_typed(typed)
        && (cursor.row + 1..end)
            .map(|row| screen.row(row))
            .all(|cells| is_not_typed(cells) && !cells.iter().all(is_blank))
}

fn is_blank(cell: &Cell) -> bool {
    cell.ch.is_whitespace() || cell.ch == '\0'
}

/// Whether a color is that of the text, between it and the background.
fn is_dimmed(color: Rgb, text: Rgb, background: Rgb) -> bool {
    let channels = [
        (color.r, text.r, background.r),
        (color.g, text.g, background.g),
        (color.b, text.b, background.b),
    ];
    let shares = channels.map(|(color, text, background)| {
        (f32::from(color) - f32::from(background)) / (f32::from(text) - f32::from(background))
    });
    let least = shares.into_iter().fold(f32::INFINITY, f32::min);
    let most = shares.into_iter().fold(f32::NEG_INFINITY, f32::max);
    // Where the text has the color of the background nothing can be told,
    // and none of this holds.
    least > 0. && most < 0.95 && most - least < SAME_HUE
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig, GridSize};

    use super::*;

    const LINE: &str = "────────────────────";

    /// What a terminal shows once it was sent this, and whether an empty
    /// line is seen there.
    fn is_empty(sent: &str) -> bool {
        let mut emulator = Emulator::new(GridSize::new(20, 6), EmulatorConfig::default());
        emulator.advance(sent.as_bytes());
        let mut screen = Snapshot::default();
        emulator.snapshot(&mut screen);
        claude_shows_an_empty_one(&screen)
    }

    /// The line of Claude Code with this in it, and the cursor in `column`,
    /// counted from one.
    fn typed(text: &str, column: u16) -> String {
        format!("● Done.\r\n{LINE}\r\n❯\u{a0}{text}\r\n{LINE}\r\n  auto mode\x1b[3;{column}H")
    }

    #[test]
    fn a_line_with_nothing_or_a_suggestion_is_empty() {
        assert!(is_empty(&typed("", 3)));
        assert!(is_empty(&typed("\x1b[2mTry \"fix it\"\x1b[m", 3)));
        let long = format!(
            "{LINE}\r\n❯\u{a0}\x1b[2msplit the parser\r\n  in two\x1b[m\r\n{LINE}\x1b[2;3H"
        );
        assert!(is_empty(&long));
    }

    #[test]
    fn a_line_with_something_typed_is_not() {
        assert!(!is_empty(&typed("abc", 6)));
        // With the cursor back at its start, and in the color of a command.
        assert!(!is_empty(&typed("abc", 3)));
        assert!(!is_empty(&typed("\x1b[38;2;177;185;249m/model\x1b[m", 3)));
        // On several lines, of which the first is empty.
        let two = format!("{LINE}\r\n❯\u{a0}\r\n  abc\r\n{LINE}\x1b[2;3H");
        assert!(!is_empty(&two));
        assert!(!is_empty(&two.replace("abc", "")));
        // For the shell.
        assert!(!is_empty(&typed("", 3).replace('❯', "!")));
    }

    #[test]
    fn a_dialog_is_not_a_line() {
        assert!(!is_empty(""));
        assert!(!is_empty(&format!("{}\x1b[?25l", typed("", 3))));
        assert!(!is_empty("Trust it?\r\n\r\n❯ No, exit\r\n  Yes\x1b[3;3H"));
    }
}
