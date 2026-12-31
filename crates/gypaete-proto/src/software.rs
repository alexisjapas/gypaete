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
//! (ADR 0019): two builds can have the same version, and the same commit.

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

    /// What to say to the user when another computer has this version and
    /// this one has `here`: which one is behind, whether the two work
    /// together all the same, and what to update. `None` when both have the
    /// same version.
    pub fn beside(&self, here: Version) -> Option<String> {
        let there = self.version;
        let works = there.works_with(here);
        match there.cmp(&here) {
            Ordering::Equal => None,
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
            Release {
                version: version(there),
                commit: None,
            }
            .beside(version(here))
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
