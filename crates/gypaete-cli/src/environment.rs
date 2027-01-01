//! The environment of a project, for what is started in it: what `direnv`
//! makes of the `.envrc` of its directory (ADR 0030).
//!
//! A shell loads it by itself, when it shows its first prompt, if its user
//! set it up to. An agent is started without a shell, and would miss it:
//! the tools of the project, the versions it asks for. It is loaded here
//! instead, in the terminal of the session, just before this process becomes
//! the agent.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gypaete_proto::local::{ENVIRONMENT_FILE, REPOSITORY_VARIABLE, WORKTREE_VARIABLE};
use serde_json::Value;

use crate::{say, tty};

pub(crate) const DIRENV: &str = "direnv";

/// Set by `direnv` where it changed something, with what it changed.
pub(crate) const LOADED_VARIABLE: &str = "DIRENV_DIFF";

/// What changes from the environment of this process: the variables that are
/// set, and those that are taken away.
#[derive(Debug, Default)]
pub(crate) struct Environment {
    changes: BTreeMap<String, Option<String>>,
    /// The file the user was last told of: it is looked at again after a
    /// worktree is set up, which can have written it.
    told_of: Option<PathBuf>,
}

/// Whether the user lets `direnv` run a file, as it says itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Consent {
    Allowed,
    /// The user has not said, for this file at this place as it is now.
    NotAsked,
    Denied,
}

impl Environment {
    /// Gives a program this environment.
    pub(crate) fn apply(&self, command: &mut Command) {
        for (name, value) in &self.changes {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }

    /// Loads the environment of the current directory, on top of what was
    /// loaded before. Whatever happens, the program can be started: without
    /// that environment, which is then said.
    pub(crate) fn load(&mut self) {
        let Ok(directory) = std::env::current_dir() else {
            return;
        };
        let file = file_of(&directory);
        let loaded_elsewhere = std::env::var_os(LOADED_VARIABLE).is_some();
        if file.is_none() && !loaded_elsewhere {
            return;
        }
        if let Some(file) = &file {
            match consent_with_that_of_the_repository(file) {
                // Without the state `direnv` is in, it is still what says
                // whether it can go on.
                Ok(Consent::Allowed) | Err(None) => {}
                Ok(Consent::Denied) => return,
                Ok(Consent::NotAsked) => {
                    self.tell_of(
                        file,
                        &format!(
                            "[gypaete: {} is not allowed, so the environment it describes was not \
                         loaded. To have it: `direnv allow` there, then open this tab again.]",
                            file.display()
                        ),
                    );
                    return;
                }
                // Not installed: its files are for others.
                Err(Some(error)) => {
                    if error.kind() != io::ErrorKind::NotFound {
                        say(&format!("[gypaete: direnv cannot be run: {error}]"));
                    }
                    return;
                }
            }
            // It can take a while, the first time.
            let project = file.parent().unwrap_or(&directory).display();
            self.tell_of(
                file,
                &format!("[gypaete: loading the environment of {project}]"),
            );
        }
        if let Err(reason) = self.export() {
            say(&format!(
                "[gypaete: the environment could not be loaded: {reason}. Going on without it.]"
            ));
        }
    }

    /// Says something of a file, once.
    fn tell_of(&mut self, file: &Path, words: &str) {
        if self.told_of.as_deref() != Some(file) {
            say(words);
            self.told_of = Some(file.to_owned());
        }
    }

    /// Has `direnv` say what changes here. What it says to the user, and
    /// what the file it runs prints, goes to the terminal.
    fn export(&mut self) -> Result<(), String> {
        let mut direnv = Command::new(DIRENV);
        direnv.args(["export", "json"]).stderr(Stdio::inherit());
        self.apply(&mut direnv);
        let output = match direnv.stdin(tty::only_if_typed()).output() {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("direnv cannot be run: {error}")),
        };
        if !output.status.success() {
            return Err(format!("direnv failed ({})", output.status));
        }
        self.changes.extend(changes_from(&output.stdout)?);
        Ok(())
    }
}

/// Lets `direnv` run the `.envrc` of a worktree when the user lets it run
/// the same one in the main working tree, and changes nothing otherwise.
///
/// The consent `direnv` keeps is for a file at a path: every new worktree
/// would ask for it again, for the content that was agreed to. For the shells
/// of a worktree, which load it by themselves.
pub(crate) fn allow_as_in_the_repository() {
    let file = std::env::current_dir()
        .ok()
        .and_then(|directory| file_of(&directory));
    if let Some(file) = file {
        let _ = consent_with_that_of_the_repository(&file);
    }
}

/// The file `direnv` would run in a directory: the nearest one above.
pub(crate) fn file_of(directory: &Path) -> Option<PathBuf> {
    directory
        .ancestors()
        .map(|directory| directory.join(ENVIRONMENT_FILE))
        .find(|file| file.is_file())
}

pub(crate) fn consent_with_that_of_the_repository(
    file: &Path,
) -> Result<Consent, Option<io::Error>> {
    let consent = consent(file)?;
    if consent != Consent::NotAsked {
        return Ok(consent);
    }
    let of_the_repository = twin(
        file,
        std::env::var_os(REPOSITORY_VARIABLE).map(PathBuf::from),
        std::env::var_os(WORKTREE_VARIABLE).map(PathBuf::from),
    );
    let Some(twin) = of_the_repository else {
        return Ok(consent);
    };
    let same = matches!(
        (std::fs::read(file), std::fs::read(&twin)),
        (Ok(here), Ok(there)) if here == there
    );
    if !same || self::consent(&twin)? != Consent::Allowed {
        return Ok(consent);
    }
    let allowed = Command::new(DIRENV)
        .arg("allow")
        .arg(file)
        .stdin(Stdio::null())
        .status()
        .map_err(Some)?;
    Ok(if allowed.success() {
        Consent::Allowed
    } else {
        consent
    })
}

/// The file of the main working tree a file of one of its worktrees is a
/// copy of, if it is one.
fn twin(file: &Path, repository: Option<PathBuf>, worktree: Option<PathBuf>) -> Option<PathBuf> {
    let (repository, worktree) = (repository?, worktree?);
    if repository == worktree {
        return None;
    }
    Some(repository.join(file.strip_prefix(worktree).ok()?))
}

/// What `direnv` says of a file. The error is that of running it, or
/// nothing when it cannot tell.
fn consent(file: &Path) -> Result<Consent, Option<io::Error>> {
    let directory = file.parent().ok_or(None)?;
    let output = Command::new(DIRENV)
        .args(["status", "--json"])
        .current_dir(directory)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(Some)?;
    consent_from(&output.stdout).ok_or(None)
}

fn consent_from(status: &[u8]) -> Option<Consent> {
    let status: Value = serde_json::from_slice(status).ok()?;
    match status.pointer("/state/foundRC/allowed")?.as_u64()? {
        0 => Some(Consent::Allowed),
        1 => Some(Consent::NotAsked),
        2 => Some(Consent::Denied),
        _ => None,
    }
}

/// The changes `direnv export json` tells: a value for each variable that is
/// set, `null` for one that is taken away, and nothing at all when nothing
/// changes.
pub(crate) fn changes_from(output: &[u8]) -> Result<BTreeMap<String, Option<String>>, String> {
    if output.trim_ascii().is_empty() {
        return Ok(BTreeMap::new());
    }
    serde_json::from_slice(output).map_err(|error| format!("direnv was not understood: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_direnv_says_is_read() {
        assert_eq!(changes_from(b"\n"), Ok(BTreeMap::new()));
        assert_eq!(
            changes_from(br#"{"PATH":"/shell/bin:/bin","OLD":null}"#),
            Ok(BTreeMap::from([
                ("PATH".to_owned(), Some("/shell/bin:/bin".to_owned())),
                ("OLD".to_owned(), None),
            ]))
        );
        assert!(changes_from(b"export PATH=/bin").is_err());

        let status = |allowed: &str| {
            let status = format!(r#"{{"state":{{"foundRC":{{"allowed":{allowed}}}}}}}"#);
            consent_from(status.as_bytes())
        };
        assert_eq!(status("0"), Some(Consent::Allowed));
        assert_eq!(status("1"), Some(Consent::NotAsked));
        assert_eq!(status("2"), Some(Consent::Denied));
        assert_eq!(status("7"), None);
        assert_eq!(consent_from(br#"{"state":{"foundRC":null}}"#), None);
        assert_eq!(consent_from(b"No .envrc"), None);
    }

    #[test]
    fn a_file_of_a_worktree_is_compared_with_that_of_its_repository() {
        let path = |path: &str| Some(PathBuf::from(path));
        let file = Path::new("/worktrees/app/fix/web/.envrc");
        assert_eq!(
            twin(file, path("/code/app"), path("/worktrees/app/fix")),
            path("/code/app/web/.envrc")
        );
        // Above the worktree, in the main working tree, or in no repository.
        assert_eq!(
            twin(file, path("/code/app"), path("/worktrees/app/fix/web/sub")),
            None
        );
        assert_eq!(twin(file, path("/code/app"), path("/code/app")), None);
        assert_eq!(twin(file, None, None), None);
    }
}
