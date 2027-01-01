//! The agents that are offered where something is started (ADR 0024).
//!
//! Which agents exist is not stored: Gypaete knows a few by name, and
//! looks for the program of each when it is asked. What is stored is what
//! the user chose among them: those that are offered, and the one that is
//! started where no choice is given. Until they choose, every agent that
//! is installed is offered, and the first of them is preferred.
//!
//! Everything here touches the disk: it is called from a thread of its
//! own, never from the one that owns the state of the daemon.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gypaete_agents::{Agent, KNOWN, Known};
use gypaete_proto::{AgentInfo, ErrorCode, ErrorReply};
use serde_json::{Value, json};

use crate::files;

const FILE_NAME: &str = "agents.json";

/// The version of the file this program writes. A file of another version
/// is left alone.
const FILE_VERSION: u64 = 1;

/// What the user chose, as the file holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Choice {
    /// The names of the agents that are offered.
    offered: Vec<String>,
    /// The name of the one that is preferred; empty for none.
    preferred: String,
}

#[derive(Debug)]
pub(crate) struct Agents {
    /// What the daemon keeps from one run to the next.
    data_dir: PathBuf,
    /// One change at a time.
    changing: Mutex<()>,
}

impl Agents {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            changing: Mutex::new(()),
        }
    }

    /// Every agent Gypaete knows by name, with whether its program is in
    /// one of the directories `path` lists, as `PATH` does, and what the
    /// user chose. Without `path`, the `PATH` of the daemon.
    pub(crate) fn list(&self, path: &str) -> Result<Vec<AgentInfo>, ErrorReply> {
        let choice = self.load()?;
        let path = if path.is_empty() {
            std::env::var_os("PATH").unwrap_or_default()
        } else {
            OsString::from(path)
        };
        Ok(describe(choice.as_ref(), |known| known.find(&path)))
    }

    /// Every agent Gypaete knows, for one to be proposed: those the user
    /// keeps are offered, and all of them until they choose. Where they are
    /// is for the client that starts one to say.
    pub(crate) fn to_propose(&self) -> Result<Vec<AgentInfo>, ErrorReply> {
        let choice = self.load()?;
        let mut agents = describe(choice.as_ref(), |_| None);
        if choice.is_none() {
            for agent in &mut agents {
                agent.offered = true;
            }
        }
        Ok(agents)
    }

    /// Keeps what the user chose: the agents that are offered and, among
    /// them, the one that is preferred, if any.
    pub(crate) fn set(&self, offered: &[String], preferred: &str) -> Result<(), ErrorReply> {
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(unknown) = offered.iter().find(|name| Known::from_name(name).is_none()) {
            return Err(invalid(format!("no agent is called {unknown:?}")));
        }
        if !preferred.is_empty() && !offered.iter().any(|name| name == preferred) {
            return Err(invalid(format!(
                "{preferred} is not among the agents that are offered: it cannot be the one that \
                 is preferred"
            )));
        }
        // A file that cannot be read is not written over: it may hold what
        // a later Gypaete put there.
        self.load()?;
        let choice = Choice {
            // In the order they are listed in, each once.
            offered: KNOWN
                .iter()
                .filter(|known| offered.iter().any(|name| name == known.name))
                .map(|known| known.name.to_owned())
                .collect(),
            preferred: preferred.to_owned(),
        };
        files::replace(&self.data_dir, FILE_NAME, &render(&choice))
    }

    /// What the user chose; `None` until they do.
    fn load(&self) -> Result<Option<Choice>, ErrorReply> {
        let path = self.data_dir.join(FILE_NAME);
        let Some(text) = files::read(&path)? else {
            return Ok(None);
        };
        parse(&text).map(Some).map_err(|reason| {
            failed(format!(
                "the choice of agents, {}, cannot be used: {reason}",
                path.display()
            ))
        })
    }
}

/// The agents, given what the user chose and where the program of each
/// is, if it is there.
fn describe(choice: Option<&Choice>, find: impl Fn(&Known) -> Option<PathBuf>) -> Vec<AgentInfo> {
    let mut agents: Vec<AgentInfo> = KNOWN
        .iter()
        .map(|known| {
            let found = find(known);
            let installed = found.is_some();
            AgentInfo {
                name: known.name.to_owned(),
                label: known.label.to_owned(),
                // Started from where it was found: what is offered is what
                // was looked at.
                program: found
                    .as_deref()
                    .map_or(Path::new(known.program), |found| found)
                    .to_string_lossy()
                    .into_owned(),
                installed,
                offered: match choice {
                    Some(choice) => choice.offered.iter().any(|name| name == known.name),
                    // Nothing was chosen: what is there is offered.
                    None => installed,
                },
                preferred: choice.is_some_and(|choice| choice.preferred == known.name),
                reports_status: known.reports_status(),
                can_be_told: known.can_be_told(),
                models: Agent::from_name(known.name).map_or_else(Vec::new, Agent::models),
                // Those Gypaete has an adapter for are those it knows how
                // to start on a message.
                takes_a_request: Agent::from_name(known.name).is_some(),
                converses: Agent::from_name(known.name).is_some_and(Agent::converses),
            }
        })
        .collect();
    if choice.is_none()
        && let Some(first) = agents.iter_mut().find(|agent| agent.installed)
    {
        first.preferred = true;
    }
    agents
}

fn parse(text: &str) -> Result<Choice, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("it does not say which version it is")?;
    if version != FILE_VERSION {
        return Err(format!(
            "it is of version {version}, and this Gypaete reads version {FILE_VERSION}"
        ));
    }
    let offered = value
        .get("offered")
        .and_then(Value::as_array)
        .ok_or("it holds no list of the agents that are offered")?
        .iter()
        .map(|name| name.as_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
        .ok_or("an agent in it is not named by a text")?;
    let preferred = match value.get("preferred") {
        None => String::new(),
        Some(name) => name
            .as_str()
            .ok_or("the agent that is preferred is not named by a text")?
            .to_owned(),
    };
    Ok(Choice { offered, preferred })
}

fn render(choice: &Choice) -> String {
    let mut text = format!(
        "{:#}",
        json!({
            "version": FILE_VERSION,
            "offered": choice.offered,
            "preferred": choice.preferred,
        })
    );
    text.push('\n');
    text
}

fn invalid(message: impl Into<String>) -> ErrorReply {
    ErrorReply::new(ErrorCode::Invalid, message)
}

fn failed(message: impl Into<String>) -> ErrorReply {
    ErrorReply::new(ErrorCode::Failed, message)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A data directory that goes away with the test.
    struct Kept(PathBuf);

    impl Kept {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            Self(std::env::temp_dir().join(format!(
                "gypaete-daemon-agents-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )))
        }

        fn agents(&self) -> Agents {
            Agents::new(self.0.join("data"))
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Name, installed, offered, preferred.
    fn summary(agents: &[AgentInfo]) -> Vec<(&str, bool, bool, bool)> {
        agents
            .iter()
            .map(|agent| {
                (
                    agent.name.as_str(),
                    agent.installed,
                    agent.offered,
                    agent.preferred,
                )
            })
            .collect()
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn until_the_user_chooses_what_is_installed_is_offered() {
        let there = |known: &Known| {
            matches!(known.name, "codex" | "vibe").then(|| Path::new("/bin").join(known.program))
        };
        let agents = describe(None, there);
        assert_eq!(
            summary(&agents),
            [
                ("claude", false, false, false),
                // The first that is there is the one started without a
                // choice.
                ("codex", true, true, true),
                ("opencode", false, false, false),
                ("vibe", true, true, false),
            ]
        );
        assert_eq!(agents[0].label, "Claude Code");
        // What is not there is known by its name, and what is by where it
        // is.
        assert_eq!(agents[0].program, "claude");
        assert_eq!(agents[1].program, "/bin/codex");
        assert!(agents[0].reports_status);
        assert!(agents[1].reports_status);
        assert!(!agents[2].reports_status);
        assert!(agents[0].can_be_told);
        assert!(!agents[1].can_be_told);

        // Nothing is installed: nothing is offered, and nothing preferred.
        assert!(
            describe(None, |_| None)
                .iter()
                .all(|agent| !agent.offered && !agent.preferred)
        );
    }

    #[test]
    fn what_the_user_chose_is_what_is_offered() {
        let choice = Choice {
            offered: names(&["claude", "opencode"]),
            preferred: "opencode".to_owned(),
        };
        let agents = describe(Some(&choice), |known| {
            (known.name != "opencode").then(|| PathBuf::from(known.program))
        });
        assert_eq!(
            summary(&agents),
            [
                ("claude", true, true, false),
                ("codex", true, false, false),
                // Chosen, and no longer there: both are said.
                ("opencode", false, true, true),
                ("vibe", true, false, false),
            ]
        );
        // None is preferred when the user wants none to be.
        let none = Choice {
            offered: names(&["claude"]),
            preferred: String::new(),
        };
        assert!(
            describe(Some(&none), |known| Some(PathBuf::from(known.program)))
                .iter()
                .all(|agent| !agent.preferred)
        );
    }

    #[test]
    fn the_choice_is_kept_from_one_daemon_to_the_next() {
        let kept = Kept::new();
        let agents = kept.agents();
        let offered = |agents: &Agents| -> Vec<String> {
            agents
                .list("/nowhere")
                .expect("listed")
                .into_iter()
                .filter(|agent| agent.offered)
                .map(|agent| agent.name)
                .collect()
        };
        // Nothing is installed in a directory that does not exist.
        assert!(offered(&agents).is_empty());

        agents
            .set(&names(&["vibe", "claude", "vibe"]), "vibe")
            .expect("kept");
        assert_eq!(offered(&agents), ["claude", "vibe"]);
        // In the order of the list, each once. The order of the keys is
        // that of the JSON library, which depends on how it was built.
        let written = std::fs::read_to_string(agents.data_dir.join(FILE_NAME)).expect("the file");
        assert!(written.ends_with("}\n"), "{written:?}");
        assert_eq!(
            serde_json::from_str::<Value>(&written).expect("JSON"),
            serde_json::json!({
                "version": 1,
                "offered": ["claude", "vibe"],
                "preferred": "vibe",
            })
        );

        let next = kept.agents();
        assert_eq!(offered(&next), ["claude", "vibe"]);
        let listed = next.list("/nowhere").expect("listed");
        assert_eq!(
            listed
                .iter()
                .filter(|agent| agent.preferred)
                .map(|agent| agent.name.as_str())
                .collect::<Vec<_>>(),
            ["vibe"]
        );

        // The user can want none.
        next.set(&[], "").expect("kept");
        assert!(offered(&next).is_empty());
    }

    #[test]
    fn a_choice_that_makes_no_sense_is_refused_and_changes_nothing() {
        let kept = Kept::new();
        let agents = kept.agents();
        agents.set(&names(&["claude"]), "claude").expect("kept");
        let before = std::fs::read_to_string(agents.data_dir.join(FILE_NAME)).expect("the file");

        let unknown = agents
            .set(&names(&["claude", "clod"]), "claude")
            .expect_err("refused");
        assert_eq!(unknown.code, ErrorCode::Invalid);
        assert_eq!(unknown.message, "no agent is called \"clod\"");
        let not_offered = agents
            .set(&names(&["claude"]), "codex")
            .expect_err("refused");
        assert_eq!(not_offered.code, ErrorCode::Invalid);
        assert!(not_offered.message.starts_with("codex is not among"));
        assert_eq!(
            std::fs::read_to_string(agents.data_dir.join(FILE_NAME)).expect("the file"),
            before
        );
    }

    #[test]
    fn a_file_this_version_cannot_read_is_refused_and_left_alone() {
        let kept = Kept::new();
        let agents = kept.agents();
        std::fs::create_dir_all(&agents.data_dir).expect("create the directory");
        let later = r#"{"version": 2, "offered": ["claude"], "more": true}"#;
        std::fs::write(agents.data_dir.join(FILE_NAME), later).expect("write the file");

        let refused = agents.list("").expect_err("refused");
        assert_eq!(refused.code, ErrorCode::Failed);
        assert!(
            refused
                .message
                .ends_with("it is of version 2, and this Gypaete reads version 1"),
            "{}",
            refused.message
        );
        agents.set(&names(&["codex"]), "").expect_err("refused");
        assert_eq!(
            std::fs::read_to_string(agents.data_dir.join(FILE_NAME)).expect("the file"),
            later
        );

        let refused = |text: &str| parse(text).expect_err("refused");
        assert_eq!(
            refused(r#"{"offered": []}"#),
            "it does not say which version it is"
        );
        assert_eq!(
            refused(r#"{"version": 1}"#),
            "it holds no list of the agents that are offered"
        );
        assert_eq!(
            refused(r#"{"version": 1, "offered": [1]}"#),
            "an agent in it is not named by a text"
        );
        assert_eq!(
            parse(r#"{"version": 1, "offered": ["claude"]}"#),
            Ok(Choice {
                offered: names(&["claude"]),
                preferred: String::new(),
            })
        );
    }
}
