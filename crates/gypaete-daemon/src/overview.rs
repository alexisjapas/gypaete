//! A repository at a glance, for its page (ADR 0065): what git tells of its
//! branches and of the last weeks, its README and the files of its topics.
//!
//! Nothing is kept here, and nothing is told that the clients are sent
//! already with the worktrees and the sessions. As all that runs git, it is
//! called from a thread of its own.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use gypaete_git::LocalBranch;
use gypaete_proto::{Apart, BranchOverview, ErrorReply, Overview, Readme};

use crate::repositories::{Repositories, git_error, name_of, usable};
use crate::topics::{self, Places};

/// How many days are told of: twelve weeks.
const DAYS: usize = 7 * 12;

/// The most branches that are told of, those committed to last. Git is asked
/// how far each is.
const BRANCHES: usize = 60;

/// The most of the first line of a message that is told.
const SUBJECT_CHARACTERS: usize = 300;

/// The most of a README that is read. What is longer is cut.
const README_BYTES: usize = 256 << 10;

/// What a README is called, whatever its capitals, the first that is there
/// being the one that is read.
pub(crate) const README_NAMES: [&str; 6] = [
    "readme.md",
    "readme.markdown",
    "readme",
    "readme.txt",
    "readme.rst",
    "readme.adoc",
];

impl Repositories {
    pub(crate) fn overview(&self, repository: &str) -> Result<Overview, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        // Git writes zeros for a branch that has no commit yet.
        let head = if main.head.bytes().any(|digit| digit != b'0') {
            main.head.as_str()
        } else {
            ""
        };
        let commits = if head.is_empty() {
            0
        } else {
            let counted = self.git.count_commits(&known.path, head);
            counted.map_err(git_error)?
        };
        let told = self
            .git
            .branches(&known.path, head, BRANCHES)
            .map_err(git_error)?;
        // Without a branch there is no commit to look for.
        let days = if told.branches.is_empty() {
            Vec::new()
        } else {
            let counted = self.git.commits_by_day(&known.path, DAYS);
            counted.map_err(git_error)?
        };
        let held_by = |branch: &LocalBranch| {
            let mut worktrees = listed.iter().enumerate();
            worktrees
                .find(|(_, worktree)| worktree.branch.as_ref() == Some(&branch.name))
                .map(|(index, worktree)| name_of(index, worktree))
        };
        let branches = told
            .branches
            .iter()
            .map(|branch| BranchOverview {
                name: branch.name.clone(),
                committed_at: branch.committed_at,
                subject: branch.subject.chars().take(SUBJECT_CHARACTERS).collect(),
                apart: branch.apart.map(|(ahead, behind)| Apart { ahead, behind }),
                worktree: held_by(branch),
            })
            .collect();
        Ok(Overview {
            repository: known.name,
            branch: main.branch.clone().unwrap_or_default(),
            commits,
            days,
            branches,
            left_out: told.left_out,
            readme: readme(&main.path),
            topics: Some(topics::read(&Places {
                git: self.git.as_ref(),
                directory: &known.path,
                worktrees: &listed,
                head,
                branches: &told.branches,
            })),
        })
    }
}

/// The README at the top of a working tree. None when there is none, and
/// when it cannot be read: it is not what the page is there for.
fn readme(root: &Path) -> Option<Readme> {
    let root = root.canonicalize().ok()?;
    let rank = |name: &str| {
        let name = name.to_ascii_lowercase();
        README_NAMES.iter().position(|known| *known == name)
    };
    let mut found: Vec<(usize, String)> = std::fs::read_dir(&root)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| Some((rank(&name)?, name)))
        .collect();
    found.sort();
    found.into_iter().find_map(|(_, name)| {
        let path = inside(&root, &name)?;
        let mut bytes = Vec::new();
        File::open(path)
            .ok()?
            .take(README_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        let cut = bytes.len() > README_BYTES;
        bytes.truncate(README_BYTES);
        if bytes.contains(&0) {
            return None;
        }
        Some(Readme {
            name,
            text: text_of(bytes),
            cut,
        })
    })
}

/// The file `name` at `root` is, once links are followed. A repository can
/// come from anywhere: a link in it that leads out of it is not followed,
/// and what is not a file, such as a pipe, is not opened. Neither is what git
/// keeps for itself, which can hold a password.
pub(crate) fn inside(root: &Path, name: &str) -> Option<PathBuf> {
    let path = root.join(name).canonicalize().ok()?;
    let is_file = path.metadata().is_ok_and(|found| found.is_file());
    let within = path.strip_prefix(root).ok()?;
    let is_ours = !(within.iter()).any(|part| part.eq_ignore_ascii_case(".git"));
    (is_file && is_ours).then_some(path)
}

/// What was read, as text. What is not valid is replaced, but for a last
/// character that was cut in the middle, which goes.
pub(crate) fn text_of(mut bytes: Vec<u8>) -> String {
    if let Err(error) = std::str::from_utf8(&bytes)
        && error.error_len().is_none()
    {
        bytes.truncate(error.valid_up_to());
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A directory that goes away with the test, which holds another one.
    struct Outside(PathBuf);

    impl Outside {
        fn new(name: &str) -> (Self, PathBuf) {
            let outside = std::env::temp_dir().join(format!(
                "gypaete-overview-test-{}-{name}",
                std::process::id()
            ));
            let root = outside.join("root");
            std::fs::create_dir_all(&root).expect("create a directory");
            (Self(outside), root)
        }
    }

    impl Drop for Outside {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: PathBuf, text: impl AsRef<[u8]>) {
        std::fs::write(path, text).expect("write a file");
    }

    #[test]
    fn the_readme_is_the_first_of_its_usual_names() {
        let (_outside, root) = Outside::new("names");
        assert_eq!(readme(&root), None);
        write(root.join("readme.txt"), "text");
        write(root.join("README-old.md"), "old");
        let name = |root: &Path| readme(root).map(|readme| readme.name);
        assert_eq!(name(&root).as_deref(), Some("readme.txt"));
        write(root.join("Readme.md"), "# Title\n");
        let expected = Readme {
            name: "Readme.md".to_owned(),
            text: "# Title\n".to_owned(),
            cut: false,
        };
        assert_eq!(readme(&root), Some(expected));
        // One that is not text gives way to the next.
        write(root.join("Readme.md"), [b'P', 0, 1]);
        assert_eq!(name(&root).as_deref(), Some("readme.txt"));
    }

    #[test]
    fn a_link_that_leads_out_of_the_repository_is_not_followed() {
        let (outside, root) = Outside::new("links");
        write(outside.0.join("secret"), "secret");
        symlink("../secret", root.join("README.md")).expect("a link");
        assert_eq!(readme(&root), None);
        symlink(outside.0.join("secret"), root.join("README")).expect("a link");
        assert_eq!(readme(&root), None);
        symlink("nowhere", root.join("README.txt")).expect("a link");
        std::fs::create_dir(root.join("readme.rst")).expect("a directory");
        assert_eq!(readme(&root), None);

        // Nor is one to what git keeps for itself.
        std::fs::create_dir(root.join(".git")).expect("a directory");
        write(root.join(".git/config"), "url = https://name:password@host");
        std::fs::remove_file(root.join("README.txt")).expect("remove");
        symlink(".git/config", root.join("README.txt")).expect("a link");
        assert_eq!(readme(&root), None);

        // One that stays inside is.
        std::fs::create_dir(root.join("docs")).expect("a directory");
        write(root.join("docs/intro.md"), "inside");
        std::fs::remove_file(root.join("README.md")).expect("remove");
        symlink("docs/intro.md", root.join("README.md")).expect("a link");
        let read = readme(&root).expect("read");
        assert_eq!(
            (read.name.as_str(), read.text.as_str()),
            ("README.md", "inside")
        );
    }

    #[test]
    fn a_long_readme_is_cut_between_two_characters() {
        let (_outside, root) = Outside::new("long");
        // The limit is in the middle of a character of two bytes.
        write(
            root.join("README"),
            format!("x{}", "é".repeat(README_BYTES)),
        );
        let read = readme(&root).expect("read");
        assert!(read.cut);
        assert_eq!(read.text.len(), README_BYTES - 1);
        assert!(read.text.ends_with('é'));
        // One that is not in Unicode is read as well as it can be.
        write(root.join("README"), b"caf\xe9 noir");
        let read = readme(&root).expect("read");
        assert_eq!((read.text.as_str(), read.cut), ("caf\u{fffd} noir", false));
    }
}
