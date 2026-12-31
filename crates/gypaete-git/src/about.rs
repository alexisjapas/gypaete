//! What git knows of a repository besides its branches: where its copies are,
//! which files it leaves out, and the tags that lead to a commit.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use crate::cli::{GitCli, refusal, said, unexpected};
use crate::{GitError, Ignored, Remote, Tag};

const TAG_FORMAT: &str = "--format=%(refname:lstrip=2)%00%(creatordate:unix)";

/// The names of the remotes, as `git config --null --name-only --get-regexp`
/// told of their addresses: `remote.<name>.url`, or `.pushurl`, for each.
fn remotes(answer: &str) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for key in answer.split('\0') {
        let name = key.strip_prefix("remote.").and_then(|rest| {
            rest.strip_suffix(".pushurl")
                .or_else(|| rest.strip_suffix(".url"))
        });
        if let Some(name) = name
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

/// The paths that a rule leaves out, as `git check-ignore --verbose` told:
/// `<file>:<line>:<rule>`, a tab, the path.
fn ignored(answer: &str) -> Option<Vec<Ignored>> {
    let line = |line: &str| {
        let (rule, path) = line.rsplit_once('\t')?;
        // The rule can have two dots of its own: what comes before the first
        // number between two of them is the file.
        let mut signs = rule.match_indices(':').map(|(at, _)| at);
        let (file, pattern) = signs.find_map(|at| {
            let (number, pattern) = rule[at + 1..].split_once(':')?;
            let is_number = !number.is_empty() && number.bytes().all(|it| it.is_ascii_digit());
            is_number.then_some((&rule[..at], pattern))
        })?;
        // The other files that git looks at are of the user, or of this copy
        // of the repository: a path from the root, or in `.git`.
        let is_of_the_project = !file.starts_with('/')
            && !file.starts_with(".git/")
            && (file == ".gitignore" || file.ends_with("/.gitignore"));
        Some((!pattern.starts_with('!')).then(|| Ignored {
            path: path.to_owned(),
            by_the_project: is_of_the_project,
        }))
    };
    let lines: Option<Vec<Option<Ignored>>> = answer.lines().map(line).collect();
    Some(lines?.into_iter().flatten().collect())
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
        let args = [
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^remote\..+\.(push)?url$",
        ];
        let output = self.git(Some(directory), args)?;
        // That is how it says that there is none.
        if output.status.code() == Some(1) && output.stdout.is_empty() {
            return Ok(Vec::new());
        }
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        let addresses = |name: &str| {
            // Git knows what replaces what in an address, and whether it
            // sends to another one than it reads from.
            let args = ["remote", "get-url", "--push", "--all", "--", name];
            let output = self.git(Some(directory), args)?;
            refusal(&output)?;
            let answer = String::from_utf8_lossy(&output.stdout);
            let mut addresses: Vec<String> = answer.lines().map(str::to_owned).collect();
            // Where the one that is written is empty, git takes the name of
            // the remote for a folder.
            if addresses == [name] && !self.is_an_address_of(directory, name)? {
                addresses.clear();
            }
            Ok(Remote {
                name: name.to_owned(),
                addresses,
            })
        };
        remotes(&answer).into_iter().map(addresses).collect()
    }

    /// Whether an address of the remote `name` is written as that name.
    fn is_an_address_of(&self, directory: &Path, name: &str) -> Result<bool, GitError> {
        for key in ["url", "pushurl"] {
            let key = format!("remote.{name}.{key}");
            let output = self.git(Some(directory), ["config", "--null", "--get-all", &key])?;
            // That is how it says that there is none.
            if output.status.code() == Some(1) {
                continue;
            }
            refusal(&output)?;
            let written = String::from_utf8_lossy(&output.stdout);
            if written.split('\0').any(|address| address == name) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether something of this computer runs before a push is sent, and
    /// what: the path of the hook, or the name it has in the configuration.
    pub(crate) fn find_push_hook(&self, directory: &Path) -> Result<Option<String>, GitError> {
        // Wherever the configuration says that hooks are.
        let args = ["rev-parse", "--git-path", "hooks/pre-push"];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        let path = answer.trim_end_matches('\n');
        let about = directory.join(path).metadata();
        if about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0) {
            return Ok(Some(path.to_owned()));
        }
        // Later versions of git take them from the configuration as well.
        let args = ["config", "--null", "--get-regexp", r"^hook\..+\.event$"];
        let output = self.git(Some(directory), args)?;
        if output.status.code() == Some(1) && output.stdout.is_empty() {
            return Ok(None);
        }
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        let mut entries = answer.split('\0').filter_map(|it| it.split_once('\n'));
        let found = entries.find(|(_, event)| *event == "pre-push");
        Ok(found.map(|(key, _)| key.trim_end_matches(".event").to_owned()))
    }

    pub(crate) fn names_in(&self, directory: &Path, tree: &str) -> Result<Vec<String>, GitError> {
        let args = ["ls-tree", "-z", "--name-only", "--end-of-options", tree];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let names = output.stdout.split(|byte| *byte == 0);
        Ok(names
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect())
    }

    pub(crate) fn ignored_of(
        &self,
        directory: &Path,
        paths: &[&str],
    ) -> Result<Vec<Ignored>, GitError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        // Also what is kept by mistake: it is the rules that are asked for.
        let args = [
            "-c",
            "core.quotePath=false",
            "check-ignore",
            "--no-index",
            "--verbose",
            "--",
        ];
        let output = self.git(Some(directory), args.iter().chain(paths))?;
        if output.status.code() == Some(1) {
            return Ok(Vec::new());
        }
        refusal(&output)?;
        ignored(&String::from_utf8_lossy(&output.stdout))
            .ok_or_else(|| unexpected("check-ignore", &output))
    }

    pub(crate) fn list_tags(
        &self,
        directory: &Path,
        commit: Option<&str>,
        most: usize,
    ) -> Result<Vec<Tag>, GitError> {
        let merged = commit.map(|commit| format!("--merged={commit}"));
        let count = format!("--count={most}");
        let mut args = vec!["for-each-ref", "--sort=-creatordate", &count, TAG_FORMAT];
        args.extend(merged.as_deref());
        args.push("refs/tags");
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let answer = String::from_utf8_lossy(&output.stdout);
        tags(&answer).ok_or_else(|| GitError::Unexpected {
            command: "for-each-ref".to_owned(),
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
        let mut args = vec![
            "log",
            "--no-merges",
            "--no-show-signature",
            "--format=%s",
            &count,
            commit,
        ];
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
    fn a_remote_is_named_once() {
        let answer = "remote.origin.url\0remote.origin.pushurl\0remote.origin.url\0\
                      remote.my.fork.url\0remote.sent.pushurl\0";
        assert_eq!(remotes(answer), ["origin", "my.fork", "sent"]);
        assert_eq!(remotes(""), [""; 0]);
    }

    #[test]
    fn a_rule_is_of_the_project_or_of_the_user() {
        let answer = ".gitignore:2:/target/\ttarget/x\n\
                      /home/me/.gitignore:1:node_modules\tnode_modules/x\n\
                      .git/info/exclude:7:.env\t.env\n\
                      .gitignore:3:!.env.test\t.env.test\n";
        let read = ignored(answer).expect("read");
        let brief: Vec<_> = (read.iter())
            .map(|it| (&*it.path, it.by_the_project))
            .collect();
        let expected = [
            ("target/x", true),
            ("node_modules/x", false),
            (".env", false),
        ];
        assert_eq!(brief, expected);
        assert_eq!(ignored("what\n"), None);
    }

    #[test]
    fn a_tag_without_a_date_is_one_all_the_same() {
        let read = tags("v0.2.0\x0012\nblob\0\n").expect("read");
        let brief: Vec<_> = read.iter().map(|tag| (&*tag.name, tag.made_at)).collect();
        assert_eq!(brief, [("v0.2.0", 12), ("blob", 0)]);
        assert!(tags("v0.2.0\n").is_none());
    }
}
