//! What changed in a worktree, for whoever reviews it (ADR 0032).
//!
//! Nothing is kept here: git is asked each time, and answers with no more
//! than what fits in a message of a reasonable size. As all that runs git, it
//! is called from a thread of its own. What is not committed can be
//! committed from there too (ADR 0060).

use std::path::{Component, Path, PathBuf};

use gypaete_git::{Against, Change, ChangeKind, Extent, Line, LineKind, Part};
use gypaete_proto::{
    ChangedFile, ChangedLine, ChangedLines, CommitChanges, ErrorReply, FileChange, FileExtent,
    LineChange, ReadChange, SessionInfo, Status, WorktreeChanges,
};

use crate::areas::AREAS_FILE;
use crate::combine::CHECK_SCRIPT;
use crate::repositories::{Repositories, called, failed, git_error, invalid, usable};
use crate::{areas, combine};

/// The most files that are told of. Nobody reads more than that, and a
/// message holds them whatever they are called: a path has 4096 bytes at
/// most on Linux.
const FILES: usize = 3000;

/// The most lines of a file in one answer, and the most text in them.
const LINES: usize = 2000;
const BYTES: usize = 256 << 10;

/// The most bytes of one line. What is longer was not written by hand.
const LINE_BYTES: usize = 2000;

impl Repositories {
    /// The files that changed in a worktree: since where it left what the
    /// main working tree has checked out, then what is not committed.
    /// With `since`, only what was committed after that commit.
    pub(crate) fn list_changes(
        &self,
        repository: &str,
        name: &str,
        since: Option<String>,
    ) -> Result<WorktreeChanges, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, name)?;
        let main = usable(&listed[0])?;
        let has_commit = |head: &str| head.bytes().any(|digit| digit != b'0');
        if !has_commit(&main.head) || !has_commit(&worktree.head) {
            return Err(failed(format!(
                "there is nothing to compare with yet: {} has no commit",
                known.name
            )));
        }
        let head = worktree.head.clone();
        let (base, commits) = if name.is_empty() || head == main.head {
            (head.clone(), 0)
        } else if let Some(since) = since {
            let commits = self.git.commits_missing_from(&known.path, &since, &head);
            (since, commits.map_err(git_error)?)
        } else {
            let base = self
                .git
                .common_ancestor(&known.path, &main.head, &head)
                .map_err(git_error)?
                .ok_or_else(|| {
                    failed(format!(
                        "{name} has no commit in common with the main working tree of {}",
                        known.name
                    ))
                })?;
            let commits = self
                .git
                .commits_missing_from(&known.path, &main.head, &head)
                .map_err(git_error)?;
            (base, commits)
        };
        let mut files = Vec::new();
        let mut left_out = 0;
        let mut add = |uncommitted: bool, from: &str, against| -> Result<(), ErrorReply> {
            let most = FILES - files.len();
            let changes = self
                .git
                .changes(&worktree.path, from, against, most)
                .map_err(git_error)?;
            left_out += changes.left_out;
            let told = changes.files.iter().map(|file| describe(file, uncommitted));
            files.extend(told);
            Ok(())
        };
        if base != head {
            add(false, &base, Against::Commit(&head))?;
        }
        add(true, &head, Against::WorkingTree)?;
        // What is merged is what was committed: what is not is not said to
        // be touched.
        let committed = files.iter().filter(|file| !file.uncommitted);
        let paths = committed.flat_map(|file| [file.path.as_str(), file.old_path.as_str()]);
        let touched = areas::touched(
            &self.file_of(&known.name, &main.path, AREAS_FILE),
            paths.filter(|path| !path.is_empty()),
        );
        let since_reviewed = self.since_reviewed(&worktree.path, &head);
        Ok(WorktreeChanges {
            branch: worktree.branch.clone().unwrap_or_default(),
            base_branch: main.branch.clone().unwrap_or_default(),
            base,
            head,
            commits,
            files,
            left_out,
            touches: touched.touches,
            untouched: touched.untouched,
            areas_named: touched.named,
            checked: combine::has_check(&self.file_of(&known.name, &main.path, CHECK_SCRIPT))
                .is_ok(),
            since_reviewed,
        })
    }

    /// How many commits came after the one the reviewer of the worktree at
    /// `path` read last, when it is ready at `head` and was reviewed. What
    /// cannot be told is none.
    fn since_reviewed(&self, path: &Path, head: &str) -> u64 {
        let marks = self.marks().unwrap_or_default();
        let mark = marks
            .iter()
            .find(|mark| mark.path == path && mark.head == head);
        let Some(read) = mark.and_then(|mark| mark.review.as_ref()) else {
            return 0;
        };
        let read = &read.review.head;
        if read.is_empty() || read == head {
            return 0;
        }
        self.git.commits_missing_from(path, read, head).unwrap_or(0)
    }

    /// The lines of a file [`Self::list_changes`] told of, from where the
    /// client is.
    pub(crate) fn read_change(&self, read: &ReadChange) -> Result<ChangedLines, ErrorReply> {
        // What is asked for goes to git and to the disk.
        let is_commit = |name: &str| {
            !name.is_empty() && name.bytes().all(|character| character.is_ascii_hexdigit())
        };
        if !is_commit(&read.base) || !is_commit(&read.head) {
            return Err(invalid("two commits are expected, by their full names"));
        }
        let file = &read.file;
        if !is_inside(&file.path) || !(file.old_path.is_empty() || is_inside(&file.old_path)) {
            return Err(invalid("a path inside the worktree is expected"));
        }
        if file.path.contains('\u{fffd}') || file.old_path.contains('\u{fffd}') {
            return Err(failed(
                "the name of this file is not valid Unicode: its lines cannot be shown here",
            ));
        }
        let known = self.resolve(&read.repository, None)?;
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, &read.name)?;
        let (from, against) = if file.uncommitted {
            (&read.head, Against::WorkingTree)
        } else {
            (&read.base, Against::Commit(&read.head))
        };
        let change = Change {
            path: PathBuf::from(&file.path),
            old_path: (!file.old_path.is_empty()).then(|| PathBuf::from(&file.old_path)),
            kind: match file.kind {
                FileChange::Modified => ChangeKind::Modified,
                FileChange::Added => ChangeKind::Added,
                FileChange::Deleted => ChangeKind::Deleted,
                FileChange::Renamed => ChangeKind::Renamed,
                FileChange::Conflicted => ChangeKind::Conflicted,
            },
            extent: Extent::Binary,
            modes: file.modes,
            untracked: file.untracked && file.uncommitted,
        };
        let part = Part {
            skip: read.skip,
            lines: LINES,
            bytes: BYTES,
            line_bytes: LINE_BYTES,
        };
        let lines = self
            .git
            .changed_lines(&worktree.path, from, against, &change, part)
            .map_err(git_error)?;
        Ok(ChangedLines {
            lines: lines.lines.into_iter().map(line).collect(),
            more: lines.more,
        })
    }

    /// Commits files that [`Self::list_changes`] told of as not committed
    /// (ADR 0060). `sessions` are all those the daemon knows of: none of
    /// them is to have an agent at work in that working tree.
    pub(crate) fn commit_changes(
        &self,
        commit: &CommitChanges,
        sessions: &[SessionInfo],
    ) -> Result<(), ErrorReply> {
        if commit.message.trim().is_empty() {
            return Err(invalid("a commit needs a message"));
        }
        if commit.paths.is_empty() {
            return Err(invalid("there is no file to commit"));
        }
        if let Some(path) = commit.paths.iter().find(|path| !is_inside(path)) {
            return Err(invalid(format!(
                "a path inside the worktree is expected, not {path}"
            )));
        }
        if commit.paths.iter().any(|path| path.contains('\u{fffd}')) {
            return Err(failed(
                "the name of a file is not valid Unicode: it cannot be committed from here",
            ));
        }
        let _changing = self.changing();
        let known = self.resolve(&commit.repository, None)?;
        let place = if commit.name.is_empty() {
            "the main working tree".to_owned()
        } else {
            commit.name.clone()
        };
        let at_work = sessions.iter().find(|session| {
            session.repository == known.name
                && session.worktree == commit.name
                && !session.agent.is_empty()
                && session.exit.is_none()
                && !session.stopped
                && !session.is_at_rest()
        });
        if let Some(session) = at_work {
            let why = match session.status {
                Status::Waiting => "waits for an answer",
                Status::None => "has said nothing yet of what it does",
                Status::Idle | Status::Done | Status::Working => "is at work",
            };
            return Err(failed(format!(
                "nothing is committed in {place} while an agent {why} there (session {})",
                session.id
            )));
        }
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, &commit.name)?;
        if worktree.head != commit.head {
            return Err(failed(format!(
                "{place} has another commit checked out than when its changes were listed: \
                 list them again"
            )));
        }
        let paths: Vec<&Path> = commit.paths.iter().map(Path::new).collect();
        self.git
            .commit(&worktree.path, &paths, &commit.message)
            .map_err(git_error)
    }
}

/// Whether a path stays in the worktree it is looked for in.
fn is_inside(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn describe(file: &Change, uncommitted: bool) -> ChangedFile {
    let text = |path: &PathBuf| path.to_string_lossy().into_owned();
    ChangedFile {
        path: text(&file.path),
        old_path: file.old_path.as_ref().map(text).unwrap_or_default(),
        kind: match file.kind {
            ChangeKind::Modified => FileChange::Modified,
            ChangeKind::Added => FileChange::Added,
            ChangeKind::Deleted => FileChange::Deleted,
            ChangeKind::Renamed => FileChange::Renamed,
            ChangeKind::Conflicted => FileChange::Conflicted,
        },
        extent: match file.extent {
            Extent::Lines { added, removed } => FileExtent::Lines { added, removed },
            Extent::Binary => FileExtent::Binary,
            Extent::Large => FileExtent::Large,
        },
        uncommitted,
        untracked: file.untracked,
        modes: file.modes,
    }
}

fn line(line: Line) -> ChangedLine {
    ChangedLine {
        kind: match line.kind {
            LineKind::Hunk => LineChange::Hunk,
            LineKind::Context => LineChange::Context,
            LineKind::Added => LineChange::Added,
            LineKind::Removed => LineChange::Removed,
            LineKind::Note => LineChange::Note,
        },
        old: line.old,
        new: line.new,
        text: line.text,
        cut: line.cut,
    }
}

#[cfg(test)]
mod tests {
    use super::is_inside;

    #[test]
    fn a_path_stays_in_the_worktree() {
        for path in ["src/lib.rs", "-n *", "a..b", "sub/"] {
            assert!(is_inside(path), "{path}");
        }
        for path in ["", "/etc/passwd", "../other", "src/../../other", ".."] {
            assert!(!is_inside(path), "{path}");
        }
    }
}
