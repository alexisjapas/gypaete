//! What a worktree is called when nobody named it.
//!
//! A worktree that is asked for without a branch gets a new branch, and
//! both are called by a word from here: short, easy to tell from the
//! others in a list, and valid as the name of a branch and of a directory.
//! Whoever asked can give the branch another name afterwards.

use std::time::{SystemTime, UNIX_EPOCH};

/// The words: what is met in the mountains where the bearded vulture
/// lives. Lowercase letters only.
const WORDS: &[&str] = &[
    "accentor",
    "alder",
    "arnica",
    "arolla",
    "avens",
    "bilberry",
    "birch",
    "boulder",
    "buzzard",
    "cairn",
    "campion",
    "chamois",
    "chough",
    "cirque",
    "clover",
    "crag",
    "crocus",
    "dipper",
    "edelweiss",
    "ermine",
    "falcon",
    "fescue",
    "finch",
    "gentian",
    "glacier",
    "goshawk",
    "grouse",
    "hare",
    "harrier",
    "heather",
    "ibex",
    "juniper",
    "kestrel",
    "larch",
    "lichen",
    "linnet",
    "lynx",
    "marmot",
    "merlin",
    "moraine",
    "moss",
    "nutcracker",
    "orchid",
    "osprey",
    "ouzel",
    "pika",
    "pine",
    "pipit",
    "primrose",
    "ptarmigan",
    "raven",
    "redstart",
    "rowan",
    "saxifrage",
    "scree",
    "sedge",
    "serac",
    "siskin",
    "snowfinch",
    "spruce",
    "stoat",
    "summit",
    "swift",
    "tarn",
    "thistle",
    "thyme",
    "torrent",
    "vole",
    "wagtail",
    "wallcreeper",
    "wheatear",
    "willow",
    "wren",
];

/// How many times the words are gone through before giving up: the first
/// time as they are, then with a number after them.
const ROUNDS: usize = 9;

/// Somewhere in the words, which is not the same from one call to the
/// next: two repositories do not get the same names in the same order.
pub(crate) fn somewhere() -> usize {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos() as usize)
}

/// The names to try, in order: every word once, from the one at `start`,
/// then every word followed by `-2`, and so on. No name comes twice.
pub(crate) fn candidates(start: usize) -> impl Iterator<Item = String> {
    (1..=ROUNDS).flat_map(move |round| {
        (0..WORDS.len()).map(move |step| {
            let word = WORDS[(start % WORDS.len() + step) % WORDS.len()];
            if round == 1 {
                word.to_owned()
            } else {
                format!("{word}-{round}")
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_words_can_name_a_branch_and_a_directory() {
        let mut seen = HashSet::new();
        for word in WORDS {
            assert!(
                !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase()),
                "{word}"
            );
            assert!(seen.insert(word), "{word} is there twice");
        }
    }

    #[test]
    fn every_name_is_tried_once_from_where_it_starts() {
        let from_larch = WORDS
            .iter()
            .position(|word| *word == "larch")
            .expect("a word of the list");
        let names: Vec<String> = candidates(from_larch).collect();
        assert_eq!(names.len(), WORDS.len() * ROUNDS);
        assert_eq!(names[0], "larch");
        // Around the end of the list, then again with a number.
        assert_eq!(names[WORDS.len() - 1], WORDS[from_larch - 1]);
        assert_eq!(names[WORDS.len()], "larch-2");
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());

        // Wherever it starts, it starts in the list.
        assert_eq!(
            candidates(from_larch + 3 * WORDS.len()).next().as_deref(),
            Some("larch")
        );
        assert!(candidates(usize::MAX).next().is_some());
    }
}
