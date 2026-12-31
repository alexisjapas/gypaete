//! What git knows of a repository besides its branches: where its copies are,
//! which files it leaves out, and the tags that lead to a commit.

use std::path::Path;

use crate::cli::{GitCli, refusal, said, unexpected};
use crate::{GitError, Remote, Tag};

const TAG_FORMAT: &str = "--format=%(refname:lstrip=2)%00%(creatordate:unix)";

/// The remotes, as `git config --null --get-regexp` told of their addresses:
/// `remote.<name>.url`, a line end, the address. One that has several is told
/// by its first.
fn remotes(answer: &str) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    for entry in answer.split('\0') {
        let known = entry.split_once('\n').and_then(|(key, address)| {
            let name = key.strip_prefix("remote.")?.strip_suffix(".url")?;
            Some((name, address))
        });
        let Some((name, address)) = known else {
            continue;
        };
        if !remotes.iter().any(|remote| remote.name == name) {
            remotes.push(Remote {
                name: name.to_owned(),
                address: address.to_owned(),
            });
        }
    }
    remotes
}

fn tags(answer: &str) -> Option<Vec<Tag>> {
    let line = |line: &str| {
        let (name, made_at) = line.split_once('\0')?;
        Some(Tag {
            name: name.to_owned(),
            // A tag of something that is not a commit has no date.
            made_at: made_at.parse().unwrap_or(0),
        })
    };
    answer.lines().map(line).collect()
}

impl GitCli {
    pub(crate) fn list_remotes(&self, directory: &Path) -> Result<Vec<Remote>, GitError> {
        let args = ["config", "--null", "--get-regexp", r"^remote\..+\.url$"];
        let output = self.git(Some(directory), args)?;
        // That is how it says that there is none.
        if output.status.code() == Some(1) && output.stdout.is_empty() {
            return Ok(Vec::new());
        }
        refusal(&output)?;
        Ok(remotes(&String::from_utf8_lossy(&output.stdout)))
    }

    pub(crate) fn ignored_of(
        &self,
        directory: &Path,
        paths: &[&str],
    ) -> Result<Vec<String>, GitError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        // Also what is kept by mistake: it is the rules that are asked for.
        let args = [
            "-c",
            "core.quotePath=false",
            "check-ignore",
            "--no-index",
            "--",
        ];
        let output = self.git(Some(directory), args.iter().chain(paths))?;
        if output.status.code() == Some(1) {
            return Ok(Vec::new());
        }
        refusal(&output)?;
        let ignored = String::from_utf8_lossy(&output.stdout);
        Ok(ignored.lines().map(str::to_owned).collect())
    }

    pub(crate) fn list_tags(
        &self,
        directory: &Path,
        commit: &str,
        most: usize,
    ) -> Result<Vec<Tag>, GitError> {
        let (merged, count) = (format!("--merged={commit}"), format!("--count={most}"));
        let args = [
            "for-each-ref",
            "--sort=-creatordate",
            &merged,
            &count,
            TAG_FORMAT,
            "refs/tags",
        ];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        tags(&answer).ok_or_else(|| GitError::Unexpected {
            command: args[0].to_owned(),
            answer: said(answer.as_bytes()),
        })
    }

    pub(crate) fn count_unpublished(
        &self,
        directory: &Path,
        commit: &str,
        remote: &str,
    ) -> Result<u64, GitError> {
        let known = format!("--remotes={remote}");
        let args = ["rev-list", "--count", commit, "--not", &known, "--"];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|count| count.trim_end().parse().ok())
            .ok_or_else(|| unexpected("rev-list --count", &output))
    }

    pub(crate) fn read_subjects(
        &self,
        directory: &Path,
        commit: &str,
        since: Option<&str>,
        most: usize,
    ) -> Result<Vec<String>, GitError> {
        let count = format!("--max-count={most}");
        let since = since.map(|since| format!("^{since}"));
        let mut args = vec!["log", "--no-merges", "--format=%s", &count, commit];
        args.extend(since.as_deref());
        args.push("--");
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let subjects = String::from_utf8_lossy(&output.stdout);
        Ok(subjects.lines().map(str::to_owned).collect())
    }

    pub(crate) fn find_main_branch(
        &self,
        directory: &Path,
        remote: &str,
    ) -> Result<Option<String>, GitError> {
        let head = format!("refs/remotes/{remote}/HEAD");
        let output = self.git(Some(directory), ["symbolic-ref", "--quiet", &head])?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        refusal(&output)?;
        let branch = String::from_utf8_lossy(&output.stdout);
        let within = format!("refs/remotes/{remote}/");
        let branch = branch.trim_end().strip_prefix(within.as_str());
        Ok(branch.map(str::to_owned))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_is_told_by_its_first_address() {
        let answer = "remote.origin.url\ngit@example.org:a/b.git\0\
                      remote.origin.url\n/elsewhere\0\
                      remote.my.fork.url\n/srv/a b\0";
        let remote = |name: &str, address: &str| Remote {
            name: name.to_owned(),
            address: address.to_owned(),
        };
        let expected = [
            remote("origin", "git@example.org:a/b.git"),
            remote("my.fork", "/srv/a b"),
        ];
        assert_eq!(remotes(answer), expected);
        assert_eq!(remotes(""), []);
    }

    #[test]
    fn a_tag_without_a_date_is_one_all_the_same() {
        let read = tags("v0.2.0\x0012\nblob\0\n").expect("read");
        let brief: Vec<_> = read.iter().map(|tag| (&*tag.name, tag.made_at)).collect();
        assert_eq!(brief, [("v0.2.0", 12), ("blob", 0)]);
        assert!(tags("v0.2.0\n").is_none());
    }
}
