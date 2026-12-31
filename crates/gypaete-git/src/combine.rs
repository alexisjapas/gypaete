//! Putting commits together apart from any working tree (ADR 0044).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::cli::{GitCli, refusal, said, unexpected};
use crate::{Against, ChangeKind, Combined, Git, GitError, Made, MergeCommit};

/// Who makes the commits of a trial, and when: always the same, so that the
/// same trial makes the same commits, and nothing piles up.
const TRIAL: [(&str, &str); 6] = [
    ("GIT_AUTHOR_NAME", "Gypaete"),
    ("GIT_AUTHOR_EMAIL", "trial@gypaete.invalid"),
    ("GIT_AUTHOR_DATE", "@0 +0000"),
    ("GIT_COMMITTER_NAME", "Gypaete"),
    ("GIT_COMMITTER_EMAIL", "trial@gypaete.invalid"),
    ("GIT_COMMITTER_DATE", "@0 +0000"),
];

impl GitCli {
    pub(crate) fn combine_commits(
        &self,
        directory: &Path,
        one: &str,
        other: &str,
    ) -> Result<Combined, GitError> {
        // Git answers for a commit it does not have as it does for a
        // conflict: that one is there is asked first.
        for commit in [one, other] {
            let name = format!("{commit}^{{commit}}");
            let args = [
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &name,
            ];
            if !self.git(Some(directory), args)?.status.success() {
                return Err(GitError::Refused(format!("there is no commit {commit}")));
            }
        }
        let args = [
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            one,
            other,
        ];
        let output = self.git(Some(directory), args)?;
        let mut answer = output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned());
        let tree = answer.next().filter(|tree| {
            tree.len() >= 40 && tree.bytes().all(|character| character.is_ascii_hexdigit())
        });
        match (output.status.code(), tree) {
            (Some(0), Some(tree)) => Ok(Combined::Clean { tree }),
            (Some(1), Some(_)) => Ok(Combined::Conflict {
                files: answer.collect(),
            }),
            (Some(0), None) => Err(unexpected("merge-tree --write-tree", &output)),
            _ => Err(GitError::Refused(said(&output.stderr))),
        }
    }

    pub(crate) fn write_merge(
        &self,
        directory: &Path,
        merge: MergeCommit<'_>,
    ) -> Result<String, GitError> {
        let mut args = vec!["commit-tree", "-p", merge.onto, "-p", merge.merged];
        // It does not look at this setting by itself.
        if !merge.trial && self.signs_commits(directory)? {
            args.push("-S");
        }
        args.extend(["-m", merge.message, merge.tree]);
        self.check_version()?;
        let mut command = self.command(Some(directory));
        command.args(args);
        if merge.trial {
            command.envs(TRIAL);
        }
        let output = self.run(command)?;
        refusal(&output)?;
        let commit = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if commit.is_empty() {
            return Err(unexpected("commit-tree", &output));
        }
        Ok(commit)
    }

    /// Whether the user has every commit they make signed.
    fn signs_commits(&self, directory: &Path) -> Result<bool, GitError> {
        let args = ["config", "--type=bool", "--get", "commit.gpgSign"];
        let output = self.git(Some(directory), args)?;
        Ok(output.status.success() && output.stdout.trim_ascii() == b"true")
    }

    pub(crate) fn list_commits_after(
        &self,
        directory: &Path,
        commit: &str,
        not: &[&str],
    ) -> Result<Vec<Made>, GitError> {
        let not: Vec<String> = not.iter().map(|other| format!("^{other}")).collect();
        let mut args = vec!["rev-list", "--parents", "--end-of-options", commit];
        args.extend(not.iter().map(String::as_str));
        args.push("--");
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        Ok(answer
            .lines()
            .filter_map(|line| {
                let mut commits = line.split_whitespace().map(str::to_owned);
                Some(Made {
                    commit: commits.next()?,
                    parents: commits.collect(),
                })
            })
            .collect())
    }

    pub(crate) fn list_commit_messages(
        &self,
        directory: &Path,
        commit: &str,
        not: &[&str],
    ) -> Result<Vec<String>, GitError> {
        let not: Vec<String> = not.iter().map(|other| format!("^{other}")).collect();
        // Each message ends with a byte that no message has.
        let mut args = vec![
            "log",
            "--no-show-signature",
            "--no-merges",
            "--format=%B%x00",
            "--end-of-options",
            commit,
        ];
        args.extend(not.iter().map(String::as_str));
        args.push("--");
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        Ok(answer
            .split('\0')
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_owned)
            .collect())
    }

    pub(crate) fn list_resolved(
        &self,
        directory: &Path,
        merge: &str,
    ) -> Result<Vec<String>, GitError> {
        // Git merges the parents again, and shows what the commit has
        // otherwise (git 2.36).
        let args = [
            "show",
            "--remerge-diff",
            "--format=",
            "--name-only",
            "-z",
            "--end-of-options",
            merge,
            "--",
        ];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let mut files: Vec<String> = output
            .stdout
            .split(|byte| *byte == 0)
            .map(|part| String::from_utf8_lossy(part).trim().to_owned())
            .filter(|part| !part.is_empty())
            .collect();
        files.sort_unstable();
        files.dedup();
        Ok(files)
    }

    pub(crate) fn find_in_the_way(&self, path: &Path, commit: &str) -> Result<(), GitError> {
        let head = self.git(
            Some(path),
            ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )?;
        refusal(&head)?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let to_come = self.changes(path, &head, Against::Commit(commit), usize::MAX)?;
        let here = self.changes(path, &head, Against::WorkingTree, usize::MAX)?;

        // What is changed here and would be there.
        let changed: HashSet<&PathBuf> = here
            .files
            .iter()
            .filter(|file| !file.untracked)
            .flat_map(|file| [Some(&file.path), file.old_path.as_ref()])
            .flatten()
            .collect();
        let named = |file: &PathBuf| file.to_string_lossy().into_owned();
        let touched = to_come
            .files
            .iter()
            .flat_map(|file| [Some(&file.path), file.old_path.as_ref()])
            .flatten();
        let mut files: Vec<String> = touched
            .filter(|file| changed.contains(file))
            .map(named)
            .collect();
        if !files.is_empty() {
            files.sort_unstable();
            files.dedup();
            return Err(GitError::NotCommitted {
                directory: path.to_owned(),
                files,
            });
        }

        // What git does not keep, ignored or not, where a new file goes. A
        // file that is where a directory goes is one that git keeps and that
        // goes away, or else it is in the way too.
        let gone: HashSet<&PathBuf> = to_come
            .files
            .iter()
            .filter_map(|file| match file.kind {
                ChangeKind::Deleted => Some(&file.path),
                ChangeKind::Renamed => file.old_path.as_ref(),
                _ => None,
            })
            .collect();
        let mut files: Vec<String> = to_come
            .files
            .iter()
            .filter(|file| matches!(file.kind, ChangeKind::Added | ChangeKind::Renamed))
            .filter_map(|file| {
                let above = file.path.ancestors().skip(1);
                let above = above.filter(|above| !above.as_os_str().is_empty());
                let in_place_of_a_directory = above.into_iter().find(|above| {
                    let there = path.join(above).symlink_metadata();
                    there.is_ok_and(|there| !there.is_dir()) && !gone.contains(&above.to_path_buf())
                });
                if let Some(above) = in_place_of_a_directory {
                    return Some(named(&above.to_path_buf()));
                }
                let there = path.join(&file.path).symlink_metadata().ok()?;
                // A directory whose files are all kept, and all go, is not.
                let kept = there.is_dir() && gone.iter().any(|gone| gone.starts_with(&file.path));
                (!kept).then(|| named(&file.path))
            })
            .collect();
        files.sort_unstable();
        files.dedup();
        if files.is_empty() {
            return Ok(());
        }
        Err(GitError::InTheWay {
            directory: path.to_owned(),
            files,
        })
    }
}
