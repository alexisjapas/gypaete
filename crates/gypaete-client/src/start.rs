//! Starting the daemon when a client finds none.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use gypaete_proto::local::{READY_LINE, RUNTIME_DIR_VARIABLE, RuntimeDir};

use crate::ClientError;

/// Names the `gypaete` program, for when it is not next to the client.
pub const PROGRAM_VARIABLE: &str = "GYPAETE_BIN";

/// The `gypaete` program to start a daemon with: the one `$GYPAETE_BIN`
/// names, else the one installed next to the running program, else whichever
/// `gypaete` is on the `PATH`.
pub fn daemon_program() -> PathBuf {
    if let Some(program) = std::env::var_os(PROGRAM_VARIABLE).filter(|path| !path.is_empty()) {
        return PathBuf::from(program);
    }
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.join("gypaete")))
        .filter(|sibling| sibling.is_file());
    sibling.unwrap_or_else(|| PathBuf::from("gypaete"))
}

/// Starts a daemon for `directory` and returns once one is ready, whether it
/// is the one started here or another that got there first.
///
/// The daemon outlives the program that started it. What it logs goes to
/// `daemon.log` in the directory.
pub fn start_daemon(program: &Path, directory: &RuntimeDir) -> Result<(), ClientError> {
    let failed = |reason: String| ClientError::Start {
        program: program.to_owned(),
        reason,
    };
    directory.create().map_err(|error| {
        failed(format!(
            "cannot create {}: {error}",
            directory.path().display()
        ))
    })?;
    let log = directory.path().join("daemon.log");
    let log = File::options()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(|error| failed(format!("cannot open {}: {error}", log.display())))?;

    let mut child = Command::new(program)
        .arg("daemon")
        .env(RUNTIME_DIR_VARIABLE, directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log)
        // A group of its own: closing the terminal or the window this client
        // runs in must not take the daemon with it.
        .process_group(0)
        .spawn()
        .map_err(|error| failed(error.to_string()))?;

    // The daemon says when it is ready, or ends without having said it.
    let mut line = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = BufReader::new(stdout).read_line(&mut line);
    }
    // Collects the exit status when the daemon ends before this program.
    let _ = thread::Builder::new()
        .name("gypaete-daemon-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        });

    if line.trim_end() == READY_LINE {
        Ok(())
    } else {
        Err(failed(format!(
            "it stopped before it was ready; see {}",
            directory.path().join("daemon.log").display()
        )))
    }
}
