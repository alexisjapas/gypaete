//! The Gypaete daemon (ADR 0002).
//!
//! One daemon per user and per machine. It knows which sessions exist, starts
//! the host process of a new one, finds the hosts that were already running
//! when it started, and relays between clients and hosts. It holds no
//! terminal state (ADR 0016): a daemon can be stopped, upgraded or killed
//! without any session noticing more than a pause.
//!
//! How it is built: one thread owns all the state and handles one event at a
//! time; every socket has a thread that reads it and a thread that writes it,
//! which turn bytes into events and messages into bytes. Nothing waits on a
//! timer.

mod connection;
mod launcher;
mod registry;
mod repositories;

use std::fs::{File, TryLockError};
use std::io::{self, Write as _};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};

use gypaete_proto::local::{RuntimeDir, build_of};

use crate::connection::{accept_clients, connect_host};
use crate::registry::{Event, Registry};
use crate::repositories::Repositories;

pub use crate::launcher::{HostLauncher, Launch, ProcessLauncher, Report, ThreadLauncher};
// What a `DaemonConfig` is made of, for those who start a daemon.
pub use gypaete_git::{Git, GitCli};

/// How this program names itself in a handshake.
pub const SOFTWARE: &str = concat!("gypaete ", env!("CARGO_PKG_VERSION"));

/// Events waiting for the thread that owns the state. Whoever produces them
/// faster than they are handled is slowed down.
const INBOX_EVENTS: usize = 1024;

/// Overrides where the daemon keeps what must outlast it; used by tests and
/// by anyone who wants a second, separate daemon.
pub const DATA_DIR_VARIABLE: &str = "GYPAETE_DATA_DIR";

#[derive(Debug)]
pub struct DaemonConfig {
    pub runtime_dir: RuntimeDir,
    pub launcher: Arc<dyn HostLauncher>,
    /// The `gypaete` program: the hooks of agents run it to report what
    /// their agent does, and a new worktree is set up by it. It is the
    /// program of the daemon itself, and clients are told which build of it
    /// that is.
    pub program: PathBuf,
    pub git: Arc<dyn Git>,
    /// Where the daemon keeps what must outlast it and the session of its
    /// user: the list of repositories, and the worktrees it creates. Unlike
    /// the runtime directory, it survives a reboot.
    pub data_dir: PathBuf,
}

/// The data directory for the current user: `$GYPAETE_DATA_DIR` if set,
/// else `gypaete` under the directory for the data of applications.
///
/// It is an absolute path. Git is given the paths of worktrees from the
/// repository they belong to, and programs are started in them: a path that
/// depends on where it is read from would name several places.
pub fn data_dir_from_env() -> PathBuf {
    let directory = resolve_data_dir(|name| std::env::var_os(name).map(PathBuf::from));
    // Against the directory the daemon is started in. This reads no file,
    // and fails only when that directory cannot be told.
    std::path::absolute(&directory).unwrap_or(directory)
}

fn resolve_data_dir(variable: impl Fn(&str) -> Option<PathBuf>) -> PathBuf {
    let set = |name: &str| variable(name).filter(|path| !path.as_os_str().is_empty());
    if let Some(path) = set(DATA_DIR_VARIABLE) {
        return path;
    }
    // The base directories are absolute paths, and one that is not is to be
    // taken as not set: that is what their specification says.
    let base = |name: &str| set(name).filter(|path| path.is_absolute());
    if let Some(data) = base("XDG_DATA_HOME") {
        return data.join("gypaete");
    }
    match base("HOME") {
        Some(home) => home.join(".local/share/gypaete"),
        None => PathBuf::from("gypaete-data"),
    }
}

impl std::fmt::Debug for dyn HostLauncher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostLauncher")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    /// Another daemon serves this runtime directory, and it is ready.
    #[error("a daemon is already running")]
    AlreadyRunning,
    #[error("failed to prepare {path}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to start a daemon thread")]
    Thread(#[source] io::Error),
}

/// A running daemon. Dropping it stops serving clients; the sessions and
/// their hosts are left running, as when a daemon is killed.
#[derive(Debug)]
pub struct Daemon {
    events: SyncSender<Event>,
    /// Receives when a client asked the daemon to stop.
    stop_asked: Receiver<()>,
    socket: PathBuf,
    closing: Arc<AtomicBool>,
    registry: Option<JoinHandle<()>>,
    acceptor: Option<JoinHandle<()>>,
    /// Held for as long as the daemon runs: one daemon per directory.
    _lock: File,
}

impl Daemon {
    /// Starts a daemon on `config.runtime_dir`, or fails with
    /// [`DaemonError::AlreadyRunning`] if there is one.
    ///
    /// Either way, when this returns a daemon is ready to accept clients:
    /// starting is serialized with a lock, so a second daemon started while a
    /// first one is still starting waits for it.
    pub fn start(config: DaemonConfig) -> Result<Daemon, DaemonError> {
        let directory = config.runtime_dir;
        let io_error = |path: PathBuf| move |source| DaemonError::Io { path, source };
        directory
            .create()
            .map_err(io_error(directory.path().to_owned()))?;

        let startup = open_lock(directory.startup_lock())?;
        startup.lock().map_err(io_error(directory.startup_lock()))?;
        let socket = directory.daemon_socket();
        let lock = open_lock(directory.daemon_lock())?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                // No daemon is starting, we hold the startup lock: either a
                // daemon is ready, and it answers, or the lock is on its way
                // out. A daemon that just ended can leave it for an instant
                // to a child it was starting, which holds a copy of the lock
                // until the program of the session replaces it.
                if UnixStream::connect(&socket).is_ok() {
                    return Err(DaemonError::AlreadyRunning);
                }
                lock.lock().map_err(io_error(directory.daemon_lock()))?;
            }
            Err(TryLockError::Error(source)) => {
                return Err(DaemonError::Io {
                    path: directory.daemon_lock(),
                    source,
                });
            }
        }

        // For whoever wants to stop this daemon by hand. Whether a daemon
        // runs is told by the lock, not by this number.
        let _ = lock
            .set_len(0)
            .and_then(|()| writeln!(&lock, "{}", std::process::id()));

        // We hold the lock: a socket left here belongs to a daemon that died.
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).map_err(io_error(socket.clone()))?;

        // Which build of the program this is, as of now: the file can be
        // replaced by another build while this daemon runs.
        let build: Arc<str> = build_of(&config.program).unwrap_or_default().into();
        let (events, inbox) = mpsc::sync_channel(INBOX_EVENTS);
        let (ask_to_stop, stop_asked) = mpsc::sync_channel(1);
        let mut registry = Registry::new(
            directory.clone(),
            config.launcher,
            config.program,
            Repositories::new(config.git, config.data_dir),
            events.clone(),
            ask_to_stop,
        );
        // Before the first client is served, so that it sees every session.
        for (id, socket) in host_sockets(&directory) {
            match connect_host(&socket, registry.next_link()) {
                Ok((host, reader)) if host.info.id == id => {
                    registry.adopt(host);
                    reader.start(&events);
                }
                Ok((host, _)) => {
                    log::warn!(
                        "the host on {} says it runs session {}: ignored",
                        socket.display(),
                        host.info.id
                    );
                    host.close();
                }
                Err(error) if error.is_stale() => {
                    // Nothing listens there any more: the host is gone.
                    let _ = std::fs::remove_file(&socket);
                }
                Err(error) => log::warn!(
                    "cannot take over session {id}, whose host is still running: {}",
                    Report(&error)
                ),
            }
        }
        remove_stale_agent_dirs(&directory);

        let registry = spawn_thread("gypaete-registry", move || registry.run(&inbox))?;
        let closing = Arc::new(AtomicBool::new(false));
        let acceptor = {
            let events = events.clone();
            let closing = Arc::clone(&closing);
            spawn_thread("gypaete-accept", move || {
                accept_clients(&listener, &events, &closing, &build);
            })?
        };

        // `startup` is released here: a daemon is ready.
        Ok(Daemon {
            events,
            stop_asked,
            socket,
            closing,
            registry: Some(registry),
            acceptor: Some(acceptor),
            _lock: lock,
        })
    }

    /// Serves until a client asks the daemon to stop, and then stops it as
    /// dropping it does. Without such a request, until the process is
    /// terminated.
    pub fn wait(self) {
        // Also returns if the thread that owns the state is no more: there
        // is nothing left to serve with.
        let _ = self.stop_asked.recv();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // New clients are turned away before those there are hung up on: a
        // client that is hung up on connects again, and must then find no
        // daemon, to start the next one, rather than this one on its way
        // out.
        //
        // The accept loop only looks at the flag when a connection arrives,
        // so one is made. If the socket is no longer where it was put,
        // nothing can reach that loop and it is left behind.
        self.closing.store(true, Ordering::Release);
        if let Ok(stream) = UnixStream::connect(&self.socket) {
            let _ = stream.shutdown(Shutdown::Both);
            if let Some(acceptor) = self.acceptor.take() {
                let _ = acceptor.join();
            }
        }
        let _ = std::fs::remove_file(&self.socket);

        let _ = self.events.send(Event::Stop);
        if let Some(registry) = self.registry.take() {
            let _ = registry.join();
        }
    }
}

fn open_lock(path: PathBuf) -> Result<File, DaemonError> {
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|source| DaemonError::Io { path, source })
}

/// Removes what the agents of sessions that no longer exist were started
/// with. A session exists as long as its host has a socket: by now the
/// sockets nobody listens on are gone.
fn remove_stale_agent_dirs(directory: &RuntimeDir) {
    let Ok(entries) = std::fs::read_dir(directory.agents()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let session = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(gypaete_proto::SessionId::new);
        let has_host = session
            .and_then(|session| directory.host_socket(&session))
            .is_some_and(|socket| socket.exists());
        if !has_host {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

/// The sockets found in the hosts' directory, with the session each is named
/// after.
fn host_sockets(directory: &RuntimeDir) -> Vec<(gypaete_proto::SessionId, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(directory.hosts()) else {
        return Vec::new();
    };
    let mut sockets: Vec<_> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            Some((directory.session_of(&path)?, path))
        })
        .collect();
    sockets.sort();
    sockets
}

fn spawn_thread(
    name: &str,
    body: impl FnOnce() + Send + 'static,
) -> Result<JoinHandle<()>, DaemonError> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map_err(DaemonError::Thread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_directory_comes_from_the_environment() {
        let resolve = |variables: &[(&str, &str)]| {
            resolve_data_dir(|name| {
                variables
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| PathBuf::from(value))
            })
        };
        let all = [
            (DATA_DIR_VARIABLE, "/custom"),
            ("XDG_DATA_HOME", "/data"),
            ("HOME", "/home/someone"),
        ];
        assert_eq!(resolve(&all), PathBuf::from("/custom"));
        assert_eq!(resolve(&all[1..]), PathBuf::from("/data/gypaete"));
        assert_eq!(
            resolve(&all[2..]),
            PathBuf::from("/home/someone/.local/share/gypaete")
        );
        // A variable set to nothing counts as unset, and so does a base
        // directory that is not an absolute path.
        for unusable in ["", "data", "./data"] {
            assert_eq!(
                resolve(&[("XDG_DATA_HOME", unusable), ("HOME", "/home/someone")]),
                PathBuf::from("/home/someone/.local/share/gypaete")
            );
        }
        assert_eq!(
            resolve(&[("HOME", "somewhere")]),
            PathBuf::from("gypaete-data")
        );
        // What the user names is taken as it is; it is made absolute where
        // it is read.
        assert_eq!(
            resolve(&[(DATA_DIR_VARIABLE, "data")]),
            PathBuf::from("data")
        );
        assert!(data_dir_from_env().is_absolute());
    }
}
