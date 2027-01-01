//! What is on another machine: where the branches of a repository go when
//! they are pushed, and what was there when git last heard of it (ADR 0035).

use std::collections::HashMap;
use std::io::{self, Read as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::cli::{GitCli, refusal, said, unexpected};
use crate::{Git as _, GitError};

/// How long the remotes of a repository are given to say what they have. A
/// machine that is out of reach can take minutes to be known as such, and
/// one that hangs never is.
const FETCH: Duration = Duration::from_secs(120);

/// The remote that a branch goes to when nothing says which, as for git.
const DEFAULT_REMOTE: &str = "origin";

/// Where a local branch goes when it is pushed: to the branch of the same
/// name on one remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    /// The branch, by its short name.
    pub branch: String,
    pub remote: String,
    /// The commit that was there when git last heard of it. `None` when the
    /// remote had no such branch.
    pub commit: Option<String>,
    /// The branch follows another one already, this one or not.
    pub follows: bool,
}

/// One reference, as `git for-each-ref` is asked to describe it.
struct Reference<'a> {
    name: &'a str,
    commit: &'a str,
    /// The remote the user said it is pushed to, and that of the branch it
    /// follows. Empty when nothing was said.
    pushed_to: &'a str,
    follows: &'a str,
}

const REFERENCE_FORMAT: &str =
    "--format=%(refname)%00%(objectname)%00%(push:remotename)%00%(upstream:remotename)";

fn references(answer: &str) -> Option<Vec<Reference<'_>>> {
    answer
        .lines()
        .map(|line| {
            let mut fields = line.split('\0');
            Some(Reference {
                name: fields.next()?,
                commit: fields.next()?,
                pushed_to: fields.next()?,
                follows: fields.next()?,
            })
        })
        .collect()
}

/// Where each local branch goes, by what git told of all the references.
fn published(references: &[Reference<'_>], remotes: &[&str]) -> Vec<Published> {
    let there: HashMap<&str, &str> = references
        .iter()
        .filter_map(|known| Some((known.name.strip_prefix("refs/remotes/")?, known.commit)))
        .collect();
    let by_default = match remotes {
        [only] => Some(*only),
        several => several.iter().copied().find(|name| *name == DEFAULT_REMOTE),
    };
    references
        .iter()
        .filter_map(|known| {
            let branch = known.name.strip_prefix("refs/heads/")?;
            // A branch that follows a local one has `.` for a remote.
            let said = [known.pushed_to, known.follows]
                .into_iter()
                .find(|remote| !remote.is_empty() && *remote != ".");
            // An address instead of a name leaves nothing to compare with.
            let remote = match said {
                Some(remote) => remotes.contains(&remote).then_some(remote),
                None => by_default,
            }?;
            Some(Published {
                branch: branch.to_owned(),
                remote: remote.to_owned(),
                commit: there
                    .get(format!("{remote}/{branch}").as_str())
                    .map(|commit| (*commit).to_owned()),
                follows: !known.follows.is_empty(),
            })
        })
        .collect()
}

impl GitCli {
    /// What git answers when it is asked for something that can only be
    /// read, as text.
    fn read(&self, directory: &Path, args: &[&str]) -> Result<String, GitError> {
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        String::from_utf8(output.stdout.clone()).map_err(|_| unexpected(args[0], &output))
    }

    pub(crate) fn list_published(&self, directory: &Path) -> Result<Vec<Published>, GitError> {
        let remotes = self.read(directory, &["remote"])?;
        let remotes: Vec<&str> = remotes.lines().collect();
        if remotes.is_empty() {
            return Ok(Vec::new());
        }
        let args = [
            "for-each-ref",
            REFERENCE_FORMAT,
            "refs/heads",
            "refs/remotes",
        ];
        let answer = self.read(directory, &args)?;
        let references = references(&answer).ok_or_else(|| GitError::Unexpected {
            command: args[0].to_owned(),
            answer: said(answer.as_bytes()),
        })?;
        Ok(published(&references, &remotes))
    }

    pub(crate) fn push_branch(
        &self,
        directory: &Path,
        branch: &Published,
        commit: Option<&str>,
    ) -> Result<(), GitError> {
        let name = format!("refs/heads/{}", branch.branch);
        let refspec = format!("{}:{name}", commit.unwrap_or(&name));
        let mut args = vec!["push", "--quiet"];
        // Git has a branch follow another, never a commit.
        if !branch.follows && commit.is_none() {
            args.push("--set-upstream");
        }
        // What follows is a remote and a branch, whatever they start with.
        args.extend(["--", &branch.remote, &refspec]);
        self.check_version()?;
        let mut command = self.command(Some(directory));
        // What it says is looked at: it is not to be translated.
        command.args(args).env("LANGUAGE", "C");
        let output = self.run(command)?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            if said.contains("(non-fast-forward)") || said.contains("(fetch first)") {
                return Err(GitError::Refused(format!(
                    "{} has commits of {} that are not here: pull them first",
                    branch.remote, branch.branch
                )));
            }
        }
        refusal(&output)?;
        if !branch.follows && commit.is_some() {
            for (what, value) in [("remote", branch.remote.as_str()), ("merge", &name)] {
                let key = format!("branch.{}.{what}", branch.branch);
                // It was pushed whether this can be written or not, and the
                // next push tries again.
                let _ = self.git(Some(directory), ["config", &key, value]);
            }
        }
        Ok(())
    }

    pub(crate) fn send_tag(
        &self,
        directory: &Path,
        remote: &str,
        name: &str,
    ) -> Result<(), GitError> {
        self.check_version()?;
        let mut command = self.command(Some(directory));
        let refspec = format!("refs/tags/{name}:refs/tags/{name}");
        command
            // The configuration can add other tags to a push, and other
            // repositories.
            .args(["push", "--quiet", "--no-follow-tags"])
            .args(["--recurse-submodules=no", "--", remote, &refspec])
            // Git and ssh would open a window of their own to ask. What a
            // credential helper or an agent holds is used all the same.
            .env("GIT_ASKPASS", "true")
            .env("SSH_ASKPASS_REQUIRE", "never");
        within(FETCH, command)
    }

    pub(crate) fn fetch_remotes(&self, directory: &Path, attended: bool) -> Result<bool, GitError> {
        self.check_version()?;
        let before = self.list_published(directory)?;
        if before.is_empty() {
            return Ok(false);
        }
        let mut command = self.command(Some(directory));
        command.args([
            "fetch",
            "--all",
            "--quiet",
            // The one the user made is theirs to merge.
            "--no-write-fetch-head",
            "--no-recurse-submodules",
        ]);
        if !attended {
            // Git and ssh would open a window of their own to ask. What a
            // credential helper or an agent holds is used all the same.
            command
                .env("GIT_ASKPASS", "true")
                .env("SSH_ASKPASS_REQUIRE", "never");
        }
        within(FETCH, command)?;
        Ok(self.published(directory)? != before)
    }
}

/// Runs a command that waits for another machine, and ends it when that
/// takes too long.
fn within(limit: Duration, mut command: Command) -> Result<(), GitError> {
    let mut child = command
        // Git leaves the talking to programs it starts: they are to end with
        // it.
        .process_group(0)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => GitError::Missing,
            _ => GitError::Run(error),
        })?;
    let (told, words) = mpsc::sync_channel(1);
    let stderr = child.stderr.take();
    // It ends with the last program that can write there: git, and what git
    // started.
    let reader = thread::Builder::new()
        .name("gypaete-git-words".to_owned())
        .spawn(move || {
            let mut words = Vec::new();
            if let Some(mut stderr) = stderr {
                let _ = stderr.read_to_end(&mut words);
            }
            let _ = told.send(words);
        });
    let words = match reader {
        Ok(_) => words.recv_timeout(limit).ok(),
        Err(_) => None,
    };
    let Some(words) = words else {
        if let Some(group) = rustix::process::Pid::from_raw(child.id().cast_signed()) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = child.wait();
        return Err(GitError::NoAnswer { after: limit });
    };
    if child.wait().map_err(GitError::Run)?.success() {
        Ok(())
    } else {
        Err(GitError::Refused(said(&words)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(lines: &[[&str; 4]], remotes: &[&str]) -> Vec<Published> {
        let answer: String = lines.iter().map(|line| line.join("\0") + "\n").collect();
        published(&references(&answer).expect("read"), remotes)
    }

    #[test]
    fn a_branch_goes_where_the_user_said_or_where_git_would_send_it() {
        let lines = [
            ["refs/heads/main", "a1", "", "origin"],
            ["refs/heads/forked", "b1", "fork", "origin"],
            ["refs/heads/new", "c1", "", ""],
            ["refs/heads/local", "d1", "", "."],
            ["refs/heads/address", "e1", "", "https://example.org/x"],
            ["refs/remotes/origin/main", "a0", "", ""],
            ["refs/remotes/fork/forked", "b1", "", ""],
            ["refs/remotes/origin/forked", "b0", "", ""],
        ];
        let found = told(&lines, &["fork", "origin"]);
        let brief: Vec<_> = found
            .iter()
            .map(|it| {
                (
                    it.branch.as_str(),
                    it.remote.as_str(),
                    it.commit.as_deref(),
                    it.follows,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                ("main", "origin", Some("a0"), true),
                ("forked", "fork", Some("b1"), true),
                ("new", "origin", None, false),
                ("local", "origin", None, true),
            ]
        );
        // The only remote there is, whatever it is called; among several,
        // none is guessed.
        let new = [["refs/heads/new", "c1", "", ""]];
        assert_eq!(told(&new, &["mirror"])[0].remote, "mirror");
        assert!(told(&new, &["mirror", "fork"]).is_empty());
    }

    #[test]
    fn what_does_not_answer_is_ended() {
        let mut command = Command::new("sleep");
        command.arg("60");
        let ended = within(Duration::from_millis(50), command);
        assert!(matches!(ended, Err(GitError::NoAnswer { .. })), "{ended:?}");
    }
}
