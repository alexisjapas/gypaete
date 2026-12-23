//! Keeps the environment of an agent that runs like that of its project,
//! when a file it is made of changes (ADR 0030).
//!
//! The environment of a program that runs cannot be changed from outside of
//! it. The agent watches the files and runs this when one of them changes.
//! It also reads a script before each command it runs: that script reads the
//! one that is written here, which holds what changed since the agent was
//! started. There is one per session, so that whatever made the agent read
//! it, it is the last one.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gypaete_agents::{EnvironmentEvent, shell_word};
use gypaete_proto::local::ENVIRONMENT_FILE;
use serde_json::Value;

use crate::environment::{
    Consent, DIRENV, LOADED_VARIABLE, changes_from, consent_with_that_of_the_repository, file_of,
};

/// Set by `direnv`, with the files it looks at to tell whether what it loaded
/// is still right, in a form of its own.
const WATCHES_VARIABLE: &str = "DIRENV_WATCHES";

/// What the variables `direnv` and nix-direnv set for themselves start with.
const OWN_VARIABLES: &[&str] = &["DIRENV_", "NIX_DIRENV_"];

/// Set by nix-direnv when a flake is broken: it goes on with what it made
/// before, and does not fail.
const FELL_BACK_VARIABLE: &str = "NIX_DIRENV_DID_FALLBACK";

/// Where the tools that `direnv` calls keep what they made, which changes
/// each time they are called.
const CACHE_DIRECTORY: &str = ".direnv";

/// What is watched of a project whose environment was never loaded, which
/// then cannot say what it is made of.
const USUAL_FILES: &[&str] = &[ENVIRONMENT_FILE, "flake.nix", "flake.lock"];

/// How much of what `direnv` says of a failure is passed on, in characters.
const MAX_TROUBLE_CHARS: usize = 1500;

/// The files of a session this is about.
pub(crate) struct Kept {
    /// Where the agent was started.
    directory: PathBuf,
    /// What its commands read first.
    script: PathBuf,
    /// What the next one of them is told, once.
    notice: PathBuf,
    /// The files to watch, as a JSON list.
    watched: PathBuf,
    /// Held while the environment is loaded.
    lock: PathBuf,
}

/// What came of loading the environment again.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Changed,
    Same,
    /// The one before is kept, for this reason.
    Kept(String),
}

impl Kept {
    /// `script` is a path of the session's own: the other files are beside it.
    pub(crate) fn new(directory: PathBuf, script: PathBuf) -> Self {
        Self {
            directory,
            notice: script.with_extension("notice"),
            watched: script.with_extension("watched"),
            lock: script.with_extension("lock"),
            script,
        }
    }

    /// Does what an event of the agent asks for. Returns the files to watch
    /// from then on, and what the user is to be told.
    pub(crate) fn follow(
        &self,
        event: &EnvironmentEvent,
        preamble: Option<&OsStr>,
    ) -> Result<(Vec<PathBuf>, Option<String>), String> {
        if !has_direnv() {
            return Ok((Vec::new(), None));
        }
        if let Some(preamble) = preamble {
            fs::write(preamble, self.preamble()?)
                .map_err(|error| format!("cannot write {}: {error}", preamble.display()))?;
        }
        let said = match event {
            EnvironmentEvent::Asked => {
                // Nothing was loaded for a file the user did not allow yet:
                // `direnv` tells where it will be seen that they did.
                if self.known().is_empty()
                    && let Some(file) = file_of(&self.directory)
                    && matches!(
                        consent_with_that_of_the_repository(&file),
                        Ok(Consent::NotAsked)
                    )
                {
                    self.load()?;
                }
                None
            }
            EnvironmentEvent::Changed(file) => self.load_again(file)?,
        };
        Ok((self.to_watch(), said))
    }

    /// What the agent runs before each command.
    fn preamble(&self) -> Result<String, String> {
        let word = |path: &Path| {
            path.to_str()
                .map(shell_word)
                .ok_or_else(|| format!("{} is not text", path.display()))
        };
        let (script, notice) = (word(&self.script)?, word(&self.notice)?);
        Ok(format!(
            "[ ! -r {script} ] || . {script}\n\
             [ ! -e {notice} ] || {{ cat {notice} >&2; rm -f {notice}; }}\n"
        ))
    }

    fn load_again(&self, changed: &Path) -> Result<Option<String>, String> {
        let cannot = |path: &Path, error| format!("cannot write {}: {error}", path.display());
        // Loading changes files too, as the lock of a flake: one at a time,
        // and the last one has the last word.
        let lock = File::create(&self.lock).map_err(|error| cannot(&self.lock, error))?;
        lock.lock().map_err(|error| cannot(&self.lock, error))?;

        let changed = changed.display();
        self.tell(&format!(
            "[gypaete: {changed} changed: the environment of the project is being loaded again. \
             Until it is, commands have the one before.]"
        ))?;
        let outcome = self.load().unwrap_or_else(Outcome::Kept);
        let read = !self.notice.exists();
        match outcome {
            Outcome::Changed => {
                self.tell(&format!(
                    "[gypaete: {changed} changed: from this command on, the environment of the \
                     project is the new one.]"
                ))?;
                Ok(None)
            }
            // Nobody is told of what made no difference, unless they were
            // told to wait for it.
            Outcome::Same if read => {
                self.tell(
                    "[gypaete: the environment of the project was loaded again: it is the same.]",
                )?;
                Ok(None)
            }
            Outcome::Same => {
                let _ = fs::remove_file(&self.notice);
                Ok(None)
            }
            Outcome::Kept(reason) => {
                let words = format!(
                    "{changed} changed, and the environment of the project could not be loaded \
                     again: commands have the one before. {reason}"
                );
                self.tell(&format!("[gypaete: {words}]"))?;
                Ok(Some(format!("Gypaete: {words}")))
            }
        }
    }

    /// Has the next command of the agent told of something, once.
    fn tell(&self, words: &str) -> Result<(), String> {
        replace(&self.notice, &format!("{words}\n"))
    }

    /// Has `direnv` say what changed since the agent was started, whose
    /// environment is the one of this process.
    fn load(&self) -> Result<Outcome, String> {
        let file = file_of(&self.directory);
        let mut blocked = None;
        if let Some(file) = &file {
            match consent_with_that_of_the_repository(file) {
                Ok(Consent::NotAsked) => {
                    blocked = Some(format!(
                        "It is for the user to allow {}, with `direnv allow` in its directory.",
                        file.display()
                    ));
                }
                Ok(Consent::Denied) => {
                    blocked = Some(format!("The user denied {}.", file.display()));
                }
                Ok(Consent::Allowed) | Err(_) => {}
            }
        } else if std::env::var_os(LOADED_VARIABLE).is_none() {
            return Ok(Outcome::Same);
        }

        // A file that is not allowed is not run: `direnv` then only says
        // what to watch, for it to be loaded once it is.
        let output = Command::new(DIRENV)
            .args(["export", "json"])
            .current_dir(&self.directory)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("direnv cannot be run: {error}"))?;
        let changes = changes_from(&output.stdout)?;
        let trouble = trouble_in(&String::from_utf8_lossy(&output.stderr));
        let failed = blocked.is_some() || !output.status.success();
        self.note_watched(&changes, failed)?;
        if failed {
            let reason = blocked
                .or(trouble)
                .unwrap_or_else(|| format!("direnv failed ({}).", output.status));
            return Ok(Outcome::Kept(reason));
        }

        let script = script_of(&changes);
        let before = fs::read_to_string(&self.script).unwrap_or_default();
        let same = same_environment(&before, &script);
        if !same {
            replace(&self.script, &script)?;
        }
        let fell_back = changes.get(FELL_BACK_VARIABLE).is_some_and(Option::is_some);
        Ok(match trouble {
            trouble if fell_back => Outcome::Kept(trouble.unwrap_or_default()),
            _ if same => Outcome::Same,
            _ => Outcome::Changed,
        })
    }

    /// Keeps the files `direnv` looked at. One that failed did not get to
    /// name them all: those that were known are kept too.
    fn note_watched(
        &self,
        changes: &BTreeMap<String, Option<String>>,
        failed: bool,
    ) -> Result<(), String> {
        let watches = changes.get(WATCHES_VARIABLE).and_then(Option::as_deref);
        let Some(mut files) = watches.and_then(|watches| watched_in(watches.as_ref())) else {
            return Ok(());
        };
        if failed {
            files.extend(self.known());
        }
        files.sort();
        files.dedup();
        replace(&self.watched, &Value::from(files).to_string())
    }

    /// The files the environment is made of, if `direnv` said.
    fn known(&self) -> Vec<String> {
        let noted = fs::read_to_string(&self.watched)
            .ok()
            .and_then(|noted| serde_json::from_str::<Vec<String>>(&noted).ok());
        let mut files = noted
            .or_else(|| watched_in(&std::env::var_os(WATCHES_VARIABLE)?))
            .unwrap_or_default();
        files.retain(|file| {
            !Path::new(file)
                .components()
                .any(|part| part.as_os_str() == CACHE_DIRECTORY)
        });
        files
    }

    fn to_watch(&self) -> Vec<PathBuf> {
        let files = self.known();
        if files.is_empty() {
            let file = file_of(&self.directory);
            let project = file
                .as_deref()
                .and_then(Path::parent)
                .unwrap_or(&self.directory);
            return USUAL_FILES.iter().map(|name| project.join(name)).collect();
        }
        files.into_iter().map(PathBuf::from).collect()
    }
}

fn has_direnv() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join(DIRENV).is_file())
    })
}

/// Writes a file that others read at any time: they find the one before or
/// this one, whole.
fn replace(path: &Path, content: &str) -> Result<(), String> {
    let mut beside = OsString::from(path);
    beside.push(format!(".{}", std::process::id()));
    File::create(&beside)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .and_then(|()| fs::rename(&beside, path))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// The files named by what `direnv` keeps of them, which only it can read.
fn watched_in(watches: &OsStr) -> Option<Vec<String>> {
    let output = Command::new(DIRENV)
        .arg("show_dump")
        .arg(watches)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let files: Vec<Value> = serde_json::from_slice(&output.stdout).ok()?;
    let path = |file: &Value| Some(file.get("path")?.as_str()?.to_owned());
    Some(files.iter().filter_map(path).collect())
}

/// The changes as a script. A name that a shell would not take is left out:
/// it could not be set there.
fn script_of(changes: &BTreeMap<String, Option<String>>) -> String {
    let is_a_name = |name: &str| {
        !name.starts_with(|first: char| first.is_ascii_digit())
            && !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    changes
        .iter()
        .filter(|(name, _)| is_a_name(name))
        .map(|(name, value)| match value {
            Some(value) => format!("export {name}={}\n", shell_word(value)),
            None => format!("unset {name}\n"),
        })
        .collect()
}

/// Whether two scripts make the same environment, but for what `direnv`
/// keeps there for itself.
fn same_environment(one: &str, other: &str) -> bool {
    let of_the_project = |script: &str| {
        script
            .lines()
            .filter(|line| {
                let name = line
                    .strip_prefix("export ")
                    .or_else(|| line.strip_prefix("unset "))
                    .unwrap_or("");
                !OWN_VARIABLES.iter().any(|own| name.starts_with(own))
            })
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    of_the_project(one) == of_the_project(other)
}

/// What went wrong, in what `direnv` and the tools it calls said: from the
/// first line that says it is an error.
fn trouble_in(said: &str) -> Option<String> {
    let plain = without_styles(said);
    let from: Vec<&str> = plain
        .lines()
        .skip_while(|line| !line.contains("error"))
        .map(str::trim_end)
        .collect();
    let trouble = from.join("\n");
    (!trouble.is_empty()).then(|| trouble.chars().take(MAX_TROUBLE_CHARS).collect())
}

/// `text` without the sequences that give it colors: `ESC [`, up to a letter.
fn without_styles(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        if char != '\x1b' {
            plain.push(char);
        } else if chars.next() == Some('[') {
            chars.by_ref().find(char::is_ascii_alphabetic);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changes_are_a_script() {
        let changes = BTreeMap::from([
            ("PATH".to_owned(), Some("/a b:/it's".to_owned())),
            ("OLD".to_owned(), None),
            ("BASH_FUNC_x%%".to_owned(), Some("() { :; }".to_owned())),
            ("DIRENV_DIFF".to_owned(), Some("x".to_owned())),
        ]);
        let script = script_of(&changes);
        assert_eq!(
            script,
            "export DIRENV_DIFF=x\nunset OLD\nexport PATH='/a b:/it'\\''s'\n"
        );
        let later = script.replace("DIFF=x", "DIFF=y");
        assert!(same_environment(&script, &later));
        assert!(!same_environment(&script, "unset OLD\n"));
        let own = "export DIRENV_DIFF=x\nexport NIX_DIRENV_DID_FALLBACK=1\nunset DIRENV_FILE\n";
        assert!(same_environment("", own));
    }

    #[test]
    fn what_went_wrong_is_found_in_what_was_said() {
        assert_eq!(trouble_in("nix-direnv: renewed\n"), None);
        assert_eq!(
            trouble_in(
                "nix-direnv: /app/flake.nix\n\x1b[31;1merror:\x1b[0m syntax error\n  at 307\n"
            )
            .as_deref(),
            Some("error: syntax error\n  at 307")
        );
    }
}
