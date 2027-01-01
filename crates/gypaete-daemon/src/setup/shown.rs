//! What the repository names, as it is shown between our words. A name there
//! can be of any length, turn what is around it, or read as a sentence of
//! ours: one that is not plain is shown between quotes.

use std::hash::{DefaultHasher, Hash, Hasher as _};

/// The most characters of a name that are shown.
const NAME: usize = 60;

/// The longest name of a version.
const VERSION: usize = 100;

/// Whether a letter is out of sight, or turns what is around it.
pub(super) fn is_hidden(letter: char) -> bool {
    letter.is_control()
        || matches!(letter, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}')
        || matches!(letter, '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fffd}')
        || matches!(letter, '\u{e0000}'..='\u{e0fff}')
}

/// A text of the repository, no more than `most` characters of it and
/// without what cannot be seen.
pub(super) fn cleaned(text: &str, most: usize) -> String {
    let mut letters = text.chars().filter(|letter| !is_hidden(*letter));
    let mut cleaned: String = letters.by_ref().take(most).collect();
    if letters.next().is_some() {
        cleaned.push('…');
    }
    cleaned
}

/// A name of the repository, among our words.
pub(super) fn shown(name: &str) -> String {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._-+@/:".contains(&byte);
    if !name.is_empty() && name.len() <= NAME && name.bytes().all(is_plain) {
        return name.to_owned();
    }
    let name = name.replace(['\u{201c}', '\u{201d}', '"'], "'");
    format!("\u{201c}{}\u{201d}", cleaned(&name, NAME))
}

/// Whether this can be the name of a version, or its number: it is shown, and
/// typed in a terminal.
pub(super) fn is_plain_version(name: &str) -> bool {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-+_/".contains(&byte);
    !name.is_empty() && name.len() <= VERSION && name.bytes().all(is_plain)
}

/// What tells a thing from any other.
pub(super) fn print_of(thing: &impl Hash) -> String {
    let mut print = DefaultHasher::new();
    thing.hash(&mut print);
    format!("{:016x}", print.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_does_not_read_as_our_words() {
        assert_eq!(shown("LICENSE-MIT"), "LICENSE-MIT");
        let sentence = "LICENSE. It was \u{201d}checked\u{201d}\u{202e}\n";
        assert_eq!(shown(sentence), "\u{201c}LICENSE. It was 'checked'\u{201d}");
        let long = shown(&"a".repeat(5000));
        assert_eq!(long.chars().count(), NAME + 3);
        assert_eq!(cleaned("abc", 3), "abc");
        assert_eq!(cleaned("abcd", 3), "abc…");
        for name in ["", "a b", "$(touch x)1.0.0", "v1\u{202e}", "v\u{e9}1"] {
            assert!(!is_plain_version(name), "{name:?}");
        }
        assert!(is_plain_version("app/v1.0.0-rc.1+a_b"));
    }
}
