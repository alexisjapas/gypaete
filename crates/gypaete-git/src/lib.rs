//! Git and GitHub, as the rest of Gypaete sees them (ADR 0009).
//!
//! [`Git`] is what callers depend on. [`GitCli`] is the one implementation:
//! it runs the user's own `git` program, so that configuration, hooks,
//! signing and whatever their version of git does with worktrees behave as
//! they do in their terminal. It reads git's machine-readable output and
//! never the sentences git writes for people, which change with the locale
//! and the version: those are only passed on, as git's own words.
//!
//! [`Forge`] is the same for the place where a repository is shared and its
//! pull requests are, and [`GhCli`], which runs the user's `gh`, for GitHub.
//!
//! Every call runs a process and waits for it. Callers that must not wait,
//! such as the thread that owns the state of the daemon, call from another
//! thread.

mod about;
mod added;
mod changes;
mod cli;
mod combine;
mod commit;
mod forge;
mod gh;
mod history;
mod objects;
mod other;
mod porcelain;
mod remote;
mod run;
mod traces;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use crate::added::Added;
pub use crate::changes::{
    Against, Change, ChangeKind, Changes, Extent, Line, LineKind, Lines, Part,
};
pub use crate::cli::{GitCli, REPOSITORY_VARIABLES};
pub use crate::forge::{
    Audience, Check, CheckOutcome, Discussion, Forge, ForgeError, ForgeRepository, NewPullRequest,
    PullRequest, PullRequestReview, PullRequestState, Words,
};
pub use crate::gh::GhCli;
pub use crate::other::{Source, serve_branch};
pub use crate::remote::Published;

/// The oldest git this crate works with: the first one that merges two commits
/// without a working tree, with `merge-tree --write-tree`.
pub const MINIMUM_VERSION: Version = Version {
    major: 2,
    minor: 38,
};

/// A version of git, as far as this crate looks at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// One working tree of a repository: the main one, which a clone or an
/// `init` made, or one that `git worktree add` attached to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    /// Where it is, as git records it.
    pub path: PathBuf,
    /// The commit it has checked out; empty when it has none.
    pub head: String,
    /// The branch it has checked out, by its short name. `None` when it is
    /// on no branch.
    pub branch: Option<String>,
    /// The repository has no working tree at `path`: it is a bare one.
    pub bare: bool,
    /// Protected against removal, by `git worktree lock`.
    pub locked: bool,
    /// Git no longer finds its directory, and would forget it on `prune`.
    pub prunable: bool,
}

/// What work left in a worktree, whoever did it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Traces {
    /// The last commit that was made there, rather than gone to. `None` in a
    /// worktree where none was, and once git forgot it.
    pub made: Option<String>,
    /// How many files hold what is not committed, or are not tracked.
    pub changed: u64,
    /// When one of those files, or what git keeps of the worktree, last
    /// changed. `None` when it cannot be told.
    pub touched: Option<std::time::SystemTime>,
}

/// What a new worktree checks out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checkout<'a> {
    /// A branch that exists.
    Branch(&'a str),
    /// A branch to create. It starts at `base`, any commit git can name, or
    /// at what the repository has checked out when there is none.
    NewBranch {
        name: &'a str,
        base: Option<&'a str>,
    },
    /// This commit, and no branch.
    Detached(&'a str),
}

/// What two commits make together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Combined {
    /// They go together, and these are the files, as git names a tree.
    Clean { tree: String },
    /// Both changed the same lines of these files, or as good as.
    Conflict { files: Vec<String> },
}

/// A commit, with those it was made on: one, or more for a merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub commit: String,
    pub parents: Vec<String>,
}

/// A local branch, with its last commit and how far it is from another
/// commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalBranch {
    pub name: String,
    pub commit: String,
    /// When that commit was made, in seconds since 1970.
    pub committed_at: i64,
    /// The first line of its message.
    pub subject: String,
    /// How many commits it has that the other one does not, and how many it
    /// lacks. `None` when there is no other one, or when it takes git too
    /// long to tell.
    pub apart: Option<(u64, u64)>,
}

/// The local branches of a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Branches {
    /// The one committed to last comes first.
    pub branches: Vec<LocalBranch>,
    /// How many others there are.
    pub left_out: u64,
}

/// A plain file of a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeFile {
    pub name: String,
    /// The blob that has its content.
    pub object: String,
    /// How many bytes that is.
    pub size: u64,
}

/// Where a copy of a repository is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    /// All that a push goes to, as git reads its configuration; none when
    /// what is written there is empty. They can hold a password.
    pub addresses: Vec<String>,
}

/// A path that a rule leaves out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ignored {
    pub path: String,
    /// The rule is in a file of the project, and not one that this user has
    /// for all of theirs.
    pub by_the_project: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// When it was made, in seconds since 1970; 0 when git does not tell.
    pub made_at: i64,
}

/// Whether a tag can be made with a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tagging {
    Possible,
    /// There is one of this name.
    Exists,
    /// Git allows no such name.
    NotAName,
}

/// A merge commit to make, of what [`Git::combine`] found.
#[derive(Clone, Copy, Debug)]
pub struct MergeCommit<'a> {
    pub tree: &'a str,
    /// What is merged into: its first parent.
    pub onto: &'a str,
    /// What is merged: its second one.
    pub merged: &'a str,
    pub message: &'a str,
    /// Only to know what comes next: it is not the user's, and the same trial
    /// makes the same commit.
    pub trial: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The `git` program was not found.
    #[error(
        "git is needed and was not found: it must be installed, and on the PATH of the Gypaete daemon"
    )]
    Missing,
    #[error("failed to run git")]
    Run(#[source] io::Error),
    #[error("git {MINIMUM_VERSION} or later is needed, and the one installed is {found}")]
    TooOld { found: Version },
    /// Git has no repository to work on in that directory. `said` holds its
    /// own words, which tell why: not a repository at all, or one it
    /// refuses to use.
    #[error("{} is not in a git repository: git says: {said}", directory.display())]
    NotARepository { directory: PathBuf, said: String },
    /// Git ran and refused. The message is what it said.
    #[error("git refused: {0}")]
    Refused(String),
    /// Files that git does not keep are where a commit would put its own.
    /// They are named from the top of the working tree.
    #[error(
        "{} holds {}, which git does not keep and which would be lost: move or rename {} first",
        directory.display(),
        named(files),
        if files.len() == 1 { "it" } else { "them" }
    )]
    InTheWay {
        directory: PathBuf,
        files: Vec<String>,
    },
    /// Files that were changed and not committed are among those a commit
    /// changes too.
    #[error(
        "{} has changes in {} that are not committed, and that are to be merged into: commit \
         them or put them aside first",
        directory.display(),
        named(files)
    )]
    NotCommitted {
        directory: PathBuf,
        files: Vec<String>,
    },
    /// Another machine did not answer in the time it was given.
    #[error("the remote did not answer in {} seconds", after.as_secs())]
    NoAnswer { after: Duration },
    /// A file git does not track could not be read.
    #[error("the file cannot be read")]
    Read(#[source] io::Error),
    /// Git answered something this crate cannot read.
    #[error("git answered something unexpected to `git {command}`: {answer}")]
    Unexpected { command: String, answer: String },
}

/// The most files that an error names.
const NAMED_FILES: usize = 3;

/// The first of these files, and how many there are besides.
fn named(files: &[String]) -> String {
    let first = &files[..files.len().min(NAMED_FILES)];
    match files.len() - first.len() {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// What Gypaete asks of git.
pub trait Git: Send + Sync + fmt::Debug + 'static {
    /// The worktrees of the repository `directory` is in, the main one
    /// first. `directory` can be anywhere in any of them.
    fn worktrees(&self, directory: &Path) -> Result<Vec<Worktree>, GitError>;

    /// Whether `name` could be the name of a branch.
    fn is_branch_name(&self, name: &str) -> Result<bool, GitError>;

    /// Whether the repository `directory` is in has a local branch `name`.
    fn has_branch(&self, directory: &Path, name: &str) -> Result<bool, GitError>;

    /// Attaches a worktree at `path` to the repository `directory` is in.
    /// The directory must not exist, or be empty.
    fn add_worktree(
        &self,
        directory: &Path,
        path: &Path,
        checkout: Checkout<'_>,
    ) -> Result<(), GitError>;

    /// Gives the local branch `from` of the repository `directory` is in
    /// the name `to`. A worktree that has it checked out follows. Git
    /// refuses when a branch is already called `to`.
    fn rename_branch(&self, directory: &Path, from: &str, to: &str) -> Result<(), GitError>;

    /// Deletes the worktree at `path` and makes its repository forget it.
    /// Git refuses when it holds changes that are not committed or files it
    /// does not track, unless `force` is set. Its branch stays.
    fn remove_worktree(&self, directory: &Path, path: &Path, force: bool) -> Result<(), GitError>;

    /// Deletes the local branch `name` of the repository `directory` is in.
    /// Git refuses when a worktree has it checked out, and when it has
    /// commits that neither the branch it follows nor, if it follows none,
    /// what `directory` has checked out has: nothing committed is lost.
    fn delete_branch(&self, directory: &Path, name: &str) -> Result<(), GitError>;

    /// Whether the worktree at `path` holds changes that are not committed,
    /// or files git does not track: what git refuses to remove it for.
    fn has_changes(&self, path: &Path) -> Result<bool, GitError>;

    /// What work left in the worktree at `path`.
    fn traces(&self, path: &Path) -> Result<Traces, GitError> {
        let _ = path;
        Err(GitError::Refused("this git cannot tell".to_owned()))
    }

    /// How many commits lead to `commit` and not to `base`, in the
    /// repository `directory` is in: what `base` lacks of it. Both are names
    /// of commits, as [`Worktree::head`] has them.
    fn commits_missing_from(
        &self,
        directory: &Path,
        base: &str,
        commit: &str,
    ) -> Result<u64, GitError>;

    /// Brings the branch that the working tree at `path` has checked out
    /// forward to `commit`, with its files. Git refuses, and changes
    /// nothing, when the branch has commits that `commit` does not, or when
    /// changes that are not committed there are in the way. So does a file it
    /// does not keep, even one it ignores: [`GitError::InTheWay`].
    fn fast_forward(&self, path: &Path, commit: &str) -> Result<(), GitError>;

    /// Has the working tree at `path`, which nobody works in, check out
    /// `commit` and no branch. What was changed there is lost; files git does
    /// not keep stay.
    fn move_to(&self, path: &Path, commit: &str) -> Result<(), GitError>;

    /// Whether [`Git::fast_forward`] would find something in its way at
    /// `path`: files that git does not keep, or changes that are not
    /// committed. Nothing is changed.
    fn in_the_way(&self, path: &Path, commit: &str) -> Result<(), GitError>;

    /// What two commits make together, without touching any working tree. The
    /// attributes that say how files are merged are those of `directory`.
    fn combine(&self, directory: &Path, one: &str, other: &str) -> Result<Combined, GitError>;

    /// Makes a merge commit that no branch has yet, and answers with its
    /// name. It is of the user, and signed if they have their commits signed.
    /// Git refuses when it does not know who they are.
    fn commit_merge(&self, directory: &Path, merge: MergeCommit<'_>) -> Result<String, GitError>;

    /// The commits that lead to `commit` and to none of `not`, the newest
    /// first, in the repository `directory` is in.
    fn commits_after(
        &self,
        directory: &Path,
        commit: &str,
        not: &[&str],
    ) -> Result<Vec<Made>, GitError>;

    /// The messages of the commits that lead to `commit` and to none of
    /// `not`, the newest first, in the repository `directory` is in. Merge
    /// commits are left out: what they say is git's.
    fn commit_messages(
        &self,
        directory: &Path,
        commit: &str,
        not: &[&str],
    ) -> Result<Vec<String>, GitError>;

    /// The files of a merge commit that are not as git merges its parents by
    /// itself: what was resolved by hand, and what was changed besides.
    fn resolved_in(&self, directory: &Path, merge: &str) -> Result<Vec<String>, GitError>;

    /// Ties a repository whose main working tree was moved to `directory`
    /// to its worktrees again: those that stayed where they were, and those
    /// that were moved too, which are now at `moved`.
    fn repair_worktrees(&self, directory: &Path, moved: &[PathBuf]) -> Result<(), GitError>;

    /// The last commit that both `one` and `other` come from, in the
    /// repository `directory` is in. `None` when they have none in common.
    fn common_ancestor(
        &self,
        directory: &Path,
        one: &str,
        other: &str,
    ) -> Result<Option<String>, GitError>;

    /// The commits without a parent that the branch checked out at
    /// `directory` goes back to: one, unless its history merged others.
    /// None while it has no commit at all.
    fn first_commits(&self, directory: &Path) -> Result<Vec<String>, GitError>;

    /// The files that changed since the commit `from` in the working tree at
    /// `path`, and how much of each: no more than `most` of them.
    fn changes(
        &self,
        path: &Path,
        from: &str,
        against: Against<'_>,
        most: usize,
    ) -> Result<Changes, GitError>;

    /// The lines that changed in `file`, one of those [`Git::changes`] told
    /// of for the same `from` and `against`, with a few of those around
    /// them. There are none for a file that is not made of lines, and for one
    /// that only has another name or another mode.
    ///
    /// No more is read than `part` asks for: the rest is asked for with
    /// another part, which reads what is passed over again.
    fn changed_lines(
        &self,
        path: &Path,
        from: &str,
        against: Against<'_>,
        file: &Change,
        part: Part,
    ) -> Result<Lines, GitError>;

    /// Where each local branch of the repository `directory` is in goes when
    /// it is pushed, and what was there when git last heard of it. No other
    /// machine is asked. Empty without a remote.
    fn published(&self, directory: &Path) -> Result<Vec<Published>, GitError>;

    /// Sends a local branch to the one of the same name on its remote, and
    /// nothing else, whatever `push.default` says. A branch that followed
    /// none follows that one from then on. Git refuses when the remote has
    /// commits that the branch does not: nothing is overwritten.
    ///
    /// With a `commit`, by its full name, that one is sent, and not what the
    /// branch became since.
    fn push(
        &self,
        directory: &Path,
        branch: &Published,
        commit: Option<&str>,
    ) -> Result<(), GitError>;

    /// Asks the remotes of the repository `directory` is in what they have.
    /// Only what git remembers of them changes: no branch, no file, and not
    /// `FETCH_HEAD` either. Answers whether that changed.
    ///
    /// Unless the user is there to answer (`attended`), nothing that would
    /// ask for a password on the screen is allowed to.
    fn fetch(&self, directory: &Path, attended: bool) -> Result<bool, GitError>;

    /// Fetches the branch `branch` of the same repository on another
    /// computer into the reference `into`, whatever that one had. Nothing
    /// else changes: no branch, no tag, no file. Answers with the commit it
    /// has now.
    fn fetch_from(
        &self,
        directory: &Path,
        from: &Source,
        branch: &str,
        into: &str,
    ) -> Result<String, GitError> {
        let _ = (directory, from, branch, into);
        Err(GitError::Refused("this git cannot fetch".to_owned()))
    }

    /// The references under `under`, such as `refs/gypaete/`, each with its
    /// commit.
    fn references(&self, directory: &Path, under: &str) -> Result<Vec<(String, String)>, GitError> {
        let _ = (directory, under);
        Ok(Vec::new())
    }

    /// Has the reference `name` name `commit`, which the repository has.
    fn set_reference(&self, directory: &Path, name: &str, commit: &str) -> Result<(), GitError> {
        let _ = (directory, name, commit);
        Err(GitError::Refused(
            "this git cannot write references".to_owned(),
        ))
    }

    /// Commits the files at `paths` in the working tree at `path`, as they
    /// are on the disk, with `message`: new ones, changed ones and deleted
    /// ones, and nothing else the index holds. The paths are from the top of
    /// the working tree, and none of them is a pattern. Hooks, signing and
    /// identity are those of the configuration; nothing can ask on a
    /// terminal.
    fn commit(&self, path: &Path, paths: &[&Path], message: &str) -> Result<(), GitError>;

    /// The local branches of the repository `directory` is in, the one
    /// committed to last first, no more than `most` of them, and how far
    /// each is from the commit `base`. Without a base, it is not told, nor for
    /// all of them where an old git has to go through a long history once for
    /// each.
    fn branches(&self, directory: &Path, base: &str, most: usize) -> Result<Branches, GitError> {
        let _ = (directory, base, most);
        Err(GitError::Refused(
            "this git cannot list branches".to_owned(),
        ))
    }

    /// How many commits lead to `commit`, itself included.
    fn count_commits(&self, directory: &Path, commit: &str) -> Result<u64, GitError> {
        let _ = (directory, commit);
        Err(GitError::Refused("this git cannot count".to_owned()))
    }

    /// How many commits of the local branches were made on each of the last
    /// `days` days, as the clock of this computer has them. The last one is
    /// today.
    fn commits_by_day(&self, directory: &Path, days: usize) -> Result<Vec<u32>, GitError> {
        let _ = (directory, days);
        Err(GitError::Refused("this git cannot count".to_owned()))
    }

    /// What `commit` has at each of `paths`, given from the top of its
    /// tree: the object of each that is there, by its path, in the order of
    /// git. A folder is its tree, a file its blob.
    fn entries(
        &self,
        directory: &Path,
        commit: &str,
        paths: &[&str],
    ) -> Result<Vec<(String, String)>, GitError> {
        let _ = (directory, commit, paths);
        Err(GitError::Refused("this git cannot read trees".to_owned()))
    }

    /// The tree that each of `commits` has at `path`, from the top of its
    /// files; `None` where there is no folder.
    fn trees(
        &self,
        directory: &Path,
        commits: &[&str],
        path: &str,
    ) -> Result<Vec<Option<String>>, GitError> {
        let _ = (directory, commits, path);
        Err(GitError::Refused("this git cannot read trees".to_owned()))
    }

    /// The plain files right in a tree, without those of its folders.
    fn files(&self, directory: &Path, tree: &str) -> Result<Vec<TreeFile>, GitError> {
        let _ = (directory, tree);
        Err(GitError::Refused("this git cannot read trees".to_owned()))
    }

    /// The names of all that is right in a tree, or in that of a commit:
    /// folders and links as well.
    fn names(&self, directory: &Path, tree: &str) -> Result<Vec<String>, GitError> {
        let _ = (directory, tree);
        Err(GitError::Refused("this git cannot read trees".to_owned()))
    }

    /// The contents of several blobs, in the same order.
    fn blobs(&self, directory: &Path, objects: &[&str]) -> Result<Vec<Vec<u8>>, GitError> {
        let _ = (directory, objects);
        Err(GitError::Refused("this git cannot read blobs".to_owned()))
    }

    /// The content of a blob.
    fn blob(&self, directory: &Path, object: &str) -> Result<Vec<u8>, GitError> {
        let _ = (directory, object);
        Err(GitError::Refused("this git cannot read blobs".to_owned()))
    }

    /// Makes `to` a repository of its own that has the objects of the one
    /// at `from` without copying them, with nothing checked out. What git
    /// keeps of it is in `git_dir`, and `to` has a `.git` file that says so,
    /// as a worktree has.
    fn clone_shared(&self, from: &Path, to: &Path, git_dir: &Path) -> Result<(), GitError> {
        let _ = (from, to, git_dir);
        Err(GitError::Refused("this git cannot clone".to_owned()))
    }

    /// The same git, which refuses to read what is not on this computer: in
    /// a clone that left some of it out, git fetches it when it is read.
    /// `None` where there is no such git.
    fn without_network(&self) -> Option<Box<dyn Git>> {
        None
    }

    /// The copies of the repository that `directory` knows. None of them is
    /// asked anything.
    fn remotes(&self, directory: &Path) -> Result<Vec<Remote>, GitError> {
        let _ = directory;
        Err(GitError::Refused("this git cannot list remotes".to_owned()))
    }

    /// Those of `paths`, given from `directory`, that git is told to leave
    /// out. They do not have to exist.
    fn ignored(&self, directory: &Path, paths: &[&str]) -> Result<Vec<Ignored>, GitError> {
        let _ = (directory, paths);
        Err(GitError::Refused(
            "this git cannot tell what is ignored".to_owned(),
        ))
    }

    /// The tags of `commit` and of what leads to it, or all of them, the last
    /// one made first, no more than `most` of them.
    fn tags(
        &self,
        directory: &Path,
        commit: Option<&str>,
        most: usize,
    ) -> Result<Vec<Tag>, GitError> {
        let _ = (directory, commit, most);
        Err(GitError::Refused("this git cannot list tags".to_owned()))
    }

    /// How many of the commits that lead to `commit`, itself included, are in
    /// no branch of a remote, as far as git heard of it.
    fn unpublished(&self, directory: &Path, commit: &str, remote: &str) -> Result<u64, GitError> {
        let _ = (directory, commit, remote);
        Err(GitError::Refused("this git cannot count".to_owned()))
    }

    /// The first lines of the messages of the commits that lead to `commit`
    /// and not to `since`, the newest first, no more than `most` of them and
    /// without the merges.
    fn subjects(
        &self,
        directory: &Path,
        commit: &str,
        since: Option<&str>,
        most: usize,
    ) -> Result<Vec<String>, GitError> {
        let _ = (directory, commit, since, most);
        Err(GitError::Refused("this git cannot read commits".to_owned()))
    }

    /// The branch that a remote says is its main one, as of when it was
    /// cloned. `None` when git was not told.
    fn main_branch(&self, directory: &Path, remote: &str) -> Result<Option<String>, GitError> {
        let _ = (directory, remote);
        Err(GitError::Refused("this git cannot read refs".to_owned()))
    }

    /// Whether a tag can have this name, and is not there yet.
    fn can_tag(&self, directory: &Path, name: &str) -> Result<Tagging, GitError> {
        let _ = (directory, name);
        Err(GitError::Refused("this git cannot read tags".to_owned()))
    }

    /// Marks `commit` with a tag that holds `message`, on this computer only.
    /// Signing and identity are those of the configuration; nothing can ask
    /// on a terminal.
    fn tag(
        &self,
        directory: &Path,
        name: &str,
        commit: &str,
        message: &str,
    ) -> Result<(), GitError> {
        let _ = (directory, name, commit, message);
        Err(GitError::Refused("this git cannot tag".to_owned()))
    }

    /// What runs on this computer before a push is sent, if anything does:
    /// the path of the hook, or its name in the configuration.
    fn push_hook(&self, directory: &Path) -> Result<Option<String>, GitError> {
        let _ = directory;
        Err(GitError::Refused("this git cannot find hooks".to_owned()))
    }

    /// Sends a tag to a remote, with the commits it leads to that are not
    /// there, and nothing else whatever the configuration adds to a push. It
    /// is given up when the other machine does not answer.
    fn push_tag(&self, directory: &Path, remote: &str, name: &str) -> Result<(), GitError> {
        let _ = (directory, remote, name);
        Err(GitError::Refused("this git cannot push".to_owned()))
    }

    /// What `remote` lacks of the commits that lead to `commit`, as far as
    /// git heard of it: names of commits, as `git log` takes them, that
    /// stand for exactly those. Nothing when it has them all.
    fn not_on(
        &self,
        directory: &Path,
        commit: &str,
        remote: &str,
    ) -> Result<Vec<String>, GitError> {
        let _ = (directory, commit, remote);
        Err(GitError::Refused("this git knows no remote".to_owned()))
    }

    /// Tells `each` of what is added by the commits that `commits` stands
    /// for, with the commit that adds it: `git log` is given them as they
    /// are. It is given up after `within`.
    fn added(
        &self,
        directory: &Path,
        commits: &[String],
        within: Duration,
        each: &mut dyn FnMut(&str, Added<'_>),
    ) -> Result<(), GitError> {
        let _ = (directory, commits, within, each);
        Err(GitError::Refused("this git cannot read changes".to_owned()))
    }
}
