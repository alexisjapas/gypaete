//! [`Git`] by running the `git` program.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use crate::{
    Added, Against, Branches, Change, Changes, Checkout, Combined, Git, GitError, Ignored, Lines,
    MINIMUM_VERSION, Made, MergeCommit, Part, Published, Remote, Source, Tag, Tagging, Traces,
    TreeFile, Version, Worktree, porcelain,
};

/// Variables that point git at a repository. Whoever started the daemon may
/// have had them set, as a git hook does: git must look at the directory it
/// is given, not at theirs.
pub const REPOSITORY_VARIABLES: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// The most of git's own words that an error carries.
const SAID_CHARACTERS: usize = 600;

/// The user's `git` program.
#[derive(Clone, Debug)]
pub struct GitCli {
    program: PathBuf,
    env: Vec<(OsString, OsString)>,
    /// The version that was found recent enough. Only a success is
    /// remembered: a git that is installed or upgraded later is found
    /// without restarting anything.
    version: OnceLock<Version>,
}

impl Default for GitCli {
    fn default() -> Self {
        Self::new("git")
    }
}

impl GitCli {
    /// `program` is looked for on the `PATH` unless it is a path.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            env: Vec::new(),
            version: OnceLock::new(),
        }
    }

    /// Sets a variable for every git this runs. Tests use it to keep the
    /// configuration of whoever runs them out of the way.
    #[must_use]
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    pub(crate) fn command(&self, directory: Option<&Path>) -> Command {
        let mut command = Command::new(&self.program);
        for variable in REPOSITORY_VARIABLES {
            command.env_remove(variable);
        }
        command
            // Nobody is there to answer a question.
            .env("GIT_TERMINAL_PROMPT", "0")
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null());
        match directory {
            Some(directory) => command.arg("-C").arg(directory),
            // What is asked of git itself, and of no repository, must not
            // depend on where this process happens to be: that directory
            // may be a repository, or may no longer exist.
            None => command.current_dir("/"),
        };
        command
    }

    pub(crate) fn run(&self, mut command: Command) -> Result<Output, GitError> {
        command.output().map_err(not_run)
    }

    pub(crate) fn spawn(&self, mut command: Command) -> Result<Child, GitError> {
        command.spawn().map_err(not_run)
    }

    /// Runs git in `directory`, once its version is known to be one this
    /// crate can read.
    pub(crate) fn git<I, S>(&self, directory: Option<&Path>, args: I) -> Result<Output, GitError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.check_version()?;
        let mut command = self.command(directory);
        command.args(args);
        self.run(command)
    }

    /// Refuses a git this crate cannot read. Returns its version.
    pub(crate) fn check_version(&self) -> Result<Version, GitError> {
        if let Some(version) = self.version.get() {
            return Ok(*version);
        }
        let mut command = self.command(None);
        command.arg("--version");
        let output = self.run(command)?;
        let found =
            porcelain::version(&output.stdout).ok_or_else(|| unexpected("--version", &output))?;
        if found < MINIMUM_VERSION {
            return Err(GitError::TooOld { found });
        }
        Ok(*self.version.get_or_init(|| found))
    }
}

fn not_run(error: io::Error) -> GitError {
    match error.kind() {
        io::ErrorKind::NotFound => GitError::Missing,
        _ => GitError::Run(error),
    }
}

impl Git for GitCli {
    fn worktrees(&self, directory: &Path) -> Result<Vec<Worktree>, GitError> {
        let output = self.git(Some(directory), ["worktree", "list", "--porcelain", "-z"])?;
        if !output.status.success() {
            // Whatever the reason, there is no repository to work on there.
            // Git's own words say which it is.
            return Err(GitError::NotARepository {
                directory: directory.to_owned(),
                said: said(&output.stderr),
            });
        }
        porcelain::worktrees(&output.stdout)
            .ok_or_else(|| unexpected("worktree list --porcelain -z", &output))
    }

    fn is_branch_name(&self, name: &str) -> Result<bool, GitError> {
        // Git reads a name that starts with a dash as an option, and such a
        // name is not valid anyway.
        if name.is_empty() || name.starts_with('-') {
            return Ok(false);
        }
        let output = self.git(None, ["check-ref-format", "--branch", name])?;
        // Git answers with the name it understood. A shorthand such as
        // `@{-1}`, which it would answer with the branch it stands for if
        // it were run from a repository, is not a name.
        Ok(output.status.success() && output.stdout.strip_suffix(b"\n") == Some(name.as_bytes()))
    }

    fn has_branch(&self, directory: &Path, name: &str) -> Result<bool, GitError> {
        let reference = format!("refs/heads/{name}");
        let output = self.git(
            Some(directory),
            ["show-ref", "--verify", "--quiet", &reference],
        )?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(GitError::Refused(said(&output.stderr))),
        }
    }

    fn add_worktree(
        &self,
        directory: &Path,
        path: &Path,
        checkout: Checkout<'_>,
    ) -> Result<(), GitError> {
        let mut args: Vec<&OsStr> = vec!["worktree".as_ref(), "add".as_ref()];
        let commit = match checkout {
            Checkout::Branch(name) => Some(name),
            Checkout::NewBranch { name, base } => {
                args.extend(["-b".as_ref(), OsStr::new(name)]);
                base
            }
            Checkout::Detached(commit) => {
                args.push("--detach".as_ref());
                Some(commit)
            }
        };
        // What follows is a path and a commit, whatever they start with.
        args.extend(["--".as_ref(), path.as_os_str()]);
        args.extend(commit.map(OsStr::new));
        let output = self.git(Some(directory), args)?;
        refusal(&output)
    }

    fn rename_branch(&self, directory: &Path, from: &str, to: &str) -> Result<(), GitError> {
        // What follows is two names, whatever they start with.
        let output = self.git(Some(directory), ["branch", "--move", "--", from, to])?;
        refusal(&output)
    }

    fn delete_branch(&self, directory: &Path, name: &str) -> Result<(), GitError> {
        // What follows is a name, whatever it starts with.
        let args = ["branch", "--delete", "--quiet", "--", name];
        let output = self.git(Some(directory), args)?;
        refusal(&output)
    }

    fn remove_worktree(&self, directory: &Path, path: &Path, force: bool) -> Result<(), GitError> {
        let mut args: Vec<&OsStr> = vec!["worktree".as_ref(), "remove".as_ref()];
        if force {
            args.push("--force".as_ref());
        }
        args.extend(["--".as_ref(), path.as_os_str()]);
        let output = self.git(Some(directory), args)?;
        refusal(&output)
    }

    fn has_changes(&self, path: &Path) -> Result<bool, GitError> {
        // What `git worktree remove` looks at.
        let output = self.git(
            Some(path),
            // Status would otherwise write what it learned to the index,
            // under a lock that a program working there may want.
            [
                "--no-optional-locks",
                "status",
                "--porcelain",
                "--ignore-submodules=none",
            ],
        )?;
        refusal(&output)?;
        Ok(!output.stdout.is_empty())
    }

    fn traces(&self, path: &Path) -> Result<Traces, GitError> {
        self.find_traces(path)
    }

    fn commits_missing_from(
        &self,
        directory: &Path,
        base: &str,
        commit: &str,
    ) -> Result<u64, GitError> {
        let range = format!("{base}..{commit}");
        // Two names of commits, whatever they start with, and no path.
        let args = ["rev-list", "--count", "--end-of-options", &range, "--"];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|count| count.trim_end().parse().ok())
            .ok_or_else(|| unexpected("rev-list --count", &output))
    }

    fn fast_forward(&self, path: &Path, commit: &str) -> Result<(), GitError> {
        // What the user did not commit is not put aside, whatever they
        // configured: it could come back in conflict.
        let args = [
            "merge",
            "--ff-only",
            "--no-autostash",
            // Git would replace a file it ignores, such as a `.env`, without
            // a word.
            "--no-overwrite-ignore",
            "--quiet",
            "--end-of-options",
            commit,
        ];
        self.check_version()?;
        let mut command = self.command(Some(path));
        // What it says is looked at below: it is not to be translated.
        command.args(args).env("LANGUAGE", "C");
        let output = self.run(command)?;
        let files = in_the_way(&output.stderr);
        if output.status.success() || files.is_empty() {
            return refusal(&output);
        }
        Err(GitError::InTheWay {
            directory: path.to_owned(),
            files,
        })
    }

    fn move_to(&self, path: &Path, commit: &str) -> Result<(), GitError> {
        let args = ["checkout", "--quiet", "--force", "--detach", commit, "--"];
        let output = self.git(Some(path), args)?;
        refusal(&output)
    }

    fn in_the_way(&self, path: &Path, commit: &str) -> Result<(), GitError> {
        self.find_in_the_way(path, commit)
    }

    fn combine(&self, directory: &Path, one: &str, other: &str) -> Result<Combined, GitError> {
        self.combine_commits(directory, one, other)
    }

    fn commit_merge(&self, directory: &Path, merge: MergeCommit<'_>) -> Result<String, GitError> {
        self.write_merge(directory, merge)
    }

    fn commits_after(
        &self,
        directory: &Path,
        commit: &str,
        not: &[&str],
    ) -> Result<Vec<Made>, GitError> {
        self.list_commits_after(directory, commit, not)
    }

    fn commit_messages(
        &self,
        directory: &Path,
        commit: &str,
        not: &[&str],
    ) -> Result<Vec<String>, GitError> {
        self.list_commit_messages(directory, commit, not)
    }

    fn resolved_in(&self, directory: &Path, merge: &str) -> Result<Vec<String>, GitError> {
        self.list_resolved(directory, merge)
    }

    fn repair_worktrees(&self, directory: &Path, moved: &[PathBuf]) -> Result<(), GitError> {
        let mut args: Vec<&OsStr> = vec!["worktree".as_ref(), "repair".as_ref(), "--".as_ref()];
        args.extend(moved.iter().map(|path| path.as_os_str()));
        let output = self.git(Some(directory), args)?;
        refusal(&output)
    }

    fn common_ancestor(
        &self,
        directory: &Path,
        one: &str,
        other: &str,
    ) -> Result<Option<String>, GitError> {
        self.find_common_ancestor(directory, one, other)
    }

    fn first_commits(&self, directory: &Path) -> Result<Vec<String>, GitError> {
        self.find_first_commits(directory)
    }

    fn changes(
        &self,
        path: &Path,
        from: &str,
        against: Against<'_>,
        most: usize,
    ) -> Result<Changes, GitError> {
        self.list_changes(path, from, against, most)
    }

    fn changed_lines(
        &self,
        path: &Path,
        from: &str,
        against: Against<'_>,
        file: &Change,
        part: Part,
    ) -> Result<Lines, GitError> {
        self.read_changed_lines(path, from, against, file, part)
    }

    fn published(&self, directory: &Path) -> Result<Vec<Published>, GitError> {
        self.list_published(directory)
    }

    fn push(
        &self,
        directory: &Path,
        branch: &Published,
        commit: Option<&str>,
    ) -> Result<(), GitError> {
        self.push_branch(directory, branch, commit)
    }

    fn fetch(&self, directory: &Path, attended: bool) -> Result<bool, GitError> {
        self.fetch_remotes(directory, attended)
    }

    fn fetch_from(
        &self,
        directory: &Path,
        from: &Source,
        branch: &str,
        into: &str,
    ) -> Result<String, GitError> {
        self.fetch_one(directory, from, branch, into)
    }

    fn references(&self, directory: &Path, under: &str) -> Result<Vec<(String, String)>, GitError> {
        self.list_references(directory, under)
    }

    fn set_reference(&self, directory: &Path, name: &str, commit: &str) -> Result<(), GitError> {
        self.write_reference(directory, name, commit)
    }

    fn not_on(
        &self,
        directory: &Path,
        commit: &str,
        remote: &str,
    ) -> Result<Vec<String>, GitError> {
        self.list_not_on(directory, commit, remote)
    }

    fn added(
        &self,
        directory: &Path,
        commits: &[String],
        within: Duration,
        each: &mut dyn FnMut(&str, Added<'_>),
    ) -> Result<(), GitError> {
        self.read_added(directory, commits, within, each)
    }

    fn commit(&self, path: &Path, paths: &[&Path], message: &str) -> Result<(), GitError> {
        self.commit_paths(path, paths, message)
    }

    fn branches(&self, directory: &Path, base: &str, most: usize) -> Result<Branches, GitError> {
        self.list_branches(directory, base, most)
    }

    fn count_commits(&self, directory: &Path, commit: &str) -> Result<u64, GitError> {
        self.count_commits_of(directory, commit)
    }

    fn commits_by_day(&self, directory: &Path, days: usize) -> Result<Vec<u32>, GitError> {
        self.count_by_day(directory, days)
    }

    fn entries(
        &self,
        directory: &Path,
        commit: &str,
        paths: &[&str],
    ) -> Result<Vec<(String, String)>, GitError> {
        let mut args: Vec<&str> = vec![
            "ls-tree",
            "-z",
            "--full-tree",
            "--end-of-options",
            commit,
            "--",
        ];
        // With its slash, a folder would be listed by what is in it.
        args.extend(paths.iter().map(|path| path.trim_end_matches('/')));
        let output = self.git(Some(directory), &args)?;
        refusal(&output)?;
        let mut entries = Vec::new();
        for entry in output.stdout.split(|byte| *byte == 0) {
            if entry.is_empty() {
                continue;
            }
            // "<mode> <type> <object>\t<path>"
            let entry = String::from_utf8_lossy(entry);
            let (about, path) = entry
                .split_once('\t')
                .ok_or_else(|| unexpected("ls-tree", &output))?;
            let object = about
                .split(' ')
                .nth(2)
                .ok_or_else(|| unexpected("ls-tree", &output))?;
            entries.push((path.to_owned(), object.to_owned()));
        }
        Ok(entries)
    }

    fn trees(
        &self,
        directory: &Path,
        commits: &[&str],
        path: &str,
    ) -> Result<Vec<Option<String>>, GitError> {
        self.trees_at(directory, commits, path)
    }

    fn files(&self, directory: &Path, tree: &str) -> Result<Vec<TreeFile>, GitError> {
        self.files_of(directory, tree)
    }

    fn names(&self, directory: &Path, tree: &str) -> Result<Vec<String>, GitError> {
        self.names_in(directory, tree)
    }

    fn blobs(&self, directory: &Path, objects: &[&str]) -> Result<Vec<Vec<u8>>, GitError> {
        self.blobs_of(directory, objects)
    }

    fn blob(&self, directory: &Path, object: &str) -> Result<Vec<u8>, GitError> {
        let output = self.git(Some(directory), ["cat-file", "blob", object])?;
        refusal(&output)?;
        Ok(output.stdout)
    }

    fn clone_shared(&self, from: &Path, to: &Path, git_dir: &Path) -> Result<(), GitError> {
        let mut command = self.command(None);
        command
            .args(["clone", "--quiet", "--shared", "--no-checkout"])
            .arg("--separate-git-dir")
            .arg(git_dir)
            .arg("--")
            .arg(from)
            .arg(to);
        self.check_version()?;
        let output = self.run(command)?;
        refusal(&output)
    }

    fn without_network(&self) -> Option<Box<dyn Git>> {
        // One before 2.45 does not know it, and reads as before.
        Some(Box::new(self.clone().env("GIT_NO_LAZY_FETCH", "1")))
    }

    fn remotes(&self, directory: &Path) -> Result<Vec<Remote>, GitError> {
        self.list_remotes(directory)
    }

    fn ignored(&self, directory: &Path, paths: &[&str]) -> Result<Vec<Ignored>, GitError> {
        self.ignored_of(directory, paths)
    }

    fn tags(
        &self,
        directory: &Path,
        commit: Option<&str>,
        most: usize,
    ) -> Result<Vec<Tag>, GitError> {
        self.list_tags(directory, commit, most)
    }

    fn unpublished(&self, directory: &Path, commit: &str, remote: &str) -> Result<u64, GitError> {
        self.count_unpublished(directory, commit, remote)
    }

    fn subjects(
        &self,
        directory: &Path,
        commit: &str,
        since: Option<&str>,
        most: usize,
    ) -> Result<Vec<String>, GitError> {
        self.read_subjects(directory, commit, since, most)
    }

    fn main_branch(&self, directory: &Path, remote: &str) -> Result<Option<String>, GitError> {
        self.find_main_branch(directory, remote)
    }

    fn can_tag(&self, directory: &Path, name: &str) -> Result<Tagging, GitError> {
        // Git reads a name that starts with a dash as an option.
        if name.is_empty() || name.starts_with('-') {
            return Ok(Tagging::NotAName);
        }
        let reference = format!("refs/tags/{name}");
        let named = self.git(None, ["check-ref-format", &reference])?;
        if !named.status.success() {
            return Ok(Tagging::NotAName);
        }
        let args = ["show-ref", "--verify", "--quiet", &reference];
        let output = self.git(Some(directory), args)?;
        match output.status.code() {
            Some(0) => Ok(Tagging::Exists),
            Some(1) => Ok(Tagging::Possible),
            _ => Err(GitError::Refused(said(&output.stderr))),
        }
    }

    fn tag(
        &self,
        directory: &Path,
        name: &str,
        commit: &str,
        message: &str,
    ) -> Result<(), GitError> {
        // A line of the message that starts with `#` is no remark.
        let how = ["tag", "--annotate", "--cleanup=whitespace", "--message"];
        let what = [message, "--", name, commit];
        let output = self.git(Some(directory), how.iter().chain(&what))?;
        refusal(&output)
    }

    fn push_hook(&self, directory: &Path) -> Result<Option<String>, GitError> {
        self.find_push_hook(directory)
    }

    fn push_tag(&self, directory: &Path, remote: &str, name: &str) -> Result<(), GitError> {
        self.send_tag(directory, remote, name)
    }
}

pub(crate) fn refusal(output: &Output) -> Result<(), GitError> {
    if output.status.success() {
        Ok(())
    } else {
        Err(GitError::Refused(said(&output.stderr)))
    }
}

pub(crate) fn unexpected(command: &str, output: &Output) -> GitError {
    let answer = if output.stdout.is_empty() {
        &output.stderr
    } else {
        &output.stdout
    };
    GitError::Unexpected {
        command: command.to_owned(),
        answer: said(answer),
    }
}

/// The files that git says it does not keep and would have replaced, or the
/// directories that hold some. None when it refused for another reason, or
/// says it in words that are not known here.
fn in_the_way(written: &[u8]) -> Vec<String> {
    let written = String::from_utf8_lossy(written);
    let mut files = Vec::new();
    let mut listing = false;
    for line in written.lines() {
        match line.strip_prefix('\t') {
            Some(file) if listing => {
                files.push(file.chars().filter(|ch| !ch.is_control()).collect());
            }
            Some(_) => {}
            None => {
                listing = line.contains("untracked working tree files would be overwritten")
                    || line.contains("would lose untracked files in them");
            }
        }
    }
    files
}

/// What git wrote, on one line and of a bounded length: its lines joined,
/// without the hints it adds for someone at a terminal, and without the
/// prefix that says how serious it is.
pub(crate) fn said(written: &[u8]) -> String {
    let written = String::from_utf8_lossy(written);
    let mut said = String::new();
    for line in written.lines() {
        let line = line.trim();
        let line = ["fatal: ", "error: "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
            .unwrap_or(line);
        if line.is_empty() || line.starts_with("hint:") {
            continue;
        }
        if !said.is_empty() {
            said.push_str("; ");
        }
        said.extend(line.chars().filter(|ch| !ch.is_control()));
    }
    if said.is_empty() {
        return "nothing".to_owned();
    }
    if said.chars().count() > SAID_CHARACTERS {
        said = said.chars().take(SAID_CHARACTERS - 1).collect();
        said.push('…');
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_git_says_is_put_on_one_line() {
        assert_eq!(
            said(b"fatal: 'x' contains modified or untracked files, use --force to delete it\n"),
            "'x' contains modified or untracked files, use --force to delete it"
        );
        assert_eq!(
            said(
                b"Preparing worktree (new branch 'a')\nfatal: invalid reference: nowhere\n\
                  hint: try something else\n\n"
            ),
            "Preparing worktree (new branch 'a'); invalid reference: nowhere"
        );
        assert_eq!(
            said(b"error: one\twith a tab\r\n"),
            "one\twith a tab".replace('\t', "")
        );
        assert_eq!(said(b""), "nothing");
        assert_eq!(said(b"hint: only a hint\n"), "nothing");

        let long = "x".repeat(2 * SAID_CHARACTERS);
        let cut = said(long.as_bytes());
        assert_eq!(cut.chars().count(), SAID_CHARACTERS);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn files_in_the_way_are_told_from_other_refusals() {
        // As git 2.56.1 says them, with every kind at once.
        let written = b"error: Your local changes to the following files would be overwritten \
            by merge:\n\tREADME\nPlease commit your changes or stash them before you merge.\n\
            error: Updating the following directories would lose untracked files in them:\n\
            \tout\n\n\
            error: The following untracked working tree files would be overwritten by merge:\n\
            \t.env\n\ta b.log\nPlease move or remove them before you merge.\nAborting\n";
        assert_eq!(in_the_way(written), ["out", ".env", "a b.log"]);
        assert!(in_the_way(b"fatal: Not possible to fast-forward, aborting.\n").is_empty());

        let told = |files: &[&str]| {
            let error = GitError::InTheWay {
                directory: "/app".into(),
                files: files.iter().map(|file| (*file).to_owned()).collect(),
            };
            error.to_string()
        };
        assert_eq!(
            told(&[".env"]),
            "/app holds .env, which git does not keep and which would be lost: \
             move or rename it first"
        );
        assert_eq!(
            told(&["a", "b", "c", "d", "e"]),
            "/app holds a, b, c and 2 more, which git does not keep and which would be lost: \
             move or rename them first"
        );
    }

    #[test]
    fn a_git_that_is_not_there_is_said_to_be_missing() {
        let git = GitCli::new("/nowhere/at/all/git");
        assert!(matches!(
            git.worktrees(Path::new("/")),
            Err(GitError::Missing)
        ));
        assert!(matches!(git.is_branch_name("main"), Err(GitError::Missing)));
    }
}
