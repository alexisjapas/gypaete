//! A commit of files of a working tree, as they are on the disk (ADR 0060).

use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

use crate::GitError;
use crate::cli::{GitCli, refusal};

impl GitCli {
    pub(crate) fn commit_paths(
        &self,
        path: &Path,
        paths: &[&Path],
        message: &str,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Err(GitError::Refused("there is no file to commit".to_owned()));
        }
        let listed = |paths: &mut dyn Iterator<Item = &&Path>| {
            let mut list = Vec::new();
            for path in paths {
                list.extend_from_slice(path.as_os_str().as_bytes());
                list.push(0);
            }
            list
        };
        // The paths are on the input, one after the other, and are names of
        // files: none of them is a pattern.
        let from_input = ["--pathspec-from-file=-", "--pathspec-file-nul"];
        // Git commits only what it knows of: the new files are added first.
        // A file that is not on the disk is committed as deleted, and git
        // refuses to add one that it no longer has in its index either.
        let on_disk = listed(
            &mut paths
                .iter()
                .filter(|named| path.join(named).symlink_metadata().is_ok()),
        );
        if !on_disk.is_empty() {
            let mut add = vec!["add"];
            add.extend(from_input);
            self.with_input(path, &add, &on_disk)?;
        }
        // Only these, as they are on the disk, whatever else the index
        // holds. The message is taken as it is: no editor is opened.
        let mut commit = vec!["commit", "--quiet", "--only", "--message", message];
        commit.extend(from_input);
        self.with_input(path, &commit, &listed(&mut paths.iter()))
    }

    fn with_input(&self, path: &Path, args: &[&str], input: &[u8]) -> Result<(), GitError> {
        self.check_version()?;
        let mut command = self.command(Some(path));
        command
            .env("GIT_LITERAL_PATHSPECS", "1")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => GitError::Missing,
            _ => GitError::Run(error),
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            // Git may stop reading if it refuses at once: what it says then
            // is what matters.
            let _ = stdin.write_all(input);
        }
        let output = child.wait_with_output().map_err(GitError::Run)?;
        refusal(&output)
    }
}
