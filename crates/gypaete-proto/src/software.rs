//! How a program of Gypaete names itself to another one and to the user: its
//! name, the version of Gypaete and the commit it was built from, as in
//! `gypaete 0.3.0 (09946d5)`. A handshake carries it, and what is read of it
//! here tells which of two computers is behind.
//!
//! What the numbers promise is in CONTRIBUTING.md: while the major number is
//! 0, two versions with the same minor number work together, less what is new
//! in the later one, and two that differ by it may not.
//!
//! It tells nothing of the build that [`crate::local::build_of`] compares
//! (ADR 0019): two builds can have the same version, and the same commit, and
//! one build can be packaged at two commits.

use std::cmp::Ordering;
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

/// What is said for the commit where it is not known.
const UNKNOWN: &str = "unknown";

/// Where a package says which commit it was built from, from the directory
/// above that of its programs. It is written beside them and not in them, so
/// that a commit does not have them all compiled again.
const COMMIT_FILE: &str = "share/gypaete/commit";

static COMMIT: OnceLock<String> = OnceLock::new();

/// Says which commit the running program was built from, as cargo knew it
/// when it built it: for its `main` to call before anything else, with what
/// its build script found. Without one, what the package it is installed
/// from says, when it is asked.
pub fn built_from(commit: Option<&str>) {
    if let Some(commit) = commit.filter(|commit| is_commit(commit)) {
        let _ = COMMIT.set(commit.to_owned());
    }
}

/// The commit the running program was built from, shortened, or `unknown`.
pub fn commit() -> &'static str {
    COMMIT.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|program| commit_beside(&program))
            .unwrap_or_else(|| UNKNOWN.to_owned())
    })
}

fn commit_beside(program: &Path) -> Option<String> {
    let installed = program.parent()?.parent()?;
    let said = std::fs::read_to_string(installed.join(COMMIT_FILE)).ok()?;
    Some(said.trim().to_owned()).filter(|commit| is_commit(commit))
}

fn is_commit(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// How the program called `program` names itself.
pub fn named(program: &str) -> String {
    format!("{program} {} ({})", Version::HERE, commit())
}

/// A version of Gypaete.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    /// That of the running program.
    pub const HERE: Self = Self {
        major: number(env!("CARGO_PKG_VERSION_MAJOR")),
        minor: number(env!("CARGO_PKG_VERSION_MINOR")),
        patch: number(env!("CARGO_PKG_VERSION_PATCH")),
    };

    /// Whether programs of the two versions are meant to work together.
    pub fn works_with(self, other: Self) -> bool {
        (self.major, self.minor) == (other.major, other.minor)
    }

    fn parse(text: &str) -> Option<Self> {
        let mut numbers = text.split('.').map(|number| number.parse().ok());
        let version = Self {
            major: numbers.next()??,
            minor: numbers.next()??,
            patch: numbers.next()??,
        };
        numbers.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

const fn number(text: &str) -> u32 {
    match u32::from_str_radix(text, 10) {
        Ok(number) => number,
        Err(_) => panic!("a number of the version is not one"),
    }
}

/// What a program at the other end of a connection said it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// `None` when it does not say it, or does not know it.
    pub commit: Option<String>,
}

impl Release {
    /// What `software` says, for the user: its version and commit, or as much
    /// of what it calls itself as can be shown.
    pub fn in_words(software: &str) -> String {
        Self::of(software).map_or_else(|| printable(software), |release| release.to_string())
    }

    /// Reads what [`named`] writes, by this version or another one. `None`
    /// for a program that names itself otherwise.
    pub fn of(software: &str) -> Option<Self> {
        let mut words = software.split_whitespace().skip(1);
        let version = Version::parse(words.next()?)?;
        let commit = words
            .next()
            .and_then(|word| word.strip_prefix('(')?.strip_suffix(')'))
            .filter(|commit| is_commit(commit))
            .map(str::to_owned);
        Some(Self { version, commit })
    }

    /// That of the running program.
    pub fn here() -> Self {
        Self {
            version: Version::HERE,
            commit: Some(commit())
                .filter(|commit| is_commit(commit))
                .map(str::to_owned),
        }
    }

    /// Whether the two are of one commit, `None` when one does not say its
    /// own. One can be shortened more than the other.
    fn same_commit(&self, other: &Self) -> Option<bool> {
        let (one, other) = (self.commit.as_ref()?, other.commit.as_ref()?);
        Some(one.starts_with(other.as_str()) || other.starts_with(one.as_str()))
    }

    /// What to update when a computer with this version does not know what
    /// this one, which has `here`, asks of it. With the same number it is the
    /// one that is asked: between two commits, requests are only added.
    pub fn what_to_update(&self, here: Version) -> &'static str {
        if self.version > here {
            "update this computer"
        } else {
            "update it there"
        }
    }

    /// What to say to the user when another computer has this version and
    /// this one has `here`: which one is behind, whether the two work
    /// together all the same, and what to update. With the same version, only
    /// that the commits differ. `None` when there is nothing to say.
    pub fn beside(&self, release: &Self) -> Option<String> {
        let (there, here) = (self.version, release.version);
        let works = there.works_with(here);
        match there.cmp(&here) {
            Ordering::Equal => (self.same_commit(release) == Some(false))
                .then(|| "the same version as this computer, from another commit".to_owned()),
            Ordering::Less if works => Some(format!(
                "behind this computer, which has {here}: it works, less what is new"
            )),
            Ordering::Less => Some(format!(
                "behind this computer, which has {here}: update it, the two may not \
                 understand each other"
            )),
            Ordering::Greater if works => Some(format!(
                "ahead of this computer, which has {here}: it works, less what is new there"
            )),
            Ordering::Greater => Some(format!(
                "ahead of this computer, which has {here}: update this one, the two may not \
                 understand each other"
            )),
        }
    }
}

/// How much is shown of what another program says of itself.
const SHOWN: usize = 200;

/// Something the other end of a connection said, as it can be shown in a
/// terminal: nothing that one would take for a command, and not too long.
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(SHOWN)
        .collect()
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.version)?;
        match &self.commit {
            Some(commit) => write!(f, " ({commit})"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    #[test]
    fn a_program_is_read_as_it_names_itself() {
        let release = Release::of("gypaete 0.3.1 (09946d5)").expect("a release");
        assert_eq!(release.version, version("0.3.1"));
        assert_eq!(release.commit.as_deref(), Some("09946d5"));
        assert_eq!(release.to_string(), "0.3.1 (09946d5)");

        // Built where there was no git, and before the commit was said.
        for software in ["gypaete 0.3.1 (unknown)", "gypaete-desktop 0.3.1"] {
            let release = Release::of(software).expect("a release");
            assert_eq!(release.commit, None);
            assert_eq!(release.to_string(), "0.3.1");
        }
        for software in [
            "",
            "gypaete",
            "test client",
            "gypaete 1.2",
            "gypaete 1.2.3.4",
        ] {
            assert_eq!(Release::of(software), None, "{software:?}");
        }
        let own = Release::of(&named("gypaete")).expect("its own name");
        assert_eq!(own, Release::here());
    }

    #[test]
    fn the_minor_number_says_whether_two_versions_work_together() {
        let said = |there: &str, here: &str| {
            let release = |text| Release {
                version: version(text),
                commit: None,
            };
            release(there).beside(&release(here))
        };
        assert_eq!(said("0.3.1", "0.3.1"), None);
        let is = |said: Option<String>, start: &str, works: bool| {
            let said = said.expect("something is said");
            assert!(said.starts_with(start), "{said}");
            assert_eq!(said.contains("it works"), works, "{said}");
        };
        is(said("0.3.1", "0.3.2"), "behind this computer", true);
        is(said("0.0.0", "0.3.0"), "behind this computer", false);
        is(said("0.3.10", "0.3.9"), "ahead of this computer", true);
        is(said("0.4.0", "0.3.9"), "ahead of this computer", false);
    }

    #[test]
    fn two_commits_of_one_version_are_told_apart_when_both_are_known() {
        let said = |there: &str, here: &str| {
            let release =
                |commit| Release::of(&format!("gypaete 0.3.0 ({commit})")).expect("a release");
            release(there).beside(&release(here))
        };
        assert_eq!(said("09946d5", "09946d5"), None);
        assert_eq!(said("09946d5", "09946d5a1"), None);
        assert_eq!(said("unknown", "09946d5"), None);
        assert_eq!(said("09946d5", "unknown"), None);
        let other = said("1a2b3c4", "09946d5").expect("something is said");
        assert!(other.contains("the same version"), "{other}");
        assert!(!other.contains("update"), "{other}");
    }

    #[test]
    fn the_one_that_is_behind_is_the_one_to_update() {
        let update = |there: &str| {
            let release = Release::of(&format!("gypaete {there}")).expect("a release");
            release.what_to_update(version("0.3.1"))
        };
        assert_eq!(update("0.3.0"), "update it there");
        assert_eq!(update("0.3.1"), "update it there");
        assert_eq!(update("0.4.0"), "update this computer");
    }

    #[test]
    fn what_another_program_calls_itself_is_shown_without_commands() {
        assert_eq!(
            Release::in_words("gypaete 0.3.1 (09946d5)"),
            "0.3.1 (09946d5)"
        );
        assert_eq!(Release::in_words("\x1b]0;mine\x07\nx"), "]0;minex");
        assert_eq!(Release::in_words(&"x".repeat(5000)).len(), SHOWN);
        // A number is no way around it.
        let long = format!("gypaete 0.3.1 \x1b[2J{}", "x".repeat(5000));
        assert_eq!(Release::in_words(&long), "0.3.1");
    }

    #[test]
    fn a_package_says_its_commit_beside_its_programs() {
        let root = std::env::temp_dir().join(format!("gypaete-commit-{}", std::process::id()));
        std::fs::create_dir_all(root.join("share/gypaete")).expect("create");
        let program = root.join("bin/gypaete");
        assert_eq!(commit_beside(&program), None);
        for (written, read) in [("09946d5\n", Some("09946d5")), ("not a commit\n", None)] {
            std::fs::write(root.join(COMMIT_FILE), written).expect("write");
            assert_eq!(commit_beside(&program).as_deref(), read);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
