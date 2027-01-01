//! The versions of a project, as its tags name them.

use gypaete_git::Tag;

use super::shown::is_plain_version;

/// A version as a tag writes it: `v0.3.0`, `1.2`, `app-2.0.1-rc.1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Version {
    /// What is before the numbers.
    pub(super) prefix: String,
    pub(super) numbers: Vec<u64>,
    /// What is after them, with the sign that parts it from them.
    pub(super) suffix: String,
}

impl Version {
    /// `None` for a name that has nothing of a version, as `milestone-2`, and
    /// for one that nobody would type.
    pub(super) fn read(name: &str) -> Option<Self> {
        if !is_plain_version(name) {
            return None;
        }
        let start = name.find(|character: char| character.is_ascii_digit())?;
        let (prefix, rest) = name.split_at(start);
        // `v1` is one, `milestone-2` is not.
        let end = rest
            .find(|character: char| !(character.is_ascii_digit() || character == '.'))
            .unwrap_or(rest.len());
        let (numbers, suffix) = rest.split_at(end);
        let numbers: Vec<u64> = numbers
            .split('.')
            .map(|number| number.parse().ok())
            .collect::<Option<_>>()?;
        let is_one = match numbers.len() {
            1 => prefix.eq_ignore_ascii_case("v"),
            2..=4 => true,
            _ => false,
        };
        let is_apart = suffix.is_empty() || suffix.starts_with(['-', '+', '_', 'a', 'b', 'r']);
        (is_one && is_apart).then(|| Self {
            prefix: prefix.to_owned(),
            numbers,
            suffix: suffix.to_owned(),
        })
    }

    /// What sorts the versions of one form: one that has something after its
    /// numbers comes before the one that has not, as `-rc.1` does.
    fn rank(&self) -> (&[u64], bool) {
        (&self.numbers, self.suffix.is_empty())
    }

    pub(super) fn is_after(&self, other: &Self) -> bool {
        self.rank() > other.rank()
    }
}

/// The last version among the tags of a commit, which are given with the last
/// one made first: the highest of those that are written as that one is.
pub(super) fn last(tags: &[Tag]) -> Option<(&Tag, Version)> {
    let versions = tags
        .iter()
        .filter_map(|tag| Some((tag, Version::read(&tag.name)?)));
    let versions: Vec<(&Tag, Version)> = versions.collect();
    let prefix = versions.first()?.1.prefix.clone();
    versions
        .into_iter()
        .filter(|(_, version)| version.prefix == prefix)
        .max_by(|(_, a), (_, b)| a.rank().cmp(&b.rank()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_told_from_another_name() {
        for name in ["v0.3.0", "1.2", "app-2.0.1-rc.1", "v2", "2026.12.1"] {
            assert!(Version::read(name).is_some(), "{name}");
        }
        for name in [
            "milestone-2",
            "stable",
            "",
            "v",
            "1.2.x",
            "v1..2",
            "2027",
            "$(touch${IFS}x)1.0.0",
            "v\u{202e}1.0.0",
        ] {
            assert_eq!(Version::read(name), None, "{name}");
        }
        let read = Version::read("app-2.0.1-rc.1").expect("it is one");
        assert_eq!(
            (&*read.prefix, &*read.numbers, &*read.suffix),
            ("app-", &[2, 0, 1][..], "-rc.1")
        );
    }

    #[test]
    fn the_last_version_is_the_highest_and_not_the_last_by_name() {
        let tags = |names: &[&str]| -> Vec<Tag> {
            let tag = |name: &&str| Tag {
                name: (*name).to_owned(),
                made_at: 0,
            };
            names.iter().map(tag).collect()
        };
        let last_of = |names: &[&str]| {
            let tags = tags(names);
            last(&tags).map(|(tag, _)| tag.name.clone())
        };
        assert_eq!(
            last_of(&["v0.2.9", "v0.2.10", "v0.2.1"]).as_deref(),
            Some("v0.2.10")
        );
        // Those of another part of the project are not next to it.
        assert_eq!(
            last_of(&["site-0.1", "app-7.0", "site-0.2"]).as_deref(),
            Some("site-0.2")
        );
        assert_eq!(
            last_of(&["v1.0.0-rc.2", "v1.0.0"]).as_deref(),
            Some("v1.0.0")
        );
        assert_eq!(last_of(&["milestone-2"]), None);
    }
}
