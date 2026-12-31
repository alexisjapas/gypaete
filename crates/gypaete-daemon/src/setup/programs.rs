//! The programs a line can need, which the user has or has not: where they
//! are, and what they answer.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How long one may take: another machine that does not answer is given up.
const LONGEST: &str = "5m";

/// The most of what one says on a failure that is told.
const SAID: usize = 300;

/// Where programs are looked for.
#[derive(Clone, Debug, Default)]
pub(crate) struct Programs {
    /// The directories, as in `PATH`; `None` for those of the daemon.
    path: Option<OsString>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Answer {
    pub(super) succeeded: bool,
    pub(super) out: String,
    pub(super) err: String,
}

impl Answer {
    /// The last words of what it said, for whoever asked: why it failed is
    /// at the end.
    pub(super) fn why(&self) -> String {
        let said = [&self.err, &self.out]
            .into_iter()
            .map(|said| said.trim())
            .find(|said| !said.is_empty());
        let Some(said) = said else {
            return "it said nothing".to_owned();
        };
        let skipped = said.chars().count().saturating_sub(SAID);
        let end: String = said.chars().skip(skipped).collect();
        if skipped > 0 {
            format!("…{end}")
        } else {
            end
        }
    }
}

impl Programs {
    pub(crate) fn new(path: Option<OsString>) -> Self {
        Self { path }
    }

    /// Where a program is; `None` when it is not there.
    pub(super) fn find(&self, name: &str) -> Option<PathBuf> {
        let path = self.path.clone().or_else(|| std::env::var_os("PATH"))?;
        let mut places = std::env::split_paths(&path);
        places.find_map(|place| {
            let program = place.join(name);
            // A relative one would be of the project that is looked at.
            let runs = place.is_absolute()
                && program
                    .metadata()
                    .is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0);
            runs.then_some(program)
        })
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// Runs a program in a directory, for so long at most, with nobody to
    /// answer what it asks.
    pub(super) fn run(&self, name: &str, args: &[&str], at: &Path) -> Result<Answer, String> {
        let program = self
            .find(name)
            .ok_or_else(|| format!("{name} is not on this computer"))?;
        // What git is told on top of the configuration, after what the
        // daemon was given: a push of `gh` sends the branch, and no tag or
        // other repository with it.
        let told = std::env::var("GIT_CONFIG_COUNT").ok();
        let told: usize = told.and_then(|count| count.parse().ok()).unwrap_or(0);
        let output = Command::new("timeout")
            .args(["--kill-after=10s", LONGEST])
            .arg(program)
            .args(args)
            .current_dir(at)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            // Git and ssh would open a window of their own to ask.
            .env("GIT_ASKPASS", "true")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("NO_COLOR", "1")
            .env("GIT_CONFIG_COUNT", (told + 2).to_string())
            .env(format!("GIT_CONFIG_KEY_{told}"), "push.followTags")
            .env(format!("GIT_CONFIG_VALUE_{told}"), "false")
            .env(
                format!("GIT_CONFIG_KEY_{}", told + 1),
                "push.recurseSubmodules",
            )
            .env(format!("GIT_CONFIG_VALUE_{}", told + 1), "no")
            .stdin(Stdio::null())
            .output()
            .map_err(|error: io::Error| format!("{name} cannot be run: {error}"))?;
        if output.status.code() == Some(124) {
            return Err(format!("{name} did not answer in {LONGEST}, and was ended"));
        }
        Ok(Answer {
            succeeded: output.status.success(),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::look::tests::Folder;
    use super::*;

    /// A program that stands for another, in a folder of programs.
    pub(in crate::setup) fn stand_in(folder: &Folder, name: &str, script: &str) {
        // Copied by another process: a file this one wrote could still be
        // open in a child that another test is starting, and a program that
        // is open for writing cannot be run.
        let text = format!("{name}.text");
        folder.write(&text, format!("#!/bin/sh\n{script}\n"));
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(folder.path().join(&text), runs).expect("it can run");
        let copied = Command::new("cp")
            .arg("--remove-destination")
            .arg(folder.path().join(&text))
            .arg(folder.path().join(name))
            .status();
        assert!(copied.is_ok_and(|status| status.success()));
    }

    #[test]
    fn only_a_program_that_can_run_is_one() {
        let folder = Folder::new("programs");
        stand_in(&folder, "gh", "echo \"$1\"; echo no >&2; exit 3");
        folder.write("npm", "text");
        let programs = Programs::new(Some(folder.path().into()));
        assert!(programs.has("gh"));
        assert!(!programs.has("npm") && !programs.has("sh"));
        let answer = programs
            .run("gh", &["auth"], folder.path())
            .expect("it runs");
        assert_eq!((answer.succeeded, answer.out.as_str()), (false, "auth\n"));
        assert_eq!(answer.why(), "no");
        assert!(programs.run("npm", &[], folder.path()).is_err());
        // One that is not said from the root would be of the project.
        assert!(!Programs::new(Some(".".into())).has("Cargo.toml"));
    }
}
