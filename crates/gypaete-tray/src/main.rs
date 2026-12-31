//! The icon of Gypaete in the notification area of the desktop.
//!
//! A client of the daemon, like the window, and much smaller. An eye says
//! whether Gypaete runs and whether an agent waits for the user; its menu
//! opens the window or hides it, restarts Gypaete or stops everything. It
//! also sends the notifications of the desktop. It stays when the windows
//! are closed, and when the daemon stops.

mod blinks;
mod eye;
mod news;
mod notifications;
mod notifier;
mod shown;
mod tray;
mod watch;

use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::process::ExitCode;

use gypaete_client::{OwnProgram, RuntimeDir, daemon_program, replace_daemon, software};

use crate::tray::{Config, RESTART_OPTION};

const USAGE: &str = "\
Usage: gypaete-tray [OPTIONS]

Shows Gypaete in the notification area of the desktop: an eye that is open
while the daemon runs, whose red globe grows as agents work and fills it
when one waits for you, and that is closed when nothing runs. A click opens
its menu, which opens the window or hides it, restarts Gypaete and stops
everything. It also notifies you when an agent waits or is done, whether a
window is open or not.

The window starts it. One icon is enough: a second one for the same user
ends at once, and the one that is there becomes the build of that second
one. On a desktop without a notification area it shows nothing.

Options:
      --restart   First replace the daemon by the one of this build, as
                  \"Restart Gypaete\" in the menu does. The sessions keep
                  running
  -h, --help      Print this help
  -V, --version   Print the version";

/// What the program was asked to do.
#[derive(Debug, PartialEq, Eq)]
enum Invocation {
    Run { restart: bool },
    Help,
    Version,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, String> {
    let mut restart = false;
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Invocation::Help),
            Some("-V" | "--version") => return Ok(Invocation::Version),
            Some(RESTART_OPTION) => restart = true,
            _ => return Err(format!("unknown argument: {}", arg.display())),
        }
    }
    Ok(Invocation::Run { restart })
}

/// An error with its causes, on one line: "this failed: because of that".
pub(crate) fn describe(error: &dyn std::error::Error) -> String {
    let mut description = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        description.push_str(": ");
        description.push_str(&cause.to_string());
        source = cause.source();
    }
    description
}

fn main() -> ExitCode {
    software::built_from(option_env!("GYPAETE_COMMIT"));
    let restart = match parse(std::env::args_os().skip(1)) {
        Ok(Invocation::Run { restart }) => restart,
        Ok(Invocation::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Invocation::Version) => {
            println!("{}", *tray::SOFTWARE);
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("gypaete-tray: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    logger::init();

    match run(restart) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gypaete-tray: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(restart: bool) -> Result<(), String> {
    // Before another build can be installed where this one was started
    // from.
    let own = OwnProgram::at_start();
    let directory = RuntimeDir::from_env();
    directory
        .create()
        .map_err(|error| format!("cannot create {}: {error}", directory.path().display()))?;

    // Asked for in the menu of the icon this process took the place of.
    // Before anything else: it was asked for, whether or not this icon is
    // the one that stays.
    let mut failure = None;
    if restart && let Err(error) = replace_daemon(&daemon_program(), &directory) {
        let reason = if error.is_unsupported() {
            let how = match directory.daemon_pid() {
                Some(process) => format!("`kill {process}` in a terminal ends it"),
                None => "ending its process stops it".to_owned(),
            };
            format!("the daemon is too old to be asked: {how}, and its sessions keep running")
        } else {
            describe(&error)
        };
        log::warn!("the daemon was not replaced: {reason}");
        failure = Some(format!("Gypaete was not restarted: {reason}"));
    }

    // One icon per directory, for as long as this process runs.
    let lock = directory.tray_lock();
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)
        .map_err(|error| format!("cannot open {}: {error}", lock.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            // An icon is there. It is told which program this one is, and
            // becomes it if that is another build: whoever started this
            // one, a window that was just opened, gets the icon of its
            // build without knowing whether one was there.
            if let Some(own) = &own
                && let Err(error) = leave_word(&directory, own)
            {
                log::warn!("the icon that is there was not told of this one: {error}");
            }
            log::info!("an icon is there already");
            return Ok(());
        }
        Err(TryLockError::Error(error)) => {
            return Err(format!(
                "cannot lock {}: {error}",
                directory.tray_lock().display()
            ));
        }
    }

    tray::run(Config {
        directory,
        own,
        failure,
    })
}

/// Leaves the path of this program where the icon that runs looks for it.
fn leave_word(directory: &RuntimeDir, own: &OwnProgram) -> io::Result<()> {
    let word = directory.tray_next();
    // Written aside and put there whole: the icon is told when it appears.
    let mut aside = word.clone().into_os_string();
    aside.push(format!(".{}", std::process::id()));
    std::fs::write(&aside, own.path().as_os_str().as_bytes())?;
    std::fs::rename(&aside, &word).inspect_err(|_| {
        let _ = std::fs::remove_file(&aside);
    })
}

/// Minimal logger, to standard error: whoever starts the icon sends that to
/// a file. The libraries that speak to the notification area report through
/// the `log` crate too.
mod logger {
    use log::{Level, LevelFilter, Log, Metadata, Record};

    struct Stderr;

    impl Log for Stderr {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            let level = metadata.level();
            // Below a warning, the libraries are only heard when the
            // details are asked for: the one that speaks to the session
            // bus tells of every message it sends and receives.
            level <= log::max_level()
                && (level <= Level::Warn
                    || log::max_level() >= LevelFilter::Debug
                    || metadata.target().starts_with("gypaete"))
        }

        fn log(&self, record: &Record<'_>) {
            if self.enabled(record.metadata()) {
                eprintln!(
                    "[{} {}] {}",
                    level_name(record.level()),
                    record.target(),
                    record.args()
                );
            }
        }

        fn flush(&self) {}
    }

    fn level_name(level: Level) -> &'static str {
        match level {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }

    /// Logs warnings and errors. `GYPAETE_LOG` selects another level:
    /// `off`, `error`, `warn`, `info`, `debug` or `trace`.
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
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Invocation, String> {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn arguments_are_recognised() {
        assert_eq!(parse_words(&[]), Ok(Invocation::Run { restart: false }));
        assert_eq!(
            parse_words(&["--restart"]),
            Ok(Invocation::Run { restart: true })
        );
        assert_eq!(parse_words(&["--help"]), Ok(Invocation::Help));
        assert_eq!(parse_words(&["--restart", "-V"]), Ok(Invocation::Version));
        assert_eq!(
            parse_words(&["now"]),
            Err("unknown argument: now".to_owned())
        );
    }
}
