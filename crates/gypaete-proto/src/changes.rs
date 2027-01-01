//! What changed in a worktree, as the client and the daemon tell each other:
//! the files first, then the lines of each file that is looked at, part by
//! part (ADR 0032).

use crate::wire;

/// What a worktree holds that the main working tree of its repository does
/// not: what was committed there since the two parted, then what is not
/// committed. A file that is in both is there twice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeChanges {
    /// The branch the worktree has checked out; empty when it is on none.
    pub branch: String,
    /// The branch the main working tree has checked out; empty when it is
    /// on none.
    pub base_branch: String,
    /// The commit where the two parted: what was committed is told from it.
    pub base: String,
    /// The commit the worktree has checked out: what is not committed is
    /// told from it.
    pub head: String,
    /// How many commits the worktree has that the main working tree does
    /// not.
    pub commits: u64,
    /// What was committed first, each part in the order of its paths.
    pub files: Vec<ChangedFile>,
    /// How many files changed that are not in `files`: there were too many.
    pub left_out: u64,
    /// What the committed files touch, in words, as `.gypaete/areas` of the
    /// main working tree names them (ADR 0059), or else by their top
    /// folders; each once, in the order of that file.
    pub touches: Vec<String>,
    /// The areas `.gypaete/areas` names that they do not touch. Empty
    /// without that file.
    pub untouched: Vec<String>,
    /// The main working tree has `.gypaete/areas`.
    pub areas_named: bool,
    /// The main working tree has `.gypaete/check`, which runs on the result
    /// before main moves (ADR 0044).
    pub checked: bool,
    /// How many commits came after the one its reviewer read last (ADR
    /// 0058), when it is ready and was reviewed.
    pub since_reviewed: u64,
}

/// A file that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChangedFile {
    /// Where it is, or was, from the top of the worktree.
    pub path: String,
    /// Where it was, when it was renamed; empty otherwise.
    pub old_path: String,
    pub kind: FileChange,
    pub extent: FileExtent,
    /// It is told from the commit that is checked out, not from where the
    /// worktree left.
    pub uncommitted: bool,
    /// Git was not told of it.
    pub untracked: bool,
    /// What it is for git, before and after: `0o100644` for a file,
    /// `0o100755` for a program, `0o120000` for a link and `0o160000` for a
    /// submodule. 0 where there is none.
    pub modes: (u32, u32),
}

/// What became of a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FileChange {
    #[default]
    Modified,
    Added,
    Deleted,
    /// It is called otherwise, and may have been modified too.
    Renamed,
    /// A merge left it with a conflict.
    Conflicted,
}

/// How much of a file changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileExtent {
    Lines {
        added: u64,
        removed: u64,
    },
    /// It is not made of lines.
    Binary,
    /// It is too large to be read.
    Large,
}

impl Default for FileExtent {
    fn default() -> Self {
        Self::Lines {
            added: 0,
            removed: 0,
        }
    }
}

/// Asks for the lines of a file that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadChange {
    /// The repository: its name, or an absolute path anywhere inside it.
    pub repository: String,
    /// The name of the worktree; empty for the main working tree.
    pub name: String,
    /// As in the [`WorktreeChanges`] the file is from.
    pub base: String,
    pub head: String,
    pub file: ChangedFile,
    /// How many lines are passed over: those the client has.
    pub skip: u64,
}

/// Commits files that were told of as not committed, as they are on the
/// disk (ADR 0060).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitChanges {
    /// As in [`ReadChange`].
    pub repository: String,
    pub name: String,
    /// The commit the [`WorktreeChanges`] the files are from was told from:
    /// another one checked out since is refused.
    pub head: String,
    /// From the top of the working tree, and both names of a file that was
    /// renamed. None of them is a pattern.
    pub paths: Vec<String>,
    /// Given to git as it is.
    pub message: String,
}

/// Lines of a file that changed, with a few of those around them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedLines {
    pub lines: Vec<ChangedLine>,
    /// There are more after them.
    pub more: bool,
}

/// One of the lines of a file that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedLine {
    pub kind: LineChange,
    /// Its number before and after, from 1; 0 where it is not. For
    /// [`LineChange::Hunk`], those of the line that follows.
    pub old: u32,
    pub new: u32,
    pub text: String,
    /// It was longer.
    pub cut: bool,
}

/// What a line of a comparison is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineChange {
    /// It did not change.
    #[default]
    Context,
    Added,
    Removed,
    /// Not a line of the file: what follows is further down in it. Its text
    /// is what git says it is in, as the name of a function.
    Hunk,
    /// Not a line of the file: something git says of the one before.
    Note,
}

pub(crate) fn changes_to_wire(changes: &WorktreeChanges) -> wire::WorktreeChanges {
    wire::WorktreeChanges {
        branch: changes.branch.clone(),
        base_branch: changes.base_branch.clone(),
        base: changes.base.clone(),
        head: changes.head.clone(),
        commits: changes.commits,
        files: changes.files.iter().map(file_to_wire).collect(),
        left_out: changes.left_out,
        touches: changes.touches.clone(),
        untouched: changes.untouched.clone(),
        areas_named: changes.areas_named,
        checked: changes.checked,
        since_reviewed: changes.since_reviewed,
    }
}

pub(crate) fn changes_from_wire(changes: wire::WorktreeChanges) -> WorktreeChanges {
    WorktreeChanges {
        branch: changes.branch,
        base_branch: changes.base_branch,
        base: changes.base,
        head: changes.head,
        commits: changes.commits,
        files: changes.files.into_iter().map(file_from_wire).collect(),
        left_out: changes.left_out,
        touches: changes.touches,
        untouched: changes.untouched,
        areas_named: changes.areas_named,
        checked: changes.checked,
        since_reviewed: changes.since_reviewed,
    }
}

fn file_to_wire(file: &ChangedFile) -> wire::ChangedFile {
    let (added, removed, unread) = match file.extent {
        FileExtent::Lines { added, removed } => (added, removed, wire::Unread::Unspecified),
        FileExtent::Binary => (0, 0, wire::Unread::Binary),
        FileExtent::Large => (0, 0, wire::Unread::Large),
    };
    let kind = match file.kind {
        FileChange::Modified => wire::FileChange::Unspecified,
        FileChange::Added => wire::FileChange::Added,
        FileChange::Deleted => wire::FileChange::Deleted,
        FileChange::Renamed => wire::FileChange::Renamed,
        FileChange::Conflicted => wire::FileChange::Conflicted,
    };
    wire::ChangedFile {
        path: file.path.clone(),
        old_path: file.old_path.clone(),
        kind: kind as i32,
        added,
        removed,
        unread: unread as i32,
        uncommitted: file.uncommitted,
        untracked: file.untracked,
        old_mode: file.modes.0,
        new_mode: file.modes.1,
    }
}

fn file_from_wire(file: wire::ChangedFile) -> ChangedFile {
    let extent = match wire::Unread::try_from(file.unread) {
        Ok(wire::Unread::Unspecified) => FileExtent::Lines {
            added: file.added,
            removed: file.removed,
        },
        Ok(wire::Unread::Large) => FileExtent::Large,
        // Whatever a later version calls it, it has no lines to show.
        Ok(wire::Unread::Binary) | Err(_) => FileExtent::Binary,
    };
    let kind = match wire::FileChange::try_from(file.kind) {
        Ok(wire::FileChange::Added) => FileChange::Added,
        Ok(wire::FileChange::Deleted) => FileChange::Deleted,
        Ok(wire::FileChange::Renamed) => FileChange::Renamed,
        Ok(wire::FileChange::Conflicted) => FileChange::Conflicted,
        Ok(wire::FileChange::Unspecified) | Err(_) => FileChange::Modified,
    };
    ChangedFile {
        path: file.path,
        old_path: file.old_path,
        kind,
        extent,
        uncommitted: file.uncommitted,
        untracked: file.untracked,
        modes: (file.old_mode, file.new_mode),
    }
}

pub(crate) fn read_to_wire(read: &ReadChange) -> wire::ReadChange {
    wire::ReadChange {
        repository: read.repository.clone(),
        name: read.name.clone(),
        base: read.base.clone(),
        head: read.head.clone(),
        file: Some(file_to_wire(&read.file)),
        skip: read.skip,
    }
}

pub(crate) fn read_from_wire(read: wire::ReadChange) -> ReadChange {
    ReadChange {
        repository: read.repository,
        name: read.name,
        base: read.base,
        head: read.head,
        file: read.file.map(file_from_wire).unwrap_or_default(),
        skip: read.skip,
    }
}

pub(crate) fn commit_to_wire(commit: &CommitChanges) -> wire::CommitChanges {
    wire::CommitChanges {
        repository: commit.repository.clone(),
        name: commit.name.clone(),
        head: commit.head.clone(),
        paths: commit.paths.clone(),
        message: commit.message.clone(),
    }
}

pub(crate) fn commit_from_wire(commit: wire::CommitChanges) -> CommitChanges {
    CommitChanges {
        repository: commit.repository,
        name: commit.name,
        head: commit.head,
        paths: commit.paths,
        message: commit.message,
    }
}

pub(crate) fn lines_to_wire(lines: &ChangedLines) -> wire::ChangedLines {
    wire::ChangedLines {
        lines: lines.lines.iter().map(line_to_wire).collect(),
        more: lines.more,
    }
}

pub(crate) fn lines_from_wire(lines: wire::ChangedLines) -> ChangedLines {
    ChangedLines {
        lines: lines.lines.into_iter().map(line_from_wire).collect(),
        more: lines.more,
    }
}

pub(crate) fn line_to_wire(line: &ChangedLine) -> wire::ChangedLine {
    wire::ChangedLine {
        kind: match line.kind {
            LineChange::Context => wire::LineChange::Unspecified,
            LineChange::Added => wire::LineChange::Added,
            LineChange::Removed => wire::LineChange::Removed,
            LineChange::Hunk => wire::LineChange::Hunk,
            LineChange::Note => wire::LineChange::Note,
        } as i32,
        old: line.old,
        new: line.new,
        text: line.text.clone(),
        cut: line.cut,
    }
}

pub(crate) fn line_from_wire(line: wire::ChangedLine) -> ChangedLine {
    ChangedLine {
        kind: match wire::LineChange::try_from(line.kind) {
            Ok(wire::LineChange::Unspecified) => LineChange::Context,
            Ok(wire::LineChange::Added) => LineChange::Added,
            Ok(wire::LineChange::Removed) => LineChange::Removed,
            Ok(wire::LineChange::Hunk) => LineChange::Hunk,
            // A note is shown as it is, and taken for no line of the file.
            Ok(wire::LineChange::Note) | Err(_) => LineChange::Note,
        },
        old: line.old,
        new: line.new,
        text: line.text,
        cut: line.cut,
    }
}
