//! The daemons of the other computers of the user, reached through the
//! link (ADR 0050): `gypaete-link`, which gives each paired computer a
//! socket in the runtime directory that looks like the one of a daemon.
//!
//! A client that finds the link missing starts it, as it starts a daemon.
//! It never starts the daemon of another computer: the link there does.

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use gypaete_proto::local::{READY_LINE, RUNTIME_DIR_VARIABLE, RuntimeDir, is_computer_name};

use crate::start::{open_log, sibling};
use crate::{Client, ClientError, ClientEvent};

/// A log larger than this, in bytes, is put aside when a link is started.
const LOG_LIMIT: u64 = 1 << 20;

/// The program of the link: the `gypaete-link` installed next to the
/// running program, else whichever is on the `PATH`.
pub fn link_program() -> PathBuf {
    sibling("gypaete-link")
}

/// Whether a link runs for `directory`.
pub fn link_is_running(directory: &RuntimeDir) -> bool {
    UnixStream::connect(directory.link_socket()).is_ok()
}

/// Starts the link for `directory` and returns once one is ready, whether
/// it is the one started here or another that got there first. It
/// outlives the program that started it, and logs to `link.log` in the
/// directory.
pub fn start_link(program: &Path, directory: &RuntimeDir) -> Result<(), ClientError> {
    let failed = |reason: String| ClientError::StartLink {
        program: program.to_owned(),
        reason,
    };
    directory.create().map_err(|error| {
        failed(format!(
            "cannot create {}: {error}",
            directory.path().display()
        ))
    })?;
    let log = directory.path().join("link.log");
    let log_file = open_log(&log, LOG_LIMIT)
        .map_err(|error| failed(format!("cannot open {}: {error}", log.display())))?;
    let mut child = Command::new(program)
        .arg("run")
        .env(RUNTIME_DIR_VARIABLE, directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log_file)
        // A group of its own: closing the terminal or the window this
        // client runs in must not take the link with it.
        .process_group(0)
        .spawn()
        .map_err(|error| failed(error.to_string()))?;
    let mut line = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = BufReader::new(stdout).read_line(&mut line);
    }
    let _ = thread::Builder::new()
        .name("gypaete-link-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        });
    match line.trim_end() {
        READY_LINE => Ok(()),
        "" => Err(failed(format!(
            "it stopped before it was ready; see {}",
            log.display()
        ))),
        reason => Err(failed(reason.to_owned())),
    }
}

impl Client {
    /// Connects to the daemon of the paired computer called `computer`,
    /// through the link, which is started if it does not run. `software`
    /// and `on_event` are as for [`Client::connect`].
    pub fn connect_to_computer(
        directory: &RuntimeDir,
        computer: &str,
        program: &Path,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let socket = directory
            .computer_socket(computer)
            .filter(|_| is_computer_name(computer))
            .ok_or_else(|| ClientError::NoSuchComputer(computer.to_owned()))?;
        if !link_is_running(directory) {
            start_link(program, directory)?;
        }
        match Client::connect(&socket, software, on_event) {
            Err(error) if error.is_not_running() => {
                Err(ClientError::NoSuchComputer(computer.to_owned()))
            }
            other => other,
        }
    }
}
