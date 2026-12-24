//! What is kept of every session, so that it is still there once nothing
//! runs any more: after everything was stopped, and after the machine was
//! restarted (ADR 0023).
//!
//! A session is a host process, and what a host knows goes with it. What it
//! takes to start the session again is written here when the session is
//! created: what was asked for, where, and for an agent the conversation it
//! is in. Beside it, each host writes what its terminal shows when it is
//! told to end.
//!
//! The data directory can be shared by several daemons, each with its own
//! runtime directory and its own sessions, whose identifiers are only
//! unique there. So the records are kept by runtime directory:
//!
//! ```text
//! <data directory>/sessions/<runtime directory, as a name>/sessions.json
//!                                                         /<id>.terminal
//! ```
//!
//! One daemon runs on a runtime directory at a time, and only the thread
//! that owns its state comes here: nothing is locked. That thread is on
//! the way of every key that is typed, so it does not wait for a disk: the
//! list is written by a thread of its own, which is waited for when the
//! records are dropped.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use gypaete_proto::{SessionId, SessionInfo, Status};
use gypaete_term::GridSize;
use serde_json::{Value, json};

/// The version of the file. Another one is not read: it is put aside.
const FILE_VERSION: u64 = 1;

const FILE_NAME: &str = "sessions.json";

/// The longest name given to the directory of a runtime directory, in
/// bytes: file systems take 255.
const LONGEST_NAME: usize = 200;

/// What is kept of one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) id: SessionId,
    pub(crate) name: String,
    /// The program that was asked for and its arguments, as the session is
    /// described by them: before an agent was given what makes it report.
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    /// No program was asked for: what runs is the shell of the user,
    /// whichever it is when the session starts, and `program` only says
    /// which one it was.
    pub(crate) shell: bool,
    /// What its program last called the session, as far as the daemon
    /// knew when the session stopped: how one stopped session is told from
    /// another that ran the same program.
    pub(crate) title: String,
    /// The agent the program was started as, or nothing.
    pub(crate) agent: String,
    /// The conversation the agent last said it is in, in its own words.
    pub(crate) conversation: String,
    /// Where the session runs: the directory of its worktree, if it was
    /// started in one.
    pub(crate) cwd: String,
    pub(crate) repository: String,
    pub(crate) worktree: String,
    pub(crate) created_unix_ms: u64,
}

impl Record {
    /// What a host that was found running says of its session, when
    /// nothing was kept of it: a session of a daemon from before sessions
    /// were kept. `shell` is the shell of the user, as far as the daemon
    /// knows.
    ///
    /// Such a host does not tell whether a program was asked for. A shell
    /// that is the shell of the user and was given no argument is started
    /// the same way either way.
    pub(crate) fn of_host(info: &SessionInfo, shell: Option<&str>) -> Self {
        Self {
            id: info.id.clone(),
            name: info.name.clone(),
            program: info.program.clone(),
            args: info.args.clone(),
            shell: info.agent.is_empty()
                && info.args.is_empty()
                && shell.is_some_and(|shell| shell == info.program),
            title: info.title.clone(),
            agent: info.agent.clone(),
            conversation: String::new(),
            cwd: info.cwd.clone(),
            repository: info.repository.clone(),
            worktree: info.worktree.clone(),
            created_unix_ms: info.created_unix_ms,
        }
    }

    /// The session as clients are told of it while no host runs it.
    pub(crate) fn stopped(&self) -> SessionInfo {
        SessionInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            program: self.program.clone(),
            args: self.args.clone(),
            cwd: self.cwd.clone(),
            created_unix_ms: self.created_unix_ms,
            // It has none: the next host is given the size of whoever
            // starts the session.
            size: GridSize::default(),
            title: self.title.clone(),
            exit: None,
            pid: 0,
            agent: self.agent.clone(),
            status: Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            repository: self.repository.clone(),
            worktree: self.worktree.clone(),
            host_is_another_build: false,
            stopped: true,
            proposals: Vec::new(),
            handovers: Vec::new(),
        }
    }
}

/// The records of the sessions of one runtime directory.
pub(crate) struct Records {
    directory: PathBuf,
    known: BTreeMap<SessionId, Record>,
    /// Gives the list to the thread that writes it, and that thread.
    /// `None` when it could not be started: the list is then written here.
    writer: Option<(Sender<String>, JoinHandle<()>)>,
}

impl Drop for Records {
    /// Returns once the list is written as it last was.
    fn drop(&mut self) {
        if let Some((lists, thread)) = self.writer.take() {
            // The thread writes what it was given, then finds nothing more.
            drop(lists);
            let _ = thread.join();
        }
    }
}

impl Records {
    /// Reads what is kept of the sessions of `runtime_dir`. A file that
    /// cannot be used is put aside rather than written over: the sessions
    /// it tells of are not listed, and nothing of it is lost.
    pub(crate) fn open(data_dir: &Path, runtime_dir: &Path) -> Self {
        let directory = directory(data_dir, runtime_dir);
        let known = read_or_put_aside(&directory, FILE_NAME, parse).unwrap_or_default();
        let (lists, to_write) = mpsc::channel::<String>();
        let writer = {
            let directory = directory.clone();
            thread::Builder::new()
                .name("gypaete-records".to_owned())
                .spawn(move || {
                    while let Ok(mut list) = to_write.recv() {
                        // Only the last one is worth the disk.
                        while let Ok(newer) = to_write.try_recv() {
                            list = newer;
                        }
                        write_or_say_why(&directory, &list);
                    }
                })
        };
        Self {
            directory,
            known: known
                .into_iter()
                .map(|record| (record.id.clone(), record))
                .collect(),
            writer: writer.ok().map(|thread| (lists, thread)),
        }
    }

    pub(crate) fn get(&self, id: &SessionId) -> Option<&Record> {
        self.known.get(id)
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = &Record> {
        self.known.values()
    }

    /// The highest number a session that is kept has for an identifier.
    pub(crate) fn highest(&self) -> u64 {
        self.known
            .keys()
            .filter_map(|id| id.as_str().parse::<u64>().ok())
            .max()
            .unwrap_or(0)
    }

    /// Where the host of a session keeps what its terminal shows. `None`
    /// for an identifier that could name a file elsewhere.
    pub(crate) fn terminal_file(&self, id: &SessionId) -> Option<PathBuf> {
        is_plain(id).then(|| self.directory.join(format!("{id}.terminal")))
    }

    /// Keeps a session, in place of what was kept under its identifier.
    pub(crate) fn put(&mut self, record: Record) {
        if self.known.get(&record.id) == Some(&record) {
            return;
        }
        self.known.insert(record.id.clone(), record);
        self.write();
    }

    /// Changes what is kept of a session, if anything is.
    pub(crate) fn change(&mut self, id: &SessionId, change: impl FnOnce(&mut Record)) {
        let Some(record) = self.known.get_mut(id) else {
            return;
        };
        let before = record.clone();
        change(record);
        // What a session is known by does not change.
        record.id = before.id.clone();
        if *record != before {
            self.write();
        }
    }

    /// Changes what is kept of every session, and writes it once.
    pub(crate) fn change_each(&mut self, mut change: impl FnMut(&mut Record)) {
        let mut changed = false;
        for record in self.known.values_mut() {
            let before = record.clone();
            change(record);
            record.id = before.id.clone();
            changed |= *record != before;
        }
        if changed {
            self.write();
        }
    }

    /// Forgets a session, and what its terminal showed.
    pub(crate) fn forget(&mut self, id: &SessionId) {
        self.forget_terminal(id);
        if self.known.remove(id).is_some() {
            self.write();
        }
    }

    /// Removes what the terminal of a session showed: before a session is
    /// created, so that it does not start from what another one left.
    pub(crate) fn forget_terminal(&self, id: &SessionId) {
        if let Some(file) = self.terminal_file(id) {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Has the list written as it is now, without waiting for it.
    fn write(&self) {
        let list = render(self.known.values());
        match &self.writer {
            // Fails only when the thread is gone, which it is not before
            // the records are.
            Some((lists, _)) => drop(lists.send(list)),
            None => write_or_say_why(&self.directory, &list),
        }
    }
}

/// Where what is kept of the sessions of `runtime_dir` is.
pub(crate) fn directory(data_dir: &Path, runtime_dir: &Path) -> PathBuf {
    data_dir.join("sessions").join(name_of(runtime_dir))
}

/// Reads a file of that directory; `None` when there is nothing to use in
/// it. One that `parse` cannot read is put aside rather than written over.
pub(crate) fn read_or_put_aside<T>(
    directory: &Path,
    name: &str,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Option<T> {
    let file = directory.join(name);
    match std::fs::read_to_string(&file) {
        Ok(text) => parse(&text)
            .inspect_err(|reason| {
                let aside = directory.join(format!("{name}.unusable"));
                log::warn!(
                    "{} cannot be used ({reason}): it is now {}",
                    file.display(),
                    aside.display()
                );
                let _ = std::fs::rename(&file, &aside);
            })
            .ok(),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("cannot read {}: {error}", file.display());
            }
            None
        }
    }
}

/// Writes the list in its directory. What prevents it is said and no more:
/// the sessions run all the same, and are only not found again later.
fn write_or_say_why(directory: &Path, list: &str) {
    if let Err(error) = write(directory, FILE_NAME, list) {
        let file = directory.join(FILE_NAME);
        log::warn!("cannot write {}: {error}", file.display());
    }
}

/// Writes a file of that directory, for the user alone. It is written beside
/// the file, then put in its place: a crash leaves the file as it was, never
/// half of one.
pub(crate) fn write(directory: &Path, name: &str, text: &str) -> io::Result<()> {
    let file = directory.join(name);
    let beside = directory.join(format!("{name}.new"));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .and_then(|()| {
            let mut file = File::options()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&beside)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&beside, &file))
}

/// Whether what is kept in a file is of the version this Gypaete reads.
pub(crate) fn check_version(value: &Value, expected: u64) -> Result<(), String> {
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("it does not say which version it is")?;
    if version == expected {
        Ok(())
    } else {
        Err(format!(
            "it is of version {version}, and this Gypaete reads version {expected}"
        ))
    }
}

/// An identifier that names one file in a directory and nothing else.
fn is_plain(id: &SessionId) -> bool {
    let name = id.as_str();
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The name of the directory that holds the records of a runtime
/// directory: its path, with what a name cannot hold written as `%` and
/// the byte in hexadecimal. `/run/user/1000/gypaete` is
/// `%2Frun%2Fuser%2F1000%2Fgypaete`.
fn name_of(runtime_dir: &Path) -> String {
    // Two spellings of one directory are one directory.
    let path = std::path::absolute(runtime_dir).unwrap_or_else(|_| runtime_dir.to_owned());
    let bytes = path.as_os_str().as_bytes();
    let mut name = String::new();
    for (index, byte) in bytes.iter().enumerate() {
        // A dot is kept, except where it would hide the directory or make
        // it another one.
        let kept = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_')
            || (*byte == b'.' && index > 0);
        if kept {
            name.push(char::from(*byte));
        } else {
            // Writing to a string does not fail.
            let _ = write!(name, "%{byte:02X}");
        }
    }
    if name.len() > LONGEST_NAME {
        // Too long for a name: its start, to be told by, and what tells
        // it from every other path.
        name.truncate(LONGEST_NAME - 17);
        let _ = write!(name, "-{:016x}", fnv1a(bytes));
    }
    name
}

/// The 64-bit FNV-1a hash: the same on every build, which the hashes of the
/// standard library do not promise.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn parse(text: &str) -> Result<Vec<Record>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    check_version(&value, FILE_VERSION)?;
    let entries = value
        .get("sessions")
        .and_then(Value::as_array)
        .ok_or("it holds no list of sessions")?;
    entries
        .iter()
        .map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let id = SessionId::new(text("id"));
            if !is_plain(&id) {
                return Err(format!("{:?} in it cannot name a session", id.as_str()));
            }
            Ok(Record {
                id,
                name: text("name"),
                program: text("program"),
                args: entry
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|args| {
                        args.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                shell: entry.get("shell").and_then(Value::as_bool).unwrap_or(false),
                title: text("title"),
                agent: text("agent"),
                conversation: text("conversation"),
                cwd: text("cwd"),
                repository: text("repository"),
                worktree: text("worktree"),
                created_unix_ms: entry
                    .get("created_unix_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect()
}

fn render<'a>(records: impl Iterator<Item = &'a Record>) -> String {
    let sessions: Vec<Value> = records
        .map(|record| {
            json!({
                "id": record.id.as_str(),
                "name": record.name,
                "program": record.program,
                "args": record.args,
                "shell": record.shell,
                "title": record.title,
                "agent": record.agent,
                "conversation": record.conversation,
                "cwd": record.cwd,
                "repository": record.repository,
                "worktree": record.worktree,
                "created_unix_ms": record.created_unix_ms,
            })
        })
        .collect();
    let mut text = format!(
        "{:#}",
        json!({ "version": FILE_VERSION, "sessions": sessions })
    );
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A directory that goes away with the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "gypaete-records-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("create the test directory");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn agent(id: &str) -> Record {
        Record {
            id: SessionId::new(id),
            name: "review".to_owned(),
            program: "claude".to_owned(),
            args: vec!["--model".to_owned(), "opus".to_owned()],
            shell: false,
            title: "✳ Review the parser".to_owned(),
            agent: "claude".to_owned(),
            conversation: "bd1928a8-ced5-4400-81de-0b47fdcbde8e".to_owned(),
            cwd: "/home/someone/code/api".to_owned(),
            repository: "api".to_owned(),
            worktree: "fix-scroll".to_owned(),
            created_unix_ms: 1_766_000_000_000,
        }
    }

    fn shell(id: &str) -> Record {
        Record {
            id: SessionId::new(id),
            name: String::new(),
            program: "/bin/zsh".to_owned(),
            args: Vec::new(),
            shell: true,
            title: String::new(),
            agent: String::new(),
            conversation: String::new(),
            cwd: "/home/someone".to_owned(),
            repository: String::new(),
            worktree: String::new(),
            created_unix_ms: 1_766_000_000_500,
        }
    }

    #[test]
    fn what_is_kept_is_read_again() {
        let data = TempDir::new();
        let runtime = Path::new("/run/user/1000/gypaete");
        let mut records = Records::open(&data.0, runtime);
        assert_eq!(records.all().count(), 0);
        assert_eq!(records.highest(), 0);
        records.put(agent("3"));
        records.put(shell("12"));
        records.change(&SessionId::new("3"), |record| {
            record.conversation = "another".to_owned();
        });
        // Nothing is kept of a session that is not known.
        records.change(&SessionId::new("4"), |record| record.name = "x".to_owned());
        records.change_each(|record| {
            if record.shell {
                record.title = "~/code".to_owned();
            }
        });
        // Dropped, they are written.
        drop(records);

        let again = Records::open(&data.0, runtime);
        let expected = Record {
            conversation: "another".to_owned(),
            ..agent("3")
        };
        assert_eq!(again.get(&SessionId::new("3")), Some(&expected));
        let expected = Record {
            title: "~/code".to_owned(),
            ..shell("12")
        };
        assert_eq!(again.get(&SessionId::new("12")), Some(&expected));
        assert_eq!(again.get(&SessionId::new("4")), None);
        assert_eq!(again.highest(), 12);

        // For the user alone, and nothing is left beside the file.
        let directory = data.0.join("sessions/%2Frun%2Fuser%2F1000%2Fgypaete");
        let mode = |path: &Path| {
            std::fs::metadata(path)
                .expect("it is there")
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(&directory), 0o700);
        assert_eq!(mode(&directory.join("sessions.json")), 0o600);
        let files: Vec<_> = std::fs::read_dir(&directory)
            .expect("the directory")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(files, ["sessions.json"]);
    }

    #[test]
    fn a_stopped_session_is_described_by_what_is_kept() {
        let info = agent("3").stopped();
        assert!(info.stopped);
        assert_eq!(info.id, SessionId::new("3"));
        assert_eq!(info.name, "review");
        assert_eq!(info.title, "✳ Review the parser");
        assert_eq!(info.program, "claude");
        assert_eq!(info.args, ["--model", "opus"]);
        assert_eq!(info.agent, "claude");
        assert_eq!(info.cwd, "/home/someone/code/api");
        assert_eq!(
            (info.repository.as_str(), info.worktree.as_str()),
            ("api", "fix-scroll")
        );
        assert_eq!(info.created_unix_ms, 1_766_000_000_000);
        assert_eq!((info.pid, info.exit, info.status), (0, None, Status::None));
    }

    #[test]
    fn each_runtime_directory_has_its_own_sessions() {
        let data = TempDir::new();
        let mut first = Records::open(&data.0, Path::new("/run/user/1000/gypaete"));
        let mut second = Records::open(&data.0, Path::new("/tmp/a trial/run"));
        first.put(agent("1"));
        second.put(shell("1"));
        drop((first, second));
        let first = Records::open(&data.0, Path::new("/run/user/1000/gypaete"));
        let second = Records::open(&data.0, Path::new("/tmp/a trial/run"));
        assert_eq!(first.get(&SessionId::new("1")), Some(&agent("1")));
        assert_eq!(second.get(&SessionId::new("1")), Some(&shell("1")));
        assert_ne!(
            first.terminal_file(&SessionId::new("1")),
            second.terminal_file(&SessionId::new("1"))
        );
    }

    #[test]
    fn a_runtime_directory_is_a_name() {
        assert_eq!(
            name_of(Path::new("/run/user/1000/gypaete")),
            "%2Frun%2Fuser%2F1000%2Fgypaete"
        );
        assert_eq!(
            name_of(Path::new("/tmp/a trial/.run-1_x")),
            "%2Ftmp%2Fa%20trial%2F.run-1_x"
        );
        // A long path is still one name, and not that of another long one.
        let long = |end: &str| name_of(&Path::new("/").join("d/".repeat(120)).join(end));
        assert!(long("a").len() <= LONGEST_NAME, "{}", long("a").len());
        assert_ne!(long("a"), long("b"));
        assert_eq!(long("a"), long("a"));
    }

    #[test]
    fn a_session_is_forgotten_with_what_its_terminal_showed() {
        let data = TempDir::new();
        let runtime = Path::new("/run/user/1000/gypaete");
        let mut records = Records::open(&data.0, runtime);
        records.put(agent("3"));
        records.put(shell("4"));
        drop(records);
        let mut records = Records::open(&data.0, runtime);
        let terminal = |records: &Records, id: &str| {
            records
                .terminal_file(&SessionId::new(id))
                .expect("a plain identifier")
        };
        std::fs::write(terminal(&records, "3"), "three").expect("write");
        std::fs::write(terminal(&records, "4"), "four").expect("write");

        records.forget(&SessionId::new("3"));
        assert!(!terminal(&records, "3").exists());
        assert!(terminal(&records, "4").exists());
        drop(records);
        let again = Records::open(&data.0, runtime);
        assert_eq!(again.get(&SessionId::new("3")), None);
        assert_eq!(again.get(&SessionId::new("4")), Some(&shell("4")));

        // What another session left under an identifier is removed alone.
        again.forget_terminal(&SessionId::new("4"));
        assert!(!terminal(&again, "4").exists());
        assert_eq!(again.get(&SessionId::new("4")), Some(&shell("4")));
        // An identifier that could name a file elsewhere names none.
        assert_eq!(again.terminal_file(&SessionId::new("../4")), None);
    }

    #[test]
    fn a_file_that_cannot_be_used_is_put_aside() {
        let data = TempDir::new();
        let runtime = Path::new("/run/user/1000/gypaete");
        Records::open(&data.0, runtime).put(agent("3"));
        let directory = data.0.join("sessions/%2Frun%2Fuser%2F1000%2Fgypaete");
        let file = directory.join("sessions.json");
        let aside = directory.join("sessions.json.unusable");

        for (unusable, why) in [
            ("{ not JSON", "not JSON"),
            (r#"{"sessions":[]}"#, "no version"),
            (r#"{"version":2,"sessions":[]}"#, "another version"),
            (r#"{"version":1}"#, "no list"),
            (
                r#"{"version":1,"sessions":[{"id":"../3"}]}"#,
                "an odd identifier",
            ),
        ] {
            std::fs::write(&file, unusable).expect("write");
            let mut records = Records::open(&data.0, runtime);
            assert_eq!(records.all().count(), 0, "{why}");
            assert_eq!(
                std::fs::read_to_string(&aside).expect("put aside"),
                unusable,
                "{why}"
            );
            // And sessions are kept from there on.
            records.put(shell("1"));
            drop(records);
            assert_eq!(Records::open(&data.0, runtime).all().count(), 1, "{why}");
        }

        // What a later version adds to a session is left out, and a session
        // that lacks what this one adds is read all the same.
        std::fs::write(
            &file,
            r#"{"version":1,"sessions":[{"id":"7","program":"vim","later":true}]}"#,
        )
        .expect("write");
        let records = Records::open(&data.0, runtime);
        let read = records.get(&SessionId::new("7")).expect("read");
        assert_eq!(read.program, "vim");
        assert!(!read.shell);
        assert_eq!(read.args, Vec::<String>::new());
    }

    #[test]
    fn a_host_found_running_is_kept_as_it_describes_itself() {
        let mut info = shell("5").stopped();
        info.stopped = false;
        // The shell of the user, without arguments: started as such.
        assert!(Record::of_host(&info, Some("/bin/zsh")).shell);
        assert!(!Record::of_host(&info, Some("/bin/bash")).shell);
        assert!(!Record::of_host(&info, None).shell);
        info.args = vec!["-c".to_owned(), "make".to_owned()];
        let record = Record::of_host(&info, Some("/bin/zsh"));
        assert!(!record.shell);
        assert_eq!(record.args, ["-c", "make"]);
        assert_eq!(record.cwd, "/home/someone");
        assert_eq!(record.created_unix_ms, 1_766_000_000_500);

        let mut info = agent("3").stopped();
        info.stopped = false;
        let record = Record::of_host(&info, Some("claude"));
        assert!(!record.shell);
        assert_eq!(record.agent, "claude");
        // Which conversation it is in is only known once it says so.
        assert_eq!(record.conversation, "");
    }
}
