//! `gypaete --computer <name> <command>`: a command for the daemon of
//! another computer, which the link carries (ADR 0050), and the commands of
//! the link itself, `gypaete pair` and `gypaete computer`, which are those
//! of `gypaete-link`. `gypaete voice` is handed over to `gypaete-voice` in
//! the same way.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::process::ExitCode;
use std::sync::{OnceLock, mpsc};

use gypaete_client::{Client, ClientEvent, link_program, voice_program};
use gypaete_proto::local::{RuntimeDir, is_computer_name};
use gypaete_proto::software::{Release, Version};

use crate::args::Command;
use crate::{SOFTWARE, STOP_PATIENCE, explain};

/// The computer the command is for, when it is not this one.
static ELSEWHERE: OnceLock<String> = OnceLock::new();

/// What the arguments ask once `--computer` is taken out of them.
pub(crate) enum Arguments {
    /// A command of this program, maybe for another computer.
    Gypaete(Vec<OsString>),
    /// A command of the link.
    Link(Vec<OsString>),
    /// A command of `gypaete-voice`, without the word `voice`.
    Voice(Vec<OsString>),
}

/// Takes `--computer <name>`, or `--computer=<name>`, from the front of the
/// arguments, and tells the commands of the link from those of this
/// program.
pub(crate) fn take(mut args: Vec<OsString>) -> Result<Arguments, String> {
    let first = args
        .first()
        .and_then(|arg| arg.to_str())
        .unwrap_or_default();
    let name = if first == "--computer" {
        if args.len() < 2 {
            return Err("--computer expects the name of a paired computer".to_owned());
        }
        args.remove(0);
        Some(args.remove(0))
    } else if let Some(name) = first.strip_prefix("--computer=") {
        let name = OsString::from(name);
        args.remove(0);
        Some(name)
    } else {
        None
    };
    let command = args.first().and_then(|arg| arg.to_str());
    if matches!(command, Some("pair" | "computer")) {
        if name.is_some() {
            return Err(
                "pairing and the list of computers are those of this computer: type them \
                 without --computer"
                    .to_owned(),
            );
        }
        return Ok(Arguments::Link(args));
    }
    if command == Some("voice") {
        if name.is_some() {
            return Err(
                "what is said is written on the computer it is said on: type it without --computer"
                    .to_owned(),
            );
        }
        args.remove(0);
        return Ok(Arguments::Voice(args));
    }
    if let Some(name) = name {
        let name = name
            .into_string()
            .ok()
            .filter(|name| is_computer_name(name))
            .ok_or("--computer expects the name of a paired computer")?;
        let _ = ELSEWHERE.set(name);
    }
    Ok(Arguments::Gypaete(args))
}

/// The paired computer the command is for, if it is not this one.
pub(crate) fn elsewhere() -> Option<&'static str> {
    ELSEWHERE.get().map(String::as_str)
}

/// Refuses what has no meaning on another computer: what the agent of a
/// session of this one types, and what the programs of Gypaete run.
pub(crate) fn check(command: &Command) -> Result<(), String> {
    let Some(name) = elsewhere() else {
        return Ok(());
    };
    match command {
        Command::Help
        | Command::Version
        | Command::List
        | Command::New(_)
        | Command::Attach(_)
        | Command::Close(_)
        | Command::RepoAdd { .. }
        | Command::RepoList
        | Command::RepoRemove(_)
        | Command::RepoJoin { .. }
        | Command::Project { .. }
        | Command::WorktreeList { .. }
        | Command::WorktreeRemove { .. }
        | Command::DaemonStop
        | Command::DaemonRestart => Ok(()),
        Command::Daemon { .. } => Err(format!(
            "the daemon of {name} runs there: `gypaete --computer {name} daemon restart` replaces it"
        )),
        _ => Err(format!(
            "that command is for the agent of a session of this computer, not for {name}"
        )),
    }
}

/// Connects to the daemon of the computer, through the link, which is
/// started if it does not run.
pub(crate) fn connect(name: &str) -> Result<Client, String> {
    Client::connect_to_computer(
        &RuntimeDir::from_env(),
        name,
        &link_program(),
        &SOFTWARE,
        |_| {},
    )
    .map_err(explain)
}

/// Asks the daemon of the computer to stop, and returns once it has hung
/// up. The next connection starts the daemon installed there.
pub(crate) fn stop(name: &str) -> Result<(), String> {
    let (hung_up, gone) = mpsc::channel();
    let on_event = move |event| {
        if event == ClientEvent::Disconnected {
            let _ = hung_up.send(());
        }
    };
    let client = Client::connect_to_computer(
        &RuntimeDir::from_env(),
        name,
        &link_program(),
        &SOFTWARE,
        on_event,
    )
    .map_err(explain)?;
    client.stop_daemon().map_err(|error| {
        let there = Release::of(client.daemon());
        let is_ahead = there.is_some_and(|there| there.version > Version::HERE);
        if error.is_unsupported() && !is_ahead {
            format!(
                "the daemon of {name}, {}, is too old to be asked to stop: `gypaete daemon \
                 restart` there replaces it",
                client.daemon()
            )
        } else {
            explain(error)
        }
    })?;
    gone.recv_timeout(STOP_PATIENCE)
        .map_err(|_| format!("the daemon of {name} agreed to stop and has not hung up"))
}

/// Becomes `gypaete-link`, with the same arguments.
pub(crate) fn link(args: Vec<OsString>) -> ExitCode {
    become_program(std::process::Command::new(link_program()).args(args))
}

/// Becomes `gypaete-voice`, with the arguments that follow `voice`.
pub(crate) fn voice(args: Vec<OsString>) -> ExitCode {
    // The drivers of graphics cards that are not there say so each time.
    become_program(
        std::process::Command::new(voice_program())
            .args(args)
            .env("MESA_LOG", "null"),
    )
}

fn become_program(program: &mut std::process::Command) -> ExitCode {
    let error = program.exec();
    let program = program.get_program().display();
    eprintln!("gypaete: cannot run {program}: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_voice_is_that_of_this_computer() {
        let Ok(Arguments::Voice(args)) = take(words(&["voice", "try", "qwen3"])) else {
            panic!("voice is for its own program");
        };
        assert_eq!(args, words(&["try", "qwen3"]));
        assert!(take(words(&["--computer", "x", "voice", "try"])).is_err());
    }

    #[test]
    fn pairing_and_the_list_of_computers_are_commands_of_the_link() {
        let Ok(Arguments::Link(args)) = take(words(&["pair", "with", "x"])) else {
            panic!("pair is for the link");
        };
        assert_eq!(args, words(&["pair", "with", "x"]));
        assert!(matches!(
            take(words(&["computer", "list"])),
            Ok(Arguments::Link(_))
        ));
        assert!(take(words(&["--computer", "desk", "computer", "list"])).is_err());
        assert!(matches!(
            take(words(&["list"])),
            Ok(Arguments::Gypaete(args)) if args == words(&["list"])
        ));
    }

    #[test]
    fn a_computer_is_named_before_the_command() {
        assert!(take(words(&["--computer"])).is_err());
        assert!(take(words(&["--computer", "../up", "list"])).is_err());
        assert!(take(words(&["--computer=", "list"])).is_err());
        let Ok(Arguments::Gypaete(args)) = take(words(&["--computer", "desk", "list"])) else {
            panic!("a command for another computer");
        };
        assert_eq!(args, words(&["list"]));
        assert_eq!(elsewhere(), Some("desk"));
        assert!(check(&Command::List).is_ok());
        assert!(check(&Command::Follow("x".to_owned())).is_err());
        assert!(check(&Command::Daemon { replace: false }).is_err());
    }
}
