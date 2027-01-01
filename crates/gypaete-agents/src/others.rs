//! What an agent is told of the others that are at work.

use std::fmt::Write as _;

use gypaete_proto::{SessionInfo, Status};

/// How much is said of what an agent does, in characters: enough to tell its
/// subject.
const ABOUT: usize = 160;

/// What an agent does and what it is about: what it calls its conversation,
/// and what it said last.
#[must_use]
pub fn agent_in_words(session: &SessionInfo) -> String {
    let mut words = match session.status {
        _ if session.stopped => "its agent is stopped, the user can start it again",
        Status::Working => "its agent is at work",
        Status::Waiting => "its agent waits for the user",
        Status::Idle | Status::Done | Status::None => "its agent is at rest",
    }
    .to_owned();
    // The mark an agent puts before its title says nothing here.
    let title = session
        .title
        .trim_start_matches(|character: char| !character.is_alphanumeric());
    for (what, said) in [
        ("called", session.name.as_str()),
        ("on", title),
        ("said last", session.status_detail.as_str()),
    ] {
        if !said.is_empty() {
            let _ = write!(words, ", {what} {:?}", shorten(said, ABOUT));
        }
    }
    words
}

/// Cuts a text to `length` characters, ending it with an ellipsis, and
/// leaves out what would break a line.
#[must_use]
pub fn shorten(text: &str, length: usize) -> String {
    let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
    if text.chars().count() <= length {
        return text;
    }
    let mut short: String = text.chars().take(length.saturating_sub(1)).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_long_is_cut_and_stays_on_its_line() {
        assert_eq!(shorten("short", 8), "short");
        assert_eq!(shorten("exactly8", 8), "exactly8");
        assert_eq!(shorten("more than eight", 8), "more th…");
        assert_eq!(shorten("two\nlines\x1b[31m", 20), "twolines[31m");
    }
}
