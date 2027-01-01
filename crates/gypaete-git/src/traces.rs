//! What work leaves in a worktree: the last commit that was made there, what
//! is not committed, and when something last changed. It tells a worktree
//! that is finished from a new one, whoever worked in it.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::cli::{GitCli, refusal};
use crate::{GitError, Traces};

/// The most files whose dates are read: with more of them, that there are
/// some says enough.
const DATED_FILES: usize = 500;

/// Whether a movement of `HEAD`, as its log has it, made a commit: rather than
/// going to one that was there.
fn makes_a_commit(movement: &str) -> bool {
    let (action, rest) = movement.split_once(": ").unwrap_or((movement, ""));
    let mut words = action.split(' ');
    let verb = words.next().unwrap_or_default();
    let step = action.rsplit_once('(').map(|(_, step)| step);
    match verb {
        "commit" | "am" | "revert" => true,
        "cherry-pick" => rest != "fast-forward",
        // `rebase (start)` and `rebase (finish)` only go somewhere.
        _ if step.is_some() => !matches!(
            step,
            Some("start)" | "finish)" | "abort)" | "reset)" | "label)" | "continue)")
        ),
        "merge" | "pull" => rest.starts_with("Merge made by"),
        _ => false,
    }
}

/// The last commit that was made, as `git log --walk-reflogs` told the
/// movements of `HEAD`, the last one first: `<commit> <what moved it>`.
fn last_made(movements: &str) -> Option<&str> {
    movements
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find(|(_, movement)| makes_a_commit(movement))
        .map(|(commit, _)| commit)
}

/// The paths that `git status --porcelain -z` told of.
fn changed(answer: &[u8]) -> Vec<&OsStr> {
    let mut fields = answer.split(|byte| *byte == 0);
    let mut paths = Vec::new();
    while let Some(field) = fields.next() {
        let Some((state, path)) = field.split_at_checked(3) else {
            continue;
        };
        paths.push(OsStr::from_bytes(path));
        // One that was renamed is followed by the name it had.
        if state[..2].iter().any(|state| matches!(state, b'R' | b'C')) {
            fields.next();
        }
    }
    paths
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.symlink_metadata().ok()?.modified().ok()
}

/// Where git keeps what is of one worktree only.
fn own_directory(worktree: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(worktree.join(".git")).ok()?;
    // It can be given from the worktree.
    Some(worktree.join(link.strip_prefix("gitdir: ")?.trim_end()))
}

impl GitCli {
    pub(crate) fn find_traces(&self, path: &Path) -> Result<Traces, GitError> {
        let args = ["log", "--walk-reflogs", "--format=%H %gs", "HEAD", "--"];
        let output = self.git(Some(path), args)?;
        refusal(&output)?;
        let movements = String::from_utf8_lossy(&output.stdout);
        let made = last_made(&movements).map(str::to_owned);

        let args = [
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ];
        let output = self.git(Some(path), args)?;
        refusal(&output)?;
        let changed = changed(&output.stdout);

        let own = own_directory(path);
        let of_git = own
            .iter()
            .flat_map(|own| ["logs/HEAD", "index"].map(|name| own.join(name)));
        let files = changed.iter().take(DATED_FILES).map(|file| path.join(file));
        let touched = of_git.chain(files).filter_map(|file| modified(&file)).max();
        Ok(Traces {
            made,
            changed: changed.len() as u64,
            touched,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_makes_a_commit_is_work() {
        for movement in [
            "commit: two: words",
            "commit (amend): two",
            "commit (merge): Merge branch 'main'",
            "rebase (pick): two",
            "pull --rebase origin main (pick): two",
            "cherry-pick: two",
            "merge main: Merge made by the 'ort' strategy.",
        ] {
            assert!(makes_a_commit(movement), "{movement}");
        }
        for movement in [
            "",
            "reset: moving to HEAD",
            "checkout: moving from main to commit",
            "merge origin/main: Fast-forward",
            "pull: Fast-forward",
            "cherry-pick: fast-forward",
            "rebase (start): checkout main",
            "rebase (finish): returning to refs/heads/fix",
        ] {
            assert!(!makes_a_commit(movement), "{movement}");
        }
    }

    #[test]
    fn the_last_commit_that_was_made_is_found_under_what_came_after() {
        let log = "c3 reset: moving to HEAD\nc2 merge main: Fast-forward\nb1 commit: one\na0 \n";
        assert_eq!(last_made(log), Some("b1"));
        assert_eq!(last_made("a0 reset: moving to HEAD\na0 \n"), None);
    }

    #[test]
    fn a_renamed_file_is_one_change() {
        let paths = changed(b"R  new name\0old name\0?? a b\0 M c\0");
        assert_eq!(paths, ["new name", "a b", "c"]);
        assert!(changed(b"").is_empty());
    }
}
