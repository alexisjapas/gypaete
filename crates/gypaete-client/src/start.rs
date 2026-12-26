//! Starting the programs that go with a client: the daemon when it finds
//! none, the icon of the notification area, and the program of the client
//! itself when another build took its place.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use gypaete_proto::local::{READY_LINE, RUNTIME_DIR_VARIABLE, RuntimeDir, TOO_OLD_LINE, build_of};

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
    sibling("gypaete")
}

/// The program that shows the icon of the notification area, for a program
/// that was started as `own`: the `gypaete-tray` next to where that one was
/// started from, else the one installed next to the running program, else
/// whichever is on the `PATH`.
///
/// Where it was started from comes first so that the icon, too, runs by a
/// path that an installation moves to each new build: started again from
/// there, it is the build that is installed.
pub fn tray_program(own: Option<&OwnProgram>) -> PathBuf {
    const NAME: &str = "gypaete-tray";
    own.and_then(|own| Some(own.path.parent()?.join(NAME)))
        .filter(|beside| beside.is_file())
        .unwrap_or_else(|| sibling(NAME))
}

/// The program that opens the window: the `gypaete-desktop` installed next
/// to the running program, else whichever is on the `PATH`.
pub fn window_program() -> PathBuf {
    sibling("gypaete-desktop")
}

/// The program that writes what is said: the `gypaete-voice` installed next
/// to the running program, else whichever is on the `PATH`.
pub fn voice_program() -> PathBuf {
    sibling("gypaete-voice")
}

/// The program called `name` that is installed next to the running one;
/// failing that its name alone, to be looked for on the `PATH`.
pub(crate) fn sibling(name: &str) -> PathBuf {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.join(name)))
        .filter(|sibling| sibling.is_file());
    sibling.unwrap_or_else(|| PathBuf::from(name))
}

/// The program of a process as it was started: by which path, and which
/// build was there then.
///
/// What runs is not what is at that path now: another build can have been
/// installed there since. A window or an icon that learns that its build
/// was replaced asks whether that happened, to start the build that is
/// there in its own place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnProgram {
    path: PathBuf,
    build: Option<String>,
}

impl OwnProgram {
    /// The program of this process. To be asked when the process starts,
    /// before another build can be where it was started from.
    ///
    /// The path is the one the process was started with, when it names a
    /// file: a link that an installation moves to each new build still
    /// leads to the next one, whereas the file that runs is the build not
    /// to start again. A process started by a name found on the `PATH` has
    /// the path of the file that runs.
    pub fn at_start() -> Option<Self> {
        let named = std::env::args_os()
            .next()
            .map(PathBuf::from)
            .filter(|path| path.components().count() > 1)
            .and_then(|path| std::path::absolute(path).ok())
            .filter(|path| path.is_file());
        let path = named.or_else(|| std::env::current_exe().ok())?;
        Some(Self::of(path))
    }

    /// The program at `path`, as the build that is there now.
    pub fn of(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let build = build_of(&path);
        Self { path, build }
    }

    /// What to run to start the program again.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether another build is now where this one was started from. Not
    /// when that cannot be told: the file is gone, or never could be
    /// looked at.
    pub fn was_replaced(&self) -> bool {
        match (&self.build, build_of(&self.path)) {
            (Some(then), Some(now)) => *then != now,
            _ => false,
        }
    }

    /// Whether `program` is another build than the one this process was
    /// started as. Not when that cannot be told.
    pub fn is_another_build_than(&self, program: &Path) -> bool {
        match (&self.build, build_of(program)) {
            (Some(mine), Some(theirs)) => *mine != theirs,
            _ => false,
        }
    }
}

/// Starts the icon of the notification area for `directory` with `program`,
/// and does not wait for it: a second icon for the same directory ends at
/// once, and a desktop without a notification area shows none.
///
/// With `environment` the icon gets those variables and no other, instead
/// of the ones of this process. What it logs goes to `tray.log` in the
/// directory.
pub fn start_tray(
    program: &Path,
    directory: &RuntimeDir,
    environment: Option<Vec<(String, String)>>,
) -> io::Result<()> {
    directory.create()?;
    let log = open_log(&directory.path().join("tray.log"), LOG_LIMIT)?;
    let mut command = Command::new(program);
    if let Some(environment) = environment {
        command.env_clear().envs(environment);
    }
    let mut child = command
        .env(RUNTIME_DIR_VARIABLE, directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        // A group of its own: closing the terminal or the window this
        // client runs in must not take the icon with it.
        .process_group(0)
        .spawn()?;
    // Collects the exit status when the icon ends before this program.
    let _ = thread::Builder::new()
        .name("gypaete-tray-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

/// Returns once no daemon is starting in `directory`: one that was is then
/// ready for clients. A daemon holds a lock from before it is where clients
/// look for it until it takes them in; this waits on that lock.
///
/// For a client that saw the socket of a daemon appear and starts none
/// itself: the socket is there before the daemon listens on it.
pub fn wait_for_starting_daemon(directory: &RuntimeDir) -> io::Result<()> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.startup_lock())?;
    // Let go of when the file is closed, which is at once.
    lock.lock()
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
/// A link of another build than the `gypaete-link` beside `program` is
/// replaced too, after the daemon (ADR 0062).
///
/// [`ClientError::TooOldToStop`] when the daemon that runs does not know
/// how to stop: it is left as it is.
pub fn replace_daemon(program: &Path, directory: &RuntimeDir) -> Result<(), ClientError> {
    run_daemon(program, directory, true)?;
    // The link of the same build comes with it (ADR 0062): a link of a
    // build before may not know what this one asks.
    let link = program.with_file_name("gypaete-link");
    if link.is_file()
        && let Err(error) = crate::computers::replace_link(&link, directory)
    {
        log::warn!("the link was not replaced: {error}");
    }
    Ok(())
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
pub(crate) fn open_log(log: &Path, limit: u64) -> io::Result<File> {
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
    fn a_program_knows_when_another_build_is_where_it_was_started_from() {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let directory = std::env::temp_dir().join(format!(
            "gypaete-own-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let builds = directory.join("builds");
        std::fs::create_dir_all(&builds).expect("create the directory");
        std::fs::write(builds.join("one"), "a program").expect("write");
        std::fs::write(builds.join("two"), "another program").expect("write");

        // Installed as a link that is moved to each new build.
        let link = directory.join("gypaete-desktop");
        std::os::unix::fs::symlink(builds.join("one"), &link).expect("link");
        let own = OwnProgram::of(&link);
        assert_eq!(own.path(), link);
        assert!(!own.was_replaced());
        std::fs::remove_file(&link).expect("remove the link");
        // Nothing is there: nothing to start in its place.
        assert!(!own.was_replaced());
        std::os::unix::fs::symlink(builds.join("two"), &link).expect("link");
        assert!(own.was_replaced());
        // The build that is there now is not replaced by itself.
        assert!(!OwnProgram::of(&link).was_replaced());

        // Another program is another build, and the same one is not, by
        // whichever path it is named.
        let own = OwnProgram::of(&link);
        assert!(own.is_another_build_than(&builds.join("one")));
        assert!(!own.is_another_build_than(&builds.join("two")));
        assert!(!own.is_another_build_than(&link));
        assert!(!own.is_another_build_than(Path::new("gypaete-that-is-nowhere")));

        // The icon that goes with it is the one next to where it was
        // started from, which the next build is found by as well.
        std::fs::write(directory.join("gypaete-tray"), "an icon").expect("write");
        assert_eq!(tray_program(Some(&own)), directory.join("gypaete-tray"));

        // Built again where it was.
        let own = OwnProgram::of(builds.join("one"));
        assert!(!own.was_replaced());
        std::fs::write(builds.join("one"), "the program, built again").expect("write");
        assert!(own.was_replaced());

        // A name to look for on the `PATH` tells nothing.
        assert!(!OwnProgram::of("gypaete-desktop-that-is-nowhere").was_replaced());
        std::fs::remove_dir_all(&directory).expect("remove the directory");
    }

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
