//! The same repository on another computer (ADR 0053): its main branch is
//! fetched into references of Gypaete, and the one here is served to it.

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::cli::{GitCli, REPOSITORY_VARIABLES, refusal, unexpected};
use crate::remote::within;
use crate::GitError;

/// How long a fetch from another computer is given. What two clones lack of
/// each other is small most often, but a computer that was away for long can
/// have much to send over a slow network.
const FETCH: Duration = Duration::from_secs(600);

/// Where a repository of another computer is fetched from: an address for
/// git, and the variables it needs to understand it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub env: Vec<(OsString, OsString)>,
}

impl GitCli {
    pub(crate) fn fetch_one(
        &self,
        directory: &Path,
        from: &Source,
        branch: &str,
        into: &str,
    ) -> Result<String, GitError> {
        self.check_version()?;
        // One that was written again over there replaces what was kept.
        let refspec = format!("+refs/heads/{branch}:{into}");
        let mut command = self.command(Some(directory));
        command
            .args([
                "fetch",
                "--quiet",
                // The one the user made is theirs to merge.
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                // Only that branch: the tags of the user are theirs.
                "--no-tags",
                "--no-auto-maintenance",
                // What follows is an address, whatever it starts with.
                "--",
                &from.url,
                &refspec,
            ])
            .envs(from.env.iter().map(|(name, value)| (name, value)))
            .env("GIT_ASKPASS", "true")
            .env("SSH_ASKPASS_REQUIRE", "never");
        within(FETCH, command)?;
        let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", into];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let commit = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if commit.is_empty() {
            return Err(unexpected("rev-parse", &output));
        }
        Ok(commit)
    }

    pub(crate) fn list_references(
        &self,
        directory: &Path,
        under: &str,
    ) -> Result<Vec<(String, String)>, GitError> {
        let args = ["for-each-ref", "--format=%(refname)%00%(objectname)", under];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        Ok(answer
            .lines()
            .filter_map(|line| line.split_once('\0'))
            .map(|(name, commit)| (name.to_owned(), commit.to_owned()))
            .collect())
    }

    pub(crate) fn write_reference(
        &self,
        directory: &Path,
        name: &str,
        commit: &str,
    ) -> Result<(), GitError> {
        let output = self.git(Some(directory), ["update-ref", "--", name, commit])?;
        refusal(&output)
    }
}

/// The program that serves the branch `branch` of the repository whose main
/// working tree is `directory` to a `git fetch` of another computer, on its
/// standard input and output.
///
/// It is `git upload-pack`, which only reads. It tells of that branch and of
/// nothing else: the branches that are being worked on are not published
/// (ADR 0053), nor are commits given that were only guessed.
pub fn serve_branch(directory: &Path, branch: &str) -> Command {
    let mut command = Command::new("git");
    for variable in REPOSITORY_VARIABLES {
        command.env_remove(variable);
    }
    command
        .env_remove("GIT_PROTOCOL")
        .current_dir("/")
        .args(["-c", "transfer.hideRefs=refs"])
        .args(["-c", "uploadpack.hideRefs=refs"])
        .arg("-c")
        .arg(format!("uploadpack.hideRefs=!refs/heads/{branch}"))
        .args(["-c", "uploadpack.allowTipSHA1InWant=false"])
        .args(["-c", "uploadpack.allowReachableSHA1InWant=false"])
        .args(["-c", "uploadpack.allowAnySHA1InWant=false"])
        // That very repository, and not one git would look for around it.
        .args(["upload-pack", "--strict", "--"])
        .arg(directory.join(".git"));
    command
}
