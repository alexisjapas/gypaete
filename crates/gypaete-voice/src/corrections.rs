//! What is often heard wrong, learned from what the user corrects before they
//! send it: "or tri" is then written "worktree". Pairs of words are kept, and
//! nothing of the voice nor of the sentences they were in.
//!
//! Only words of code are learned. A list that learned everything put other
//! sentences wrong when it was measured: "mais" had become "mets" in one. And
//! only what sounds alike: who writes "push" for "commit" changed their mind.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::measure::distance;
use crate::store::write_private;

/// The most words on a side of a pair: more is another sentence.
const LONGEST: usize = 3;
/// How many pairs are kept, the last ones learned.
const MOST: usize = 500;

/// Words that are in every sentence: what is made of these alone is not
/// learned as heard wrong.
const COMMON: &str = "a à ai as au aux avec c ce ces ça d dans de des du en es est et eux il ils \
                      j je l la le les leur lui m ma mais me mes moi mon n ne nous on ont ou où \
                      par pas pour qu que qui s sa se ses si son sont sur t ta te tes toi ton tu \
                      un une vous y i you he she it we they the an and or of to in on at is are \
                      cet cette ceux tout tous fait fais \
                      be for with this that not no my your do does did has have was were";

/// What was written wrong, in small letters, and what was said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pair {
    pub(crate) wrong: String,
    pub(crate) right: String,
}

/// The pairs of this computer, in a file that its user reads and deletes as
/// they like: a pair a line, with a tab in between.
#[derive(Clone, Debug)]
pub(crate) struct Corrections {
    file: PathBuf,
}

impl Corrections {
    pub(crate) fn new(voice: &Path) -> Self {
        Self {
            file: voice.join("corrections"),
        }
    }

    pub(crate) fn all(&self) -> Vec<Pair> {
        let text = fs::read_to_string(&self.file).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let (wrong, right) = line.split_once('\t')?;
                Some(Pair {
                    wrong: wrong.to_owned(),
                    right: right.to_owned(),
                })
            })
            .collect()
    }

    fn keep(&self, pairs: &[Pair]) -> io::Result<()> {
        if let Some(directory) = self.file.parent() {
            fs::create_dir_all(directory)?;
        }
        let pairs = &pairs[pairs.len().saturating_sub(MOST)..];
        let text: String = pairs
            .iter()
            .map(|pair| format!("{}\t{}\n", pair.wrong, pair.right))
            .collect();
        // In one step: who reads it meanwhile reads all of it.
        let new = self.file.with_extension("new");
        write_private(&new, text.as_bytes())?;
        fs::rename(new, &self.file)
    }

    /// Learns from what was written and what the user made of it. Gives what
    /// is new. A correction that the user takes back is forgotten.
    pub(crate) fn learn(
        &self,
        wrote: &str,
        sent: &str,
        code: &BTreeSet<String>,
    ) -> io::Result<Vec<Pair>> {
        let mut pairs = self.all();
        let before = pairs.clone();
        let mut new = Vec::new();
        for (wrong, right) in changes(wrote, sent) {
            let taken_back =
                |pair: &Pair| small(&pair.right) == small(&wrong) && pair.wrong == small(&right);
            if pairs.iter().any(taken_back) {
                pairs.retain(|pair| !taken_back(pair));
                continue;
            }
            let pair = Pair {
                wrong: small(&wrong),
                right,
            };
            let misheard = !is_common(&pair.wrong)
                && !is_code(&wrong, code)
                && is_code(&pair.right, code)
                && is_like(&pair.wrong, &pair.right);
            if misheard && !pairs.contains(&pair) {
                pairs.retain(|known| known.wrong != pair.wrong);
                pairs.push(pair.clone());
                new.push(pair);
            }
        }
        if pairs != before {
            self.keep(&pairs)?;
        }
        Ok(new)
    }

    /// Forgets the pair of what was written wrong. `false` when there is none.
    pub(crate) fn forget(&self, wrong: &str) -> io::Result<bool> {
        let mut pairs = self.all();
        let before = pairs.len();
        pairs.retain(|pair| pair.wrong != small(wrong));
        if pairs.len() == before {
            return Ok(false);
        }
        self.keep(&pairs)?;
        Ok(true)
    }

    pub(crate) fn forget_all(&self) -> io::Result<()> {
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Puts right what is known to be heard wrong, and leaves the rest as it is,
/// down to its spaces.
pub(crate) fn put_right(text: &str, pairs: &[Pair]) -> String {
    let places = places(text);
    let mut written = String::new();
    let (mut at, mut done) = (0, 0);
    while at < places.len() {
        let known = (1..=LONGEST.min(places.len() - at))
            .rev()
            .find_map(|count| {
                let range = places[at].start..places[at + count - 1].end;
                let heard = small(&text[range.clone()]);
                // The last that was learned.
                let pair = pairs.iter().rev().find(|pair| pair.wrong == heard)?;
                Some((count, range, pair))
            });
        let Some((count, range, pair)) = known else {
            at += 1;
            continue;
        };
        written.push_str(&text[done..range.start]);
        written.push_str(&pair.right);
        (at, done) = (at + count, range.end);
    }
    written.push_str(&text[done..]);
    written
}

/// The words of code that can be learned: those to expect, and the names of
/// the directories of a project, which are those of its parts.
pub(crate) fn words_of_code(words: &[String], project: Option<&Path>) -> BTreeSet<String> {
    let mut code: BTreeSet<String> = words.iter().flat_map(|word| split(word)).collect();
    let Some(project) = project else {
        return code;
    };
    let directories = |of: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(of).into_iter().flatten().flatten();
        entries
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .map(|entry| entry.path())
            .collect()
    };
    let first = directories(project);
    let second: Vec<PathBuf> = first.iter().flat_map(|first| directories(first)).collect();
    let named = [project.to_owned()];
    for directory in named.iter().chain(&first).chain(&second) {
        if let Some(name) = directory.file_name() {
            code.extend(split(&name.to_string_lossy()));
        }
    }
    code
}

/// Whether all of it is code: words that are known to be, or that look like
/// it, as `snake_case`, `camelCase`, `API` and `utf8` do.
fn is_code(text: &str, code: &BTreeSet<String>) -> bool {
    let looks = |word: &str| {
        let capitals = word.chars().filter(|c| c.is_uppercase()).count();
        let inside = word.chars().skip(1).any(char::is_uppercase);
        capitals > 1 || inside || word.contains('_') || word.chars().any(|c| c.is_ascii_digit())
    };
    let places = places(text);
    !places.is_empty()
        && places.iter().all(|place| {
            let word = &text[place.clone()];
            looks(word) || code.contains(&word.to_lowercase())
        })
}

/// Whether one can be heard for the other, by their letters: at least half of
/// them are the same, in the same order. Of 36 that models had heard wrong, 30
/// were, as "or tri" for "worktree"; of 28 words one could have changed for
/// another, 5 were.
fn is_like(wrong: &str, right: &str) -> bool {
    let letters = |text: &str| -> Vec<char> {
        let letters = text.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).map(plain).collect()
    };
    let (wrong, right) = (letters(wrong), letters(right));
    distance(&wrong, &right) * 2 <= wrong.len().max(right.len())
}

/// A letter without its accent.
fn plain(letter: char) -> char {
    match letter {
        'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' => 'i',
        'ô' | 'ö' => 'o',
        'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        other => other,
    }
}

fn is_common(words: &str) -> bool {
    words
        .split(' ')
        .all(|word| COMMON.split_whitespace().any(|common| common == word))
}

/// Where the words of a text are. An underscore is in a word.
fn places(text: &str) -> Vec<Range<usize>> {
    let mut places = Vec::new();
    let mut start = None;
    for (at, character) in text.char_indices() {
        let in_a_word = character.is_alphanumeric() || character == '_';
        match (in_a_word, start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                places.push(from..at);
                start = None;
            }
            _ => {}
        }
    }
    places.extend(start.map(|from| from..text.len()));
    places
}

fn split(text: &str) -> Vec<String> {
    let places = places(text).into_iter();
    places.map(|place| text[place].to_lowercase()).collect()
}

/// Words as they are compared: in small letters, with a space in between.
fn small(text: &str) -> String {
    split(text).join(" ")
}

/// What was replaced in a text by what, as it is in each: a few words by a
/// few others. What was only added or taken out is not there.
fn changes(before: &str, after: &str) -> Vec<(String, String)> {
    let (at_before, at_after) = (places(before), places(after));
    let (old, new) = (split(before), split(after));
    // How many words the ends of both have in common, from each place on.
    let mut common = vec![vec![0_usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i][j] = if old[i] == new[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut changes = Vec::new();
    let (mut i, mut j) = (0, 0);
    let (mut from_i, mut from_j) = (0, 0);
    let mut change = |old: Range<usize>, new: Range<usize>| {
        if (1..=LONGEST).contains(&old.len()) && (1..=LONGEST).contains(&new.len()) {
            let old = at_before[old.start].start..at_before[old.end - 1].end;
            let new = at_after[new.start].start..at_after[new.end - 1].end;
            changes.push((before[old].to_owned(), after[new].to_owned()));
        }
    };
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            change(from_i..i, from_j..j);
            (i, j) = (i + 1, j + 1);
            (from_i, from_j) = (i, j);
        } else if common[i + 1][j] >= common[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    change(from_i..old.len(), from_j..new.len());
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corrections(test: &str) -> Corrections {
        let directory =
            std::env::temp_dir().join(format!("gypaete-voice-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        Corrections::new(&directory)
    }

    fn clean(corrections: &Corrections) {
        let _ = corrections.file.parent().map(fs::remove_dir_all);
    }

    fn code() -> BTreeSet<String> {
        let words = ["worktree", "main", "commit", "Claude Code", "pull request"];
        words_of_code(&words.map(str::to_owned), None)
    }

    fn pair(wrong: &str, right: &str) -> Pair {
        Pair {
            wrong: wrong.to_owned(),
            right: right.to_owned(),
        }
    }

    #[test]
    fn a_word_of_code_that_was_corrected_is_written_right_the_next_time() {
        let known = corrections("learn");
        let learned = known.learn(
            "Crée un or tri, et merge la branche mine.",
            "Crée un worktree, et merge la branche main.",
            &code(),
        );
        let pairs = vec![pair("or tri", "worktree"), pair("mine", "main")];
        assert_eq!(learned.expect("kept"), pairs);
        assert_eq!(known.all(), pairs);
        assert_eq!(
            put_right("Un  Or-tri (ou deux), dans mine ?", &known.all()),
            "Un  worktree (ou deux), dans main ?"
        );
        assert_eq!(
            put_right("or trier, minerai", &known.all()),
            "or trier, minerai"
        );

        // The same again is nothing new, and another one takes its place.
        let again = known.learn("or tri", "worktree", &code()).expect("kept");
        assert!(again.is_empty());
        known.learn("or tri", "WorkTree", &code()).expect("kept");
        assert_eq!(known.all().len(), 2);
        assert_eq!(put_right("or tri", &known.all()), "WorkTree");

        // It is of its user only, and is forgotten as they like.
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&known.file).expect("there").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
        assert!(known.forget("Or tri").expect("forgotten"));
        assert!(!known.forget("or tri").expect("nothing to forget"));
        known.forget_all().expect("forgotten");
        known.forget_all().expect("nothing to forget");
        assert!(known.all().is_empty());
        clean(&known);
    }

    #[test]
    fn what_is_not_code_is_not_learned() {
        let known = corrections("not-code");
        for (wrote, sent) in [
            // The French that was put right.
            ("mais le prompt là", "mets le prompt là"),
            ("et fait plus simple", "et fais plus simple"),
            // Words that are in every sentence.
            ("le lien et la", "le lien commit la"),
            // Another sentence, and what was only added or taken out.
            ("un deux trois quatre", "commit main worktree"),
            ("fais un commit", "fais un commit sur main"),
            ("fais un commit sur main", "fais un commit"),
            ("", "commit"),
        ] {
            let learned = known.learn(wrote, sent, &code()).expect("nothing to keep");
            assert_eq!(learned, [], "{wrote} -> {sent}");
        }
        assert!(!known.file.exists());
        clean(&known);
    }

    #[test]
    fn a_change_of_mind_is_not_learned() {
        let known = corrections("mind");
        let words = [
            "commit", "push", "pull", "merge", "rebase", "worktree", "crate",
        ];
        let code = words_of_code(&words.map(str::to_owned), None);
        for (wrote, sent) in [
            // One word of code for another, those that sound alike too.
            ("fais un commit", "fais un push"),
            ("fais un push", "fais un pull"),
            ("merge la branche", "rebase la branche"),
            // A word that is heard as nothing of the sort.
            ("lance le test", "lance le commit"),
            ("ouvre la branche", "ouvre la worktree"),
            ("Oui, vas-y", "commit"),
        ] {
            let learned = known.learn(wrote, sent, &code).expect("nothing to keep");
            assert_eq!(learned, [], "{wrote} -> {sent}");
        }
        for (wrong, right) in [
            ("hors-tri", "worktree"),
            ("poule", "pull"),
            ("commis", "commit"),
            ("ribais", "rebase"),
            ("crête", "crate"),
        ] {
            let learned = known.learn(wrong, right, &code).expect("kept");
            assert_eq!(learned.len(), 1, "{wrong} -> {right}");
        }
        clean(&known);
    }

    #[test]
    fn a_correction_that_is_taken_back_is_forgotten() {
        let known = corrections("back");
        known.learn("la mine", "la main", &code()).expect("kept");
        let back = known.learn("Une bonne main d'or", "Une bonne mine d'or", &code());
        assert_eq!(back.expect("kept"), []);
        assert!(known.all().is_empty());
        clean(&known);
    }

    #[test]
    fn code_is_told_by_its_look_and_by_the_names_of_the_project() {
        for (text, is) in [
            ("la_crate", true),
            ("TextBox", true),
            ("API", true),
            ("utf8", true),
            ("pull request", true),
            ("Bonjour", false),
            ("une API", false),
            ("", false),
        ] {
            assert_eq!(is_code(text, &code()), is, "{text}");
        }
        let project = std::env::temp_dir().join(format!("teemlab-{}", std::process::id()));
        fs::create_dir_all(project.join("crates/arena-host/deeper")).expect("create");
        fs::create_dir_all(project.join(".hidden")).expect("create");
        let names = words_of_code(&[], Some(&project));
        for (name, is) in [
            ("teemlab", true),
            ("arena", true),
            ("deeper", false),
            ("hidden", false),
        ] {
            assert_eq!(names.contains(name), is, "{name}");
        }
        let _ = fs::remove_dir_all(project);
    }
}
