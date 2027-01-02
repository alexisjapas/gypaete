//! Which topics make a batch (ADR 0070): the most of them where no two
//! would change a same file.

use std::collections::BTreeSet;

/// How many sets are looked at before the best one so far is taken: what a
/// user ticks is a few dozen topics, and this is a moment.
const MOST_STEPS: usize = 200_000;

/// A topic, and the files it would change, or `None` when nobody can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Forecast {
    pub(crate) name: String,
    pub(crate) files: Option<Vec<String>>,
}

impl Forecast {
    /// The files that keep it apart from others.
    fn held(&self) -> impl Iterator<Item = &String> {
        let files = self.files.iter().flatten();
        files.filter(|file| counts(file))
    }

    /// Whether work that changed these files would conflict with it.
    pub(crate) fn is_held_by(&self, taken: &BTreeSet<String>) -> bool {
        self.held().any(|file| taken.contains(file))
    }

    pub(crate) fn shares_with(&self, other: &Self) -> bool {
        self.held()
            .any(|file| other.held().any(|theirs| theirs == file))
    }
}

/// Whether two topics that change this file are apart. Documentation is not:
/// its conflicts are small, and agents resolve them.
fn counts(file: &str) -> bool {
    !file.to_ascii_lowercase().ends_with(".md")
}

/// The topics of the next batch, in the order they were given: as many as can
/// go together, `most` at most, and of sets as large the one of those that
/// come first. `taken` is the files that work which is under way changed.
/// One whose files nobody can tell goes alone, once no other can go.
pub(crate) fn next(topics: &[Forecast], taken: &BTreeSet<String>, most: usize) -> Vec<String> {
    let known: Vec<(&str, BTreeSet<&str>)> = topics
        .iter()
        .filter_map(|topic| {
            let files = topic.files.as_ref()?.iter().map(String::as_str);
            let files: BTreeSet<&str> = files.filter(|file| counts(file)).collect();
            let is_free = files.iter().all(|file| !taken.contains(*file));
            is_free.then_some((topic.name.as_str(), files))
        })
        .collect();
    let mut search = Search {
        known: &known,
        most: most.max(1),
        best: Vec::new(),
        steps: 0,
    };
    search.go(0, &mut Vec::new());
    let best = search.best;
    if !best.is_empty() {
        return best.into_iter().map(|at| known[at].0.to_owned()).collect();
    }
    let unknown = topics.iter().find(|topic| topic.files.is_none());
    unknown
        .map(|topic| topic.name.clone())
        .into_iter()
        .collect()
}

struct Search<'a> {
    known: &'a [(&'a str, BTreeSet<&'a str>)],
    most: usize,
    best: Vec<usize>,
    steps: usize,
}

impl Search<'_> {
    /// Goes on from the topic `at`, with those that are `in_it` already. One
    /// is tried in the set before it is tried without, so that the first set
    /// of a size is that of the first topics.
    fn go(&mut self, at: usize, in_it: &mut Vec<usize>) {
        if in_it.len() > self.best.len() {
            self.best.clone_from(in_it);
        }
        self.steps += 1;
        let could_be = in_it.len() + (self.known.len() - at);
        if self.best.len() >= self.most || could_be <= self.best.len() || self.steps > MOST_STEPS {
            return;
        }
        let files = &self.known[at].1;
        if in_it
            .iter()
            .all(|one| self.known[*one].1.is_disjoint(files))
        {
            in_it.push(at);
            self.go(at + 1, in_it);
            in_it.pop();
        }
        self.go(at + 1, in_it);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(name: &str, files: &[&str]) -> Forecast {
        Forecast {
            name: name.to_owned(),
            files: Some(files.iter().map(|file| (*file).to_owned()).collect()),
        }
    }

    fn unknown(name: &str) -> Forecast {
        Forecast {
            name: name.to_owned(),
            files: None,
        }
    }

    fn batch(topics: &[Forecast], most: usize) -> Vec<String> {
        next(topics, &BTreeSet::new(), most)
    }

    #[test]
    fn the_most_go_that_share_no_file() {
        // The first one alone would keep both others out.
        let topics = [
            topic("wide", &["a.rs", "b.rs"]),
            topic("one", &["a.rs"]),
            topic("two", &["b.rs"]),
        ];
        assert_eq!(batch(&topics, 9), ["one", "two"]);
        // Of sets as large, that of the first ones.
        let topics = [topic("one", &["a.rs"]), topic("two", &["a.rs"])];
        assert_eq!(batch(&topics, 9), ["one"]);
    }

    #[test]
    fn there_are_no_more_than_the_user_wants() {
        let names: Vec<String> = (0..40).map(|at| format!("topic-{at:02}")).collect();
        let topics: Vec<Forecast> = names.iter().map(|name| topic(name, &[name])).collect();
        assert_eq!(batch(&topics, 9), names[..9]);
        assert_eq!(batch(&topics, 2), names[..2]);
        assert_eq!(batch(&topics, 0), names[..1]);
    }

    #[test]
    fn documentation_keeps_nothing_apart_and_what_is_under_way_does() {
        let topics = [
            topic("one", &["docs/guide.md", "a.rs"]),
            topic("two", &["docs/guide.MD", "b.rs"]),
            topic("words", &[]),
        ];
        assert_eq!(batch(&topics, 9), ["one", "two", "words"]);
        let taken = BTreeSet::from(["a.rs".to_owned(), "docs/guide.md".to_owned()]);
        assert_eq!(next(&topics, &taken, 9), ["two", "words"]);
    }

    #[test]
    fn what_cannot_be_foreseen_goes_alone_and_last() {
        let topics = [unknown("new"), topic("one", &["a.rs"]), unknown("other")];
        assert_eq!(batch(&topics, 9), ["one"]);
        assert_eq!(batch(&[unknown("new"), unknown("other")], 9), ["new"]);
        assert!(batch(&[], 9).is_empty());
        // What is under way has to end first.
        let taken = BTreeSet::from(["a.rs".to_owned()]);
        assert!(next(&topics[1..2], &taken, 9).is_empty());
    }

    #[test]
    fn many_topics_that_hold_one_another_take_a_moment() {
        // Each shares a file with the next three.
        let names: Vec<String> = (0..60).map(|at| format!("topic-{at:02}")).collect();
        let topics: Vec<Forecast> = (0..60_usize)
            .map(|at| {
                let files: Vec<String> = (at..at + 4).map(|file| format!("{file}.rs")).collect();
                Forecast {
                    name: names[at].clone(),
                    files: Some(files),
                }
            })
            .collect();
        assert_eq!(batch(&topics, 9).len(), 9);
        assert!(batch(&topics, 60).len() >= 12);
    }
}
