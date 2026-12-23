//! The `gypaete` command: the daemon, the host of a session, and a client
//! for the terminal. One program for the three, so that a daemon always
//! finds the host that goes with it, and a client the daemon.

mod args;
mod attach;
mod render;
mod tty;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::process::ExitCode;
use std::sync::Arc;

use gypaete_client::{Client, CreateSession, SessionId, SessionInfo, daemon_program};
use gypaete_daemon::{Daemon, DaemonConfig, DaemonError, ProcessLauncher, Report};
use gypaete_host::HostConfig;
use gypaete_proto::local::{READY_LINE, RuntimeDir};

use crate::args::{Command, New};
use crate::attach::Ending;

/// How this program names itself to a daemon.
const SOFTWARE: &str = concat!("gypaete ", env!("CARGO_PKG_VERSION"));

fn main() -> ExitCode {
    logger::init();
    let command = match args::parse(std::env::args_os().skip(1)) {
        Ok(command) => command,
        Err(message) => {
            say(&format!("gypaete: {message}\n\n{}", args::USAGE.trim_end()));
            return ExitCode::from(2);
        }
    };
    match run(command) {
        Ok(code) => code,
        Err(message) => {
            say(&format!("gypaete: {message}"));
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::Help => print(args::USAGE.trim_end()),
        Command::Version => print(SOFTWARE),
        Command::Daemon => return daemon(),
        Command::Host(args) => return host(args),
        Command::List => {
            let sessions = connect()?.list_sessions().map_err(explain)?;
            if sessions.is_empty() {
                say("No session.");
            } else {
                let home = std::env::var("HOME").unwrap_or_default();
                print(table(&sessions, &home).trim_end());
            }
        }
        Command::New(new) => return create(&connect()?, new),
        Command::Attach(session) => return attach_to(&connect()?, &session),
        Command::Close(sessions) => {
            let client = connect()?;
            let mut code = ExitCode::SUCCESS;
            for session in sessions {
                if let Err(error) = client.close_session(&session) {
                    say(&format!("gypaete: {}", explain(error)));
                    code = ExitCode::FAILURE;
                }
            }
            return Ok(code);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Writes a line for the user. A closed standard output, as when the
/// reader of a pipe has left, is not worth a panic.
fn print(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// Writes a line that is not a result: an error, or a remark.
fn say(line: &str) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

fn explain(error: impl std::error::Error) -> String {
    Report(&error).to_string()
}

/// Connects to the daemon, starting it if none is running.
fn connect() -> Result<Client, String> {
    Client::connect_or_start(&RuntimeDir::from_env(), &daemon_program(), SOFTWARE, |_| {})
        .map_err(explain)
}

/// Runs the daemon until it is killed. Whoever started it reads one line on
/// its standard output, which says that a daemon is ready: this one, or the
/// one that was there before.
fn daemon() -> Result<ExitCode, String> {
    let program = std::env::current_exe()
        .map_err(|error| format!("cannot tell where this program is: {error}"))?;
    let started = Daemon::start(DaemonConfig {
        runtime_dir: RuntimeDir::from_env(),
        launcher: Arc::new(ProcessLauncher { program }),
    });
    match started {
        Ok(daemon) => {
            print(READY_LINE);
            daemon.wait();
        }
        Err(DaemonError::AlreadyRunning) => {
            print(READY_LINE);
            say("gypaete: a daemon is already running");
        }
        Err(error) => return Err(explain(error)),
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs the host of one session until the session is closed. The daemon
/// that started it reads one line on its standard output: that the host is
/// ready, or why it cannot be.
fn host(args: Vec<OsString>) -> Result<ExitCode, String> {
    let served = HostConfig::from_args(args)
        .and_then(|config| gypaete_host::serve(config, || print(READY_LINE)).map_err(explain));
    match served {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(reason) => {
            print(&reason.replace('\n', " "));
            Err(reason)
        }
    }
}

fn create(client: &Client, new: New) -> Result<ExitCode, String> {
    if !new.detached && !tty::is_interactive() {
        return Err("attaching needs a terminal on standard input and output; \
             --detached starts the session without attaching"
            .to_owned());
    }
    let cwd = match &new.cwd {
        Some(cwd) => std::path::absolute(cwd),
        None => std::env::current_dir(),
    }
    .map_err(|error| format!("cannot tell which directory to start in: {error}"))?;
    let cwd = cwd
        .into_os_string()
        .into_string()
        .map_err(|cwd| format!("{} is not valid Unicode", cwd.display()))?;
    let (size, cell_pixels) = tty::size().unwrap_or_default();

    let mut program = new.program.into_iter();
    let session = client
        .create_session(CreateSession {
            program: program.next().unwrap_or_default(),
            args: program.collect(),
            cwd,
            // The program runs as if started here: with the variables of the
            // shell this command was typed in, not those of the daemon.
            env: std::env::vars_os()
                .filter_map(|(name, value)| {
                    Some((name.into_string().ok()?, value.into_string().ok()?))
                })
                .collect(),
            size,
            cell_pixels,
            name: new.name,
        })
        .map_err(explain)?;

    if new.detached {
        print(session.id.as_str());
        Ok(ExitCode::SUCCESS)
    } else {
        attach_to(client, &session.id)
    }
}

fn attach_to(client: &Client, session: &SessionId) -> Result<ExitCode, String> {
    match attach::attach(client, session)? {
        Ending::Detached => say(&format!("[detached from session {session}]")),
        Ending::Exited(exit) => say(&format!(
            "[session {session}: {}; `gypaete close {session}` forgets it]",
            attach::describe_exit(exit)
        )),
        Ending::Closed => say(&format!("[session {session} was closed]")),
        Ending::Disconnected => {
            return Err(format!(
                "the connection to the daemon was lost; session {session} may still be running"
            ));
        }
        Ending::Terminated => return Ok(ExitCode::FAILURE),
    }
    Ok(ExitCode::SUCCESS)
}

/// The sessions, one per line, in columns.
fn table(sessions: &[SessionInfo], home: &str) -> String {
    let mut rows = vec![["ID", "STATE", "NAME", "COMMAND", "DIRECTORY"].map(str::to_owned)];
    rows.extend(sessions.iter().map(|session| {
        let state = match session.exit {
            None => "running".to_owned(),
            Some(exit) => match exit.code {
                Some(code) => format!("exited {code}"),
                None => "exited".to_owned(),
            },
        };
        // What the user called it, else what the program calls itself.
        let name = [&session.name, &session.title]
            .into_iter()
            .find(|name| !name.is_empty())
            .map_or("-", String::as_str);
        let mut command = session.program.clone();
        for arg in &session.args {
            command.push(' ');
            command.push_str(arg);
        }
        let directory = match session.cwd.strip_prefix(home) {
            Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
                format!("~{rest}")
            }
            _ => session.cwd.clone(),
        };
        [
            session.id.to_string(),
            state,
            shorten(name, 32),
            shorten(&command, 40),
            directory,
        ]
    }));

    let widths: Vec<usize> = (0..4)
        .map(|column| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut table = String::new();
    for row in &rows {
        for (cell, width) in row.iter().zip(&widths) {
            let _ = write!(table, "{cell:width$}  ");
        }
        // The last column is not padded.
        table.push_str(&row[4]);
        table.push('\n');
    }
    table
}

/// Cuts a text to `length` characters, ending it with an ellipsis, and
/// leaves out what would break a line.
fn shorten(text: &str, length: usize) -> String {
    let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
    if text.chars().count() <= length {
        return text;
    }
    let mut short: String = text.chars().take(length.saturating_sub(1)).collect();
    short.push('…');
    short
}

/// Minimal logger, to standard error: for the daemon and the hosts, whose
/// warnings would otherwise be lost.
mod logger {
    use std::io::{self, Write as _};

    use log::{LevelFilter, Log, Metadata, Record};

    struct Stderr;

    impl Log for Stderr {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.level() <= log::max_level()
        }

        fn log(&self, record: &Record<'_>) {
            if self.enabled(record.metadata()) {
                // A host outlives the daemon whose log it writes to: failing
                // to log must not stop it.
                let _ = writeln!(
                    io::stderr().lock(),
                    "[{} {}] {}",
                    record.level().as_str().to_lowercase(),
                    record.target(),
                    record.args()
                );
            }
        }

        fn flush(&self) {}
    }

    /// Logs warnings and errors. `GYPAETE_LOG` selects another level: `off`,
    /// `error`, `warn`, `info`, `debug` or `trace`.
    pub(crate) fn init() {
        let level = std::env::var("GYPAETE_LOG")
            .ok()
            .and_then(|level| level.parse::<LevelFilter>().ok())
            .unwrap_or(LevelFilter::Warn);
        // Fails only if a logger is already installed, which nothing does.
        if log::set_logger(&Stderr).is_ok() {
            log::set_max_level(level);
        }
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::Exit;
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, program: &str, cwd: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: program.to_owned(),
            args: Vec::new(),
            cwd: cwd.to_owned(),
            created_unix_ms: 0,
            size: GridSize::default(),
            title: String::new(),
            exit: None,
            pid: 0,
        }
    }

    #[test]
    fn sessions_are_listed_in_columns() {
        let sessions = [
            SessionInfo {
                name: "api".to_owned(),
                args: vec!["--resume".to_owned()],
                ..session("1", "claude", "/home/me/code/api")
            },
            SessionInfo {
                title: "vim notes.md".to_owned(),
                exit: Some(Exit { code: Some(130) }),
                ..session("12", "sh", "/home/me")
            },
            SessionInfo {
                exit: Some(Exit { code: None }),
                ..session("13", "true", "/home/merlin")
            },
        ];
        assert_eq!(
            table(&sessions, "/home/me"),
            "\
ID  STATE       NAME          COMMAND          DIRECTORY
1   running     api           claude --resume  ~/code/api
12  exited 130  vim notes.md  sh               ~
13  exited      -             true             /home/merlin
"
        );
    }

    #[test]
    fn long_or_odd_texts_do_not_break_the_table() {
        assert_eq!(shorten("short", 8), "short");
        assert_eq!(shorten("exactly8", 8), "exactly8");
        assert_eq!(shorten("more than eight", 8), "more th…");
        assert_eq!(shorten("two\nlines\x1b[31m", 20), "twolines[31m");
    }
}
