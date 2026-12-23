//! Where the processes of one user find each other on one machine: a
//! directory that holds the daemon's socket and one socket per session host.

use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use crate::message::SessionId;

/// What a daemon or a session host prints on its standard output once it
/// accepts connections: whoever started it waits for this line.
pub const READY_LINE: &str = "ready";

/// Overrides where the runtime directory is; used by tests and by anyone who
/// wants a second, separate set of sessions.
pub const RUNTIME_DIR_VARIABLE: &str = "GYPAETE_RUNTIME_DIR";

/// Set for the program of every session to the identifier of that session:
/// it is how what runs inside one, such as the hook of an agent, says which
/// session it speaks of.
pub const SESSION_VARIABLE: &str = "GYPAETE_SESSION";

/// Set for the program of a session that was started in a repository the
/// daemon knows: the main working tree of that repository. The setup script
/// of a repository finds there what a new worktree lacks.
pub const REPOSITORY_VARIABLE: &str = "GYPAETE_REPOSITORY";

/// Set with [`REPOSITORY_VARIABLE`]: the worktree the session was started
/// in, which is the main working tree itself when it was started there.
pub const WORKTREE_VARIABLE: &str = "GYPAETE_WORKTREE";

/// The directory shared by the daemon, its hosts and the local clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeDir(PathBuf);

impl RuntimeDir {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The directory for the current user: `$GYPAETE_RUNTIME_DIR` if set,
    /// else `gypaete` under the user's runtime directory, which is private
    /// to them and emptied when they log out.
    pub fn from_env() -> Self {
        Self(resolve(|name| std::env::var_os(name).map(PathBuf::from)))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The socket clients connect to.
    pub fn daemon_socket(&self) -> PathBuf {
        self.0.join("daemon.sock")
    }

    /// Locked by the daemon for as long as it runs: there is one per directory.
    /// Holds its process identifier, for whoever has to stop it.
    pub fn daemon_lock(&self) -> PathBuf {
        self.0.join("daemon.lock")
    }

    /// Held by a daemon while it starts, so that whoever is waiting for a
    /// daemon knows when one is ready.
    pub fn startup_lock(&self) -> PathBuf {
        self.0.join("daemon.starting")
    }

    /// Where the daemon keeps the number of the next session.
    pub fn session_counter(&self) -> PathBuf {
        self.0.join("next-session")
    }

    /// The directory of the hosts' sockets.
    pub fn hosts(&self) -> PathBuf {
        self.0.join("hosts")
    }

    /// The socket of one session's host, or `None` for an identifier that
    /// could name a file elsewhere.
    pub fn host_socket(&self, id: &SessionId) -> Option<PathBuf> {
        is_plain(id).then(|| self.hosts().join(format!("{id}.sock")))
    }

    /// The directory of what the daemon writes to start agents: one
    /// directory per session that runs one.
    pub fn agents(&self) -> PathBuf {
        self.0.join("agents")
    }

    /// Where the daemon writes what the agent of one session is started
    /// with, such as the settings that make it report its status. `None` for
    /// an identifier that could name a file elsewhere.
    pub fn agent_dir(&self, id: &SessionId) -> Option<PathBuf> {
        is_plain(id).then(|| self.agents().join(id.as_str()))
    }

    /// The session whose host listens on `socket`, going by the file's name.
    pub fn session_of(&self, socket: &Path) -> Option<SessionId> {
        let name = socket.file_name()?.to_str()?.strip_suffix(".sock")?;
        let id = SessionId::new(name);
        (self.host_socket(&id).as_deref() == Some(socket)).then_some(id)
    }

    /// Creates the directories, readable by their owner only: whoever can
    /// write to a socket here can type into the user's terminals.
    pub fn create(&self) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.hosts())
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

fn resolve(variable: impl Fn(&str) -> Option<PathBuf>) -> PathBuf {
    let set = |name: &str| variable(name).filter(|path| !path.as_os_str().is_empty());
    if let Some(path) = set(RUNTIME_DIR_VARIABLE) {
        return path;
    }
    if let Some(runtime) = set("XDG_RUNTIME_DIR") {
        return runtime.join("gypaete");
    }
    // No runtime directory, as in a bare SSH session without a login
    // manager: a directory under the home is private too.
    if let Some(state) = set("XDG_STATE_HOME") {
        return state.join("gypaete").join("run");
    }
    match set("HOME") {
        Some(home) => home.join(".local/state/gypaete/run"),
        None => PathBuf::from("gypaete-run"),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn resolve_with(variables: &[(&str, &str)]) -> PathBuf {
        resolve(|name| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| PathBuf::from(value))
        })
    }

    #[test]
    fn the_directory_comes_from_the_environment() {
        let all = [
            (RUNTIME_DIR_VARIABLE, "/custom"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("XDG_STATE_HOME", "/state"),
            ("HOME", "/home/someone"),
        ];
        assert_eq!(resolve_with(&all), PathBuf::from("/custom"));
        assert_eq!(
            resolve_with(&all[1..]),
            PathBuf::from("/run/user/1000/gypaete")
        );
        assert_eq!(resolve_with(&all[2..]), PathBuf::from("/state/gypaete/run"));
        assert_eq!(
            resolve_with(&all[3..]),
            PathBuf::from("/home/someone/.local/state/gypaete/run")
        );
        // A variable set to nothing counts as unset.
        assert_eq!(
            resolve_with(&[("XDG_RUNTIME_DIR", ""), ("HOME", "/home/someone")]),
            PathBuf::from("/home/someone/.local/state/gypaete/run")
        );
    }

    #[test]
    fn host_sockets_are_named_after_their_session() {
        let directory = RuntimeDir::new("/run/gypaete");
        let socket = directory
            .host_socket(&SessionId::new("12"))
            .expect("a plain identifier");
        assert_eq!(socket, PathBuf::from("/run/gypaete/hosts/12.sock"));
        assert_eq!(directory.session_of(&socket), Some(SessionId::new("12")));

        assert_eq!(directory.session_of(Path::new("/elsewhere/12.sock")), None);
        assert_eq!(
            directory.session_of(Path::new("/run/gypaete/hosts/notes.txt")),
            None
        );
    }

    #[test]
    fn an_identifier_cannot_name_a_file_elsewhere() {
        let directory = RuntimeDir::new("/run/gypaete");
        for id in ["", "../daemon", "a/b", "a.b", "é"] {
            assert_eq!(directory.host_socket(&SessionId::new(id)), None, "{id:?}");
            assert_eq!(directory.agent_dir(&SessionId::new(id)), None, "{id:?}");
        }
    }

    #[test]
    fn the_directories_are_private() {
        let base = std::env::temp_dir().join(format!("gypaete-local-test-{}", std::process::id()));
        let directory = RuntimeDir::new(base.join("run"));
        directory.create().expect("create");
        // Creating them again is not an error.
        directory.create().expect("create again");
        for path in [directory.path().to_owned(), directory.hosts()] {
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{}", path.display());
        }
        let _ = std::fs::remove_dir_all(base);
    }
}
