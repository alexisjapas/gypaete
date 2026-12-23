//! Starting the daemon when a client finds none.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use gypaete_proto::local::{READY_LINE, RUNTIME_DIR_VARIABLE, RuntimeDir, TOO_OLD_LINE};

use crate::ClientError;

/// Names the `gypaete` program, for when it is not next to the client.
pub const PROGRAM_VARIABLE: &str = "GYPAETE_BIN";

/// What `gypaete daemon` is given to take the place of the daemon that
/// runs, instead of leaving it alone.
pub const REPLACE_OPTION: &str = "--replace";

/// A log larger than this, in bytes, is put aside when a daemon is started.
const LOG_LIMIT: u64 = 1 << 20;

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
/// `daemon.log` in the directory, and so does what the hosts it starts log.
pub fn start_daemon(program: &Path, directory: &RuntimeDir) -> Result<(), ClientError> {
    run_daemon(program, directory, false)
}

/// Starts a daemon for `directory` that takes the place of the one that
/// runs there, and returns once it is ready. With none to replace, one is
/// started as [`start_daemon`] does.
///
/// It is the new daemon that asks the other one to stop, while it holds the
/// lock on starting: the clients that are hung up on, this one among them
/// if it is connected, find the new daemon when they connect again, and
/// not a daemon that one of them started first. The sessions go on.
///
/// [`ClientError::TooOldToStop`] when the daemon that runs does not know
/// how to stop: it is left as it is.
pub fn replace_daemon(program: &Path, directory: &RuntimeDir) -> Result<(), ClientError> {
    run_daemon(program, directory, true)
}

fn run_daemon(program: &Path, directory: &RuntimeDir, replace: bool) -> Result<(), ClientError> {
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
    let log = open_log(&log, LOG_LIMIT)
        .map_err(|error| failed(format!("cannot open {}: {error}", log.display())))?;

    let mut child = Command::new(program)
        .arg("daemon")
        .args(replace.then_some(REPLACE_OPTION))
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

    match line.trim_end() {
        READY_LINE => Ok(()),
        TOO_OLD_LINE if replace => Err(ClientError::TooOldToStop),
        "" => Err(failed(format!(
            "it stopped before it was ready; see {}",
            directory.path().join("daemon.log").display()
        ))),
        // Why it could not take the place of the other one, in its words.
        reason => Err(failed(reason.to_owned())),
    }
}

/// Opens a log to add to it. One that grew past `limit` bytes is first put
/// aside under its name with `.old` added, in place of the one put aside
/// before: what is kept of the past has an end, and the lines before a
/// restart, which are the ones looked for, are still there.
///
/// The hosts of the sessions that go on wrote to that log and keep it open:
/// what they write from then on goes to the file that was put aside. Nothing
/// is put aside while a daemon runs, but when another one is started to
/// take its place: the last lines of the daemon that stops then go to that
/// file as well.
fn open_log(log: &Path, limit: u64) -> io::Result<File> {
    if std::fs::metadata(log).is_ok_and(|log| log.len() > limit) {
        let mut aside = log.as_os_str().to_owned();
        aside.push(".old");
        // Two clients can find the same log too large at the same time, and
        // the second then puts aside the few lines of the new one. If it
        // cannot be put aside at all, it goes on growing: not a reason to
        // start no daemon.
        let _ = std::fs::rename(log, aside);
    }
    File::options().create(true).append(true).open(log)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn a_log_that_grew_too_large_is_put_aside() {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let directory = std::env::temp_dir().join(format!(
            "gypaete-log-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).expect("create the directory");
        let log = directory.join("daemon.log");
        let aside = directory.join("daemon.log.old");
        let read = |path: &Path| std::fs::read_to_string(path).ok();

        // A log is created, and added to while it is within its limit.
        let mut first = open_log(&log, 10).expect("open the log");
        first.write_all(b"one\n").expect("write");
        let mut again = open_log(&log, 10).expect("open the log");
        again.write_all(b"two\n").expect("write");
        assert_eq!(read(&log).as_deref(), Some("one\ntwo\n"));
        assert_eq!(read(&aside), None);
        // Exactly at its limit, it stays.
        again.write_all(b"3\n").expect("write");
        drop(open_log(&log, 10).expect("open the log"));
        assert_eq!(read(&aside), None);

        // Past its limit it is put aside, and the log starts again.
        again.write_all(b"four\n").expect("write");
        let mut second = open_log(&log, 10).expect("open the log");
        second.write_all(b"five\n").expect("write");
        assert_eq!(read(&log).as_deref(), Some("five\n"));
        assert_eq!(read(&aside).as_deref(), Some("one\ntwo\n3\nfour\n"));
        // Whoever had it open still writes to it, where it is now.
        first.write_all(b"late\n").expect("write");
        assert_eq!(read(&log).as_deref(), Some("five\n"));
        assert_eq!(read(&aside).as_deref(), Some("one\ntwo\n3\nfour\nlate\n"));

        // The next one takes the place of the one put aside before.
        second.write_all(b"and six\n").expect("write");
        drop(open_log(&log, 10).expect("open the log"));
        assert_eq!(read(&log).as_deref(), Some(""));
        assert_eq!(read(&aside).as_deref(), Some("five\nand six\n"));

        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_file(&aside);
        let _ = std::fs::remove_dir(&directory);
    }
}
