//! The command line of `gypaete`.

use std::ffi::OsString;
use std::path::PathBuf;

use gypaete_client::SessionId;

pub(crate) const USAGE: &str = "\
Usage: gypaete <command>

Commands:
  list                      List the sessions
  new [options] [-- <program> [<argument>...]]
                            Start a program in a new session, and attach to
                            it; without a program, start your shell
      -n, --name <name>         Name the session
      -C, --cwd <directory>     Start the program there, not in the current
                                directory
      -d, --detached            Do not attach: print the session and return
  attach <session>          Show a session in this terminal; Ctrl+\\ detaches
  close <session>...        End sessions: their programs are hung up on
  daemon                    Run the daemon in the foreground; the other
                            commands start one when none is running

Options:
  -h, --help                Print this help
  -V, --version             Print the version

Environment:
  GYPAETE_RUNTIME_DIR       Where the sockets are, instead of a directory
                            under $XDG_RUNTIME_DIR
  GYPAETE_LOG               What is logged: off, error, warn (the default),
                            info, debug or trace
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Version,
    List,
    New(New),
    Attach(SessionId),
    Close(Vec<SessionId>),
    Daemon,
    /// Runs the host of one session. Started by the daemon, not by hand:
    /// the arguments are those of `HostConfig::from_args`.
    Host(Vec<OsString>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct New {
    pub(crate) name: String,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) detached: bool,
    pub(crate) program: Vec<String>,
}

/// Parses the arguments that follow the name of the program. The error is a
/// sentence for the user.
pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Err("a command is expected".to_owned());
    };
    // The arguments of a host are paths and a command line: they are passed
    // on as they are, valid Unicode or not.
    if command == "host" {
        return Ok(Command::Host(args.collect()));
    }

    let mut rest = Vec::new();
    for arg in args {
        match arg.into_string() {
            Ok(arg) => rest.push(arg),
            Err(arg) => return Err(format!("{} is not valid Unicode", arg.display())),
        }
    }
    let command = command.to_string_lossy().into_owned();
    match command.as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" => Ok(Command::Version),
        "list" | "ls" => no_arguments(&command, &rest).map(|()| Command::List),
        "daemon" => no_arguments(&command, &rest).map(|()| Command::Daemon),
        "new" => parse_new(rest).map(Command::New),
        "attach" => match rest.as_slice() {
            [session] if !session.starts_with('-') => {
                Ok(Command::Attach(SessionId::new(session.as_str())))
            }
            _ => Err("attach expects one session".to_owned()),
        },
        "close" => {
            if rest.is_empty() || rest.iter().any(|session| session.starts_with('-')) {
                return Err("close expects one session or more".to_owned());
            }
            Ok(Command::Close(
                rest.into_iter().map(SessionId::new).collect(),
            ))
        }
        _ => Err(format!("{command:?} is not a command")),
    }
}

fn no_arguments(command: &str, rest: &[String]) -> Result<(), String> {
    match rest.first() {
        Some(unexpected) => Err(format!("{command} takes no argument, got {unexpected:?}")),
        None => Ok(()),
    }
}

fn parse_new(args: Vec<String>) -> Result<New, String> {
    let mut new = New::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        // Options may be written `--name=value` as well as `--name value`.
        let (option, inline) = match arg.split_once('=') {
            Some((option, value)) if option.starts_with("--") => (option, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{option} expects a value"))
        };
        match option {
            "--" => {
                new.program = args.collect();
                if new.program.is_empty() {
                    return Err("a program is expected after --".to_owned());
                }
                break;
            }
            "-n" | "--name" => new.name = value()?,
            "-C" | "--cwd" => new.cwd = Some(PathBuf::from(value()?)),
            "-d" | "--detached" => new.detached = true,
            _ if option.starts_with('-') => return Err(format!("new has no option {option}")),
            _ => {
                return Err(format!(
                    "unexpected argument {arg:?}; a program is given after --"
                ));
            }
        }
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Command, String> {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn commands_are_recognised() {
        assert_eq!(parse_words(&["list"]), Ok(Command::List));
        assert_eq!(parse_words(&["ls"]), Ok(Command::List));
        assert_eq!(parse_words(&["daemon"]), Ok(Command::Daemon));
        assert_eq!(parse_words(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_words(&["-V"]), Ok(Command::Version));
        assert_eq!(
            parse_words(&["attach", "3"]),
            Ok(Command::Attach(SessionId::new("3")))
        );
        assert_eq!(
            parse_words(&["close", "1", "2"]),
            Ok(Command::Close(vec![
                SessionId::new("1"),
                SessionId::new("2")
            ]))
        );
        // A host receives its arguments untouched.
        assert_eq!(
            parse_words(&["host", "--socket", "/run/x.sock", "--", "sh", "--help"]),
            Ok(Command::Host(
                ["--socket", "/run/x.sock", "--", "sh", "--help"]
                    .map(OsString::from)
                    .to_vec()
            ))
        );
    }

    #[test]
    fn new_takes_options_then_a_program() {
        assert_eq!(parse_words(&["new"]), Ok(Command::New(New::default())));
        assert_eq!(
            parse_words(&[
                "new", "-d", "--name", "api", "-C", "/srv", "--", "claude", "--name", "-d"
            ]),
            Ok(Command::New(New {
                name: "api".to_owned(),
                cwd: Some(PathBuf::from("/srv")),
                detached: true,
                program: vec!["claude".to_owned(), "--name".to_owned(), "-d".to_owned()],
            }))
        );
        assert_eq!(
            parse_words(&["new", "--name=a=b", "--cwd=/tmp"]),
            Ok(Command::New(New {
                name: "a=b".to_owned(),
                cwd: Some(PathBuf::from("/tmp")),
                ..New::default()
            }))
        );
    }

    #[test]
    fn mistakes_are_explained() {
        for (words, message) in [
            (&[][..], "a command is expected"),
            (&["frobnicate"], "\"frobnicate\" is not a command"),
            (&["list", "all"], "list takes no argument, got \"all\""),
            (&["attach"], "attach expects one session"),
            (&["attach", "1", "2"], "attach expects one session"),
            (&["close"], "close expects one session or more"),
            (&["new", "--name"], "--name expects a value"),
            (&["new", "--bogus"], "new has no option --bogus"),
            (&["new", "--"], "a program is expected after --"),
            (
                &["new", "claude"],
                "unexpected argument \"claude\"; a program is given after --",
            ),
        ] {
            assert_eq!(parse_words(words), Err(message.to_owned()), "{words:?}");
        }
    }
}
