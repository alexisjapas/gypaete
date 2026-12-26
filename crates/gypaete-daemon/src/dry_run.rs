//! What would have been merged without the user, had they chosen so: the dry
//! run of ADR 0058.
//!
//! Nothing is merged by it. For each worktree that the user merges, a line is
//! added to a file with whether the rule that is tried would have let it go,
//! and why not. What the change touches is what git says, never what its
//! author or its reviewer do.
//!
//! The rule: a change whose files are all documentation, without the
//! decisions, or that only adds tests, once its reviewer found nothing that
//! blocks. A merge without the user would run the check too: the line says
//! whether it ran.

use std::fs::File;
use std::io::Write as _;
use std::path::{Component, Path};

use gypaete_git::{Change, ChangeKind, Changes, Extent};
use gypaete_proto::{ErrorReply, Outcome, Review, ReviewStep};
use serde_json::json;

use crate::files;

/// One JSON object a line, the oldest merge first.
const FILE_NAME: &str = "dry-run.jsonl";

/// What a file that is no program and no link is for git.
const PLAIN_FILE: u32 = 0o100_644;

/// A worktree that was merged, as it is kept.
#[derive(Debug)]
pub(crate) struct Merged<'a> {
    pub(crate) at_unix_ms: u64,
    pub(crate) repository: &'a str,
    pub(crate) worktree: &'a str,
    /// Where it left the main branch, and its last commit.
    pub(crate) base: &'a str,
    pub(crate) head: &'a str,
    /// Whether the check of the repository ran on what was merged.
    pub(crate) checked: bool,
    pub(crate) files: u64,
    /// How many reviews its work had, and how many points they left open.
    pub(crate) reviews: u32,
    pub(crate) points_open: usize,
    /// Why it needed the user, or nothing when it did not.
    pub(crate) kept_back: Option<String>,
}

/// Adds a merge to the list.
pub(crate) fn keep(data_dir: &Path, merged: &Merged<'_>) -> Result<(), ErrorReply> {
    let _lock = files::lock(data_dir, "dry-run.lock")?;
    let line = json!({
        "at_unix_ms": merged.at_unix_ms,
        "repository": merged.repository,
        "worktree": merged.worktree,
        "base": merged.base,
        "head": merged.head,
        "checked": merged.checked,
        "files": merged.files,
        "reviews": merged.reviews,
        "points_open": merged.points_open,
        "would_go": merged.kept_back.is_none(),
        "why_not": merged.kept_back,
    });
    let path = data_dir.join(FILE_NAME);
    File::options()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()))
        .map_err(|error| files::cannot("write", &path, &error))
}

/// Why a change needs the user, by the rule that is tried. `None` when it
/// would go without them. `unread` is whether something was committed since
/// its reviewer read it, and `asked` whether its agent asked something that
/// was not answered.
pub(crate) fn needs_the_user(
    changes: &Changes,
    review: Option<&Review>,
    unread: bool,
    asked: bool,
) -> Option<String> {
    if asked {
        return Some("its agent asked something that was not answered".to_owned());
    }
    needs_them_for_its_files(changes).or_else(|| {
        let Some(review) = review else {
            return Some("it was not reviewed".to_owned());
        };
        let clear = (review.verdict.as_ref())
            .is_some_and(|verdict| verdict.outcome == Outcome::Clear)
            && review.points_open() == 0;
        if review.step != ReviewStep::Over {
            Some("its review was not over".to_owned())
        } else if !clear {
            Some("its reviewer did not find it clear".to_owned())
        } else if unread {
            Some("it has commits that its reviewer did not read".to_owned())
        } else {
            None
        }
    })
}

fn needs_them_for_its_files(changes: &Changes) -> Option<String> {
    if changes.files.is_empty() || changes.left_out > 0 {
        return Some("what it changes is not known".to_owned());
    }
    let paths = |file: &Change| -> Vec<String> {
        [Some(&file.path), file.old_path.as_ref()]
            .into_iter()
            .flatten()
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    };
    for path in changes.files.iter().flat_map(paths) {
        if always_needs_them(Path::new(&path)) {
            return Some(format!("it touches {path}, which is always for the user"));
        }
    }
    let is_plain = |file: &&Change| {
        let modes = [file.modes.0, file.modes.1];
        modes.iter().all(|mode| matches!(*mode, 0 | PLAIN_FILE))
    };
    let is_documentation = |file: &&Change| {
        is_plain(file)
            && paths(file)
                .iter()
                .all(|path| Path::new(path).starts_with("docs"))
    };
    let only_adds_tests = |file: &&Change| {
        is_plain(file)
            && matches!(file.kind, ChangeKind::Added | ChangeKind::Modified)
            && matches!(file.extent, Extent::Lines { removed: 0, .. })
            && is_a_test(&file.path)
    };
    let files = &changes.files;
    if files.iter().all(|file| is_documentation(&file))
        || files.iter().all(|file| only_adds_tests(&file))
    {
        return None;
    }
    let other = (files.iter()).find(|file| !is_documentation(file) && !only_adds_tests(file));
    Some(match other {
        Some(file) => format!(
            "it changes {}, which is neither documentation nor a test that is only added to",
            file.path.display()
        ),
        None => "it changes documentation and tests at once".to_owned(),
    })
}

/// What the user always agrees to: the decisions, what agents are told, what
/// Gypaete runs, the build and its dependencies.
fn always_needs_them(path: &Path) -> bool {
    const FOLDERS: &[&str] = &["docs/adr", ".gypaete", ".cargo", "scripts"];
    const FILES: &[&str] = &[
        "AGENTS.md",
        "CLAUDE.md",
        "Cargo.toml",
        "Cargo.lock",
        "deny.toml",
        "flake.nix",
        "flake.lock",
    ];
    let name = path.file_name().and_then(|name| name.to_str());
    FOLDERS.iter().any(|folder| path.starts_with(folder))
        || name.is_some_and(|name| FILES.contains(&name))
}

/// Whether a file holds tests and nothing else, by the names that languages
/// and their tools give them. Tests written among the code they test are not
/// told apart from it.
fn is_a_test(path: &Path) -> bool {
    let names = path.components().filter_map(|part| match part {
        Component::Normal(name) => name.to_str(),
        _ => None,
    });
    names.into_iter().any(|name| {
        let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
        matches!(stem, "test" | "tests" | "__tests__")
            || stem.ends_with("_test")
            || stem.ends_with("_tests")
            || stem.starts_with("test_")
            || name.contains(".test.")
            || name.contains(".spec.")
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gypaete_proto::{Point, Verdict};

    use super::*;

    fn file(path: &str, added: u64, removed: u64) -> Change {
        Change {
            path: PathBuf::from(path),
            old_path: None,
            kind: ChangeKind::Modified,
            extent: Extent::Lines { added, removed },
            modes: (PLAIN_FILE, PLAIN_FILE),
            untracked: false,
        }
    }

    fn changes(files: &[Change]) -> Changes {
        Changes {
            files: files.to_vec(),
            left_out: 0,
        }
    }

    fn clear() -> Review {
        Review {
            step: ReviewStep::Over,
            verdict: Some(Verdict {
                outcome: Outcome::Clear,
                ..Verdict::default()
            }),
            ..Review::default()
        }
    }

    fn why(files: &[Change]) -> String {
        needs_the_user(&changes(files), Some(&clear()), false, false).unwrap_or_default()
    }

    #[test]
    fn documentation_and_tests_that_are_added_would_go() {
        assert_eq!(why(&[file("docs/guide.md", 3, 9)]), "");
        for test in [
            "crates/gypaete-daemon/tests/daemon.rs",
            "crates/gypaete-desktop/src/window_tests/together.rs",
            "src/tests.rs",
            "web/tabs.test.ts",
            "test_tabs.py",
        ] {
            assert_eq!(why(&[file(test, 12, 0)]), "", "{test}");
            // A line that goes can be what made it a test.
            assert!(why(&[file(test, 12, 1)]).contains(test), "{test}");
        }
    }

    #[test]
    fn the_rest_is_for_the_user_and_the_file_that_makes_it_so_is_named() {
        let code = [file("docs/guide.md", 1, 0), file("src/latest.rs", 1, 0)];
        assert!(why(&code).contains("src/latest.rs"), "{}", why(&code));
        let both = [file("docs/guide.md", 1, 0), file("tests/tabs.rs", 1, 0)];
        assert_eq!(why(&both), "it changes documentation and tests at once");
        for path in [
            "docs/adr/0001-a.md",
            "docs/AGENTS.md",
            ".gypaete/tests/run",
            "scripts/tests/a.sh",
            "crates/tests/Cargo.toml",
        ] {
            assert!(why(&[file(path, 1, 0)]).contains("always"), "{path}");
        }
        assert_ne!(why(&[]), "");
    }

    #[test]
    fn what_is_not_a_plain_file_or_comes_from_elsewhere_is_for_the_user() {
        let mut moved = file("docs/guide.md", 0, 0);
        moved.kind = ChangeKind::Renamed;
        moved.old_path = Some(PathBuf::from("src/main.rs"));
        assert_ne!(why(&[moved]), "");
        for mode in [0o120_000, 0o100_755, 0o160_000] {
            let mut other = file("docs/guide.md", 1, 0);
            other.modes.1 = mode;
            assert_ne!(why(&[other]), "", "{mode:o}");
        }
    }

    #[test]
    fn it_has_to_be_reviewed_and_found_clear() {
        let docs = changes(&[file("docs/guide.md", 1, 0)]);
        assert_eq!(needs_the_user(&docs, Some(&clear()), false, false), None);
        assert!(needs_the_user(&docs, Some(&clear()), true, false).is_some());
        let asked = needs_the_user(&docs, Some(&clear()), false, true);
        assert!(asked.is_some_and(|why| why.contains("not answered")));
        assert!(needs_the_user(&docs, None, false, false).is_some());
        let mut review = clear();
        review.step = ReviewStep::Void("it ended".to_owned());
        assert!(needs_the_user(&docs, Some(&review), false, false).is_some());
        let mut review = clear();
        let point = Point {
            blocking: true,
            ..Point::default()
        };
        review.verdict.as_mut().expect("it has one").points = vec![point];
        assert!(needs_the_user(&docs, Some(&review), false, false).is_some());
        review.verdict = None;
        assert!(needs_the_user(&docs, Some(&review), false, false).is_some());
    }
}
