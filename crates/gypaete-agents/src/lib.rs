//! What Gypaete knows of each coding agent (ADR 0003, ADR 0017): how to
//! start it so that it reports what it does, and what its reports mean.
//!
//! An agent is a program with a terminal interface. Gypaete does not read
//! its screen: the agent is started with hooks, commands of its own that it
//! runs when something happens to it. Each hook runs `gypaete hook <agent>`,
//! which turns what the agent says into an [`AgentEvent`] and hands it to
//! the daemon.
//!
//! Everything that differs from one agent to the next lives here, one module
//! per agent. The rest of the code base only knows [`Agent`].

mod claude;

use std::io;
use std::path::{Path, PathBuf};

use gypaete_proto::AgentEvent;

/// What a client asks for when a program must be started as it is, whatever
/// its name.
pub const NO_AGENT: &str = "none";

/// An agent Gypaete knows how to start and how to listen to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    /// Claude Code.
    Claude,
}

/// What an agent is started with.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    /// The arguments it was asked to be started with.
    pub args: &'a [String],
    /// Where it starts: a relative path in its arguments is read from there.
    pub cwd: &'a Path,
    /// A directory of the session's own, for the files the agent must be
    /// given. It is created if needed.
    pub dir: &'a Path,
    /// The `gypaete` program its hooks run.
    pub hook_program: &'a Path,
    /// The conversation to take up again, as the agent named it in what it
    /// reported ([`AgentEvent::conversation`]): the agent is started again
    /// in a session that was stopped. Empty to start it as it was asked.
    pub conversation: &'a str,
}

#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    #[error("failed to write {path}")]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// The agent was given settings of the user's own, which the hooks must
    /// be added to, and they cannot be used.
    #[error("the settings given to the agent cannot be read: {0}")]
    Settings(String),
    #[error("{0} cannot be written in the settings of an agent")]
    Path(PathBuf),
}

impl Agent {
    pub const ALL: &[Agent] = &[Agent::Claude];

    /// The name of the agent in a command line and in a session.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|agent| agent.name() == name)
    }

    /// The agent a program is, going by the name of its file.
    pub fn of_program(program: &str) -> Option<Self> {
        let file = Path::new(program).file_name()?.to_str()?;
        Self::ALL.iter().copied().find(|agent| agent.name() == file)
    }

    /// The agent to start `program` as, given what the client asked for:
    /// nothing (told from the program), [`NO_AGENT`], or a name. The error
    /// is a name that is not one.
    pub fn resolve<'a>(asked: &'a str, program: &str) -> Result<Option<Self>, &'a str> {
        match asked {
            "" => Ok(Self::of_program(program)),
            NO_AGENT => Ok(None),
            name => Self::from_name(name).map(Some).ok_or(name),
        }
    }

    /// Makes what the agent needs to report its status, and returns the
    /// arguments to start it with instead of `start.args`.
    pub fn prepare(self, start: Start<'_>) -> Result<Vec<String>, PrepareError> {
        match self {
            Agent::Claude => claude::prepare(start),
        }
    }

    /// What the agent says with one hook: `payload` is what it gave the hook
    /// on its standard input. `None` for what says nothing of its status.
    pub fn event(self, payload: &[u8]) -> Option<AgentEvent> {
        match self {
            Agent::Claude => claude::event(payload),
        }
    }
}

/// `text` as one word of a POSIX shell command.
fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+:@%".contains(&byte));
    if plain {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_told_from_their_program() {
        assert_eq!(Agent::of_program("claude"), Some(Agent::Claude));
        assert_eq!(
            Agent::of_program("/etc/profiles/per-user/someone/bin/claude"),
            Some(Agent::Claude)
        );
        assert_eq!(Agent::of_program("claude-wrapper"), None);
        assert_eq!(Agent::of_program("sh"), None);
        assert_eq!(Agent::of_program(""), None);
    }

    #[test]
    fn a_client_can_name_the_agent_or_refuse_one() {
        assert_eq!(Agent::resolve("", "claude"), Ok(Some(Agent::Claude)));
        assert_eq!(Agent::resolve("", "sh"), Ok(None));
        assert_eq!(Agent::resolve("none", "claude"), Ok(None));
        assert_eq!(
            Agent::resolve("claude", "my-wrapper"),
            Ok(Some(Agent::Claude))
        );
        assert_eq!(Agent::resolve("clod", "claude"), Err("clod"));
        for agent in Agent::ALL {
            assert_eq!(Agent::from_name(agent.name()), Some(*agent));
            assert_ne!(agent.name(), NO_AGENT);
        }
    }

    #[test]
    fn shell_words_are_quoted_when_needed() {
        assert_eq!(
            shell_word("/nix/store/abc-gypaete/bin/gypaete"),
            "/nix/store/abc-gypaete/bin/gypaete"
        );
        assert_eq!(
            shell_word("/home/some one/gypaete"),
            "'/home/some one/gypaete'"
        );
        assert_eq!(shell_word("it's"), r"'it'\''s'");
        assert_eq!(shell_word("$HOME;x"), "'$HOME;x'");
        assert_eq!(shell_word(""), "''");
    }
}
