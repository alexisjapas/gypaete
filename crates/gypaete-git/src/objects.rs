//! What commits hold, read without checking them out, many at a time: one
//! `git cat-file` answers for all of them.

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use crate::cli::{GitCli, refusal, unexpected};
use crate::{GitError, TreeFile};

/// How many objects are asked for at once. All of the question fits in a
/// pipe, so that writing it never waits for git, which could wait for its
/// answer to be read.
const AT_ONCE: usize = 256;

/// What a plain file is in a tree. Links and other repositories are not.
const FILE_MODES: [&str; 2] = ["100644", "100755"];

impl GitCli {
    /// Runs `git cat-file` with this option on each of `objects`.
    fn cat(&self, directory: &Path, how: &str, objects: &[String]) -> Result<Vec<u8>, GitError> {
        self.check_version()?;
        let mut command = self.command(Some(directory));
        command
            .args(["cat-file", how])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut git = self.spawn(command)?;
        if let Some(mut asked) = git.stdin.take() {
            let mut lines = objects.join("\n");
            lines.push('\n');
            // A git that refuses does not read: it says why.
            let _ = asked.write_all(lines.as_bytes());
        }
        let output = git.wait_with_output().map_err(GitError::Run)?;
        refusal(&output)?;
        Ok(output.stdout)
    }

    pub(crate) fn trees_at(
        &self,
        directory: &Path,
        commits: &[&str],
        path: &str,
    ) -> Result<Vec<Option<String>>, GitError> {
        let mut trees = Vec::with_capacity(commits.len());
        for some in commits.chunks(AT_ONCE) {
            let asked: Vec<String> = some
                .iter()
                .map(|commit| format!("{commit}:{path}"))
                .collect();
            let answer = self.cat(directory, "--batch-check", &asked)?;
            // "<object> tree <size>", or "<what was asked> missing".
            trees.extend(String::from_utf8_lossy(&answer).lines().map(|line| {
                let mut words = line.split(' ');
                let object = words.next()?;
                (words.next() == Some("tree")).then(|| object.to_owned())
            }));
        }
        if trees.len() != commits.len() {
            return Err(GitError::Unexpected {
                command: "cat-file --batch-check".to_owned(),
                answer: format!("{} answers to {} questions", trees.len(), commits.len()),
            });
        }
        Ok(trees)
    }

    pub(crate) fn files_of(&self, directory: &Path, tree: &str) -> Result<Vec<TreeFile>, GitError> {
        let args = ["ls-tree", "-z", "-l", "--end-of-options", tree];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let entries = output.stdout.split(|byte| *byte == 0);
        entries
            .filter(|entry| !entry.is_empty())
            .filter_map(|entry| {
                // "<mode> <type> <object> <size>\t<name>", the size after as
                // many spaces as it takes. A name that is not text is none
                // that anything here is called.
                let entry = std::str::from_utf8(entry).ok()?;
                let read = || {
                    let (about, name) = entry.split_once('\t')?;
                    let mut about = about.split_ascii_whitespace();
                    let mode = about.next()?;
                    let object = about.nth(1)?;
                    let size = about.next()?.parse().ok();
                    let file = TreeFile {
                        name: name.to_owned(),
                        object: object.to_owned(),
                        size: size.unwrap_or(0),
                    };
                    Some((FILE_MODES.contains(&mode), file))
                };
                match read() {
                    Some((true, file)) => Some(Ok(file)),
                    Some((false, _)) => None,
                    None => Some(Err(unexpected("ls-tree -l", &output))),
                }
            })
            .collect()
    }

    pub(crate) fn blobs_of(
        &self,
        directory: &Path,
        objects: &[&str],
    ) -> Result<Vec<Vec<u8>>, GitError> {
        let mut blobs = Vec::with_capacity(objects.len());
        for some in objects.chunks(AT_ONCE) {
            let asked: Vec<String> = some.iter().map(|object| (*object).to_owned()).collect();
            let answer = self.cat(directory, "--batch", &asked)?;
            let read = contents(&answer).filter(|read| read.len() == some.len());
            blobs.extend(read.ok_or_else(|| GitError::Unexpected {
                command: "cat-file --batch".to_owned(),
                answer: format!("{} bytes for {} objects", answer.len(), some.len()),
            })?);
        }
        Ok(blobs)
    }
}

/// The contents that `git cat-file --batch` answered: for each,
/// "<object> <type> <size>", a line end, so many bytes and a line end.
fn contents(mut answer: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut contents = Vec::new();
    while !answer.is_empty() {
        let end = answer.iter().position(|byte| *byte == b'\n')?;
        let about = std::str::from_utf8(&answer[..end]).ok()?;
        let size: usize = about.rsplit_once(' ')?.1.parse().ok()?;
        let rest = &answer[end + 1..];
        contents.push(rest.get(..size)?.to_vec());
        answer = rest.get(size + 1..)?;
    }
    Some(contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_are_read_by_their_length() {
        assert_eq!(contents(b""), Some(Vec::new()));
        assert_eq!(
            contents(b"a1 blob 4\na\nb\n\nb2 blob 0\n\n"),
            Some(vec![b"a\nb\n".to_vec(), Vec::new()])
        );
        for wrong in [&b"a1 missing\n"[..], b"a1 blob 9\nab\n", b"a1 blob 2"] {
            assert_eq!(contents(wrong), None);
        }
    }
}
