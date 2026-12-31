//! Where the processes of one user find each other on one machine: a
//! directory that holds the daemon's socket and one socket per session host.

use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::message::SessionId;

/// What a daemon or a session host prints on its standard output once it
/// accepts connections: whoever started it waits for this line.
pub const READY_LINE: &str = "ready";

/// What a daemon that was to take the place of another prints instead of
/// [`READY_LINE`] when that one does not know the request to stop: it is
/// older than the request, and whoever asked has to say how to end it. Any
/// other line is the reason why no daemon is ready, in words.
pub const TOO_OLD_LINE: &str = "too old to stop";

/// Overrides where the runtime directory is; used by tests and by anyone who
/// wants a second, separate set of sessions.
pub const RUNTIME_DIR_VARIABLE: &str = "GYPAETE_RUNTIME_DIR";

/// Overrides where the daemon keeps what must outlast it, and the window what
/// it was told to remember; used by tests and by anyone who wants a second,
/// separate daemon.
pub const DATA_DIR_VARIABLE: &str = "GYPAETE_DATA_DIR";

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

/// Set for the program of the session that reviews the work of a worktree
/// (ADR 0058): it is not the agent of that worktree, and is not told what
/// that one is.
pub const REVIEWER_VARIABLE: &str = "GYPAETE_REVIEWER";

/// What the folder is called where worktrees are put together before they are
/// merged at once (ADR 0044). No branch can have that name, and no worktree of
/// a branch is called so.
pub const MERGING_FOLDER: &str = "merging..together";

/// Where a project says which environment it is worked on in, for `direnv`.
pub const ENVIRONMENT_FILE: &str = ".envrc";

/// Where a package says which build its programs are, from the directory
/// above that of its programs.
const BUILD_FILE: &str = "share/gypaete/build";

/// Tells one build of a program from another, on one machine: where the
/// file of the program really is, how long it is and when it was written.
/// A daemon says it of the program it runs, and a client compares it with
/// that of the program it would start a daemon with.
///
/// A program that is built again where it was has another date, and one that
/// is installed elsewhere, as every build is by Nix, has another place. A
/// package can say by itself which build its programs are, in
/// [`BUILD_FILE`]: one that is made again of the same programs, as Nix does
/// at each commit, which it writes beside them, is then the same build.
/// `None` when the file cannot be looked at, such as a name that is only
/// found on the `PATH`.
pub fn build_of(program: &Path) -> Option<String> {
    let file = std::fs::canonicalize(program).ok()?;
    let package = file.parent().and_then(Path::parent);
    if let Some(said) =
        package.and_then(|package| std::fs::read_to_string(package.join(BUILD_FILE)).ok())
        && !said.trim().is_empty()
    {
        return Some(said.trim().to_owned());
    }
    let about = std::fs::metadata(&file).ok()?;
    let written = about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!(
        "{} {} {}.{:09}",
        file.display(),
        about.len(),
        written.as_secs(),
        written.subsec_nanos()
    ))
}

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

    /// The process identifier the daemon wrote in its lock, for a message
    /// that tells how to end it by hand. It says nothing of whether that
    /// daemon still runs: the lock does.
    pub fn daemon_pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.daemon_lock())
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// Held by a daemon while it starts, so that whoever is waiting for a
    /// daemon knows when one is ready.
    pub fn startup_lock(&self) -> PathBuf {
        self.0.join("daemon.starting")
    }

    /// Locked by the icon of the notification area for as long as it runs:
    /// there is one per directory.
    pub fn tray_lock(&self) -> PathBuf {
        self.0.join("tray.lock")
    }

    /// Where an icon that finds another one in its place leaves the path of
    /// its own program: the one that is there becomes that program, if it
    /// is another build.
    pub fn tray_next(&self) -> PathBuf {
        self.0.join("tray.next")
    }

    /// Where the icon leaves what it told the user, for the moment it takes
    /// to run its program again in its own place.
    pub fn tray_memory(&self) -> PathBuf {
        self.0.join("tray.memory")
    }

    /// The directory where each window that is open has its socket, for the
    /// icon of the notification area to know of it.
    pub fn windows(&self) -> PathBuf {
        self.0.join("windows")
    }

    /// Where the link of ADR 0050 gives each paired computer a directory
    /// that looks like the runtime directory of its daemon.
    pub fn computers(&self) -> PathBuf {
        self.0.join("computers")
    }

    /// The socket of the link through which the daemon of the computer
    /// called `name` is reached, as the one of a daemon is; `None` for a
    /// name that is not a [`computer name`](is_computer_name).
    pub fn computer_socket(&self, name: &str) -> Option<PathBuf> {
        is_computer_name(name).then(|| self.computers().join(name).join("daemon.sock"))
    }

    /// The socket on which the link is asked to pair this computer, and
    /// says what it is connected to.
    pub fn link_socket(&self) -> PathBuf {
        self.0.join("link.sock")
    }

    /// Locked by the link for as long as it runs: there is one per
    /// directory.
    pub fn link_lock(&self) -> PathBuf {
        self.0.join("link.lock")
    }

    /// Held by a link while it starts, so that another one that finds the
    /// place taken knows when the first is ready.
    pub fn link_starting(&self) -> PathBuf {
        self.0.join("link.starting")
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

    /// The file that says that the program of a session never started,
    /// because the worktree it was to run in could not be set up: what
    /// ended is the setup, and what it said is to stay on the screen.
    /// `None` as for [`RuntimeDir::agent_dir`].
    pub fn setup_failed(&self, id: &SessionId) -> Option<PathBuf> {
        self.agent_dir(id)
            .map(|directory| directory.join("setup-failed"))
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
        let mut private = DirBuilder::new();
        private.recursive(true).mode(0o700);
        private.create(self.hosts())?;
        private.create(self.windows())
    }
}

/// Whether `name` can name a paired computer: one to 63 letters, digits,
/// `-`, `_` and `.`, starting with a letter or a digit, as a host name
/// does. Such a name is one file in a directory and nothing else.
pub fn is_computer_name(name: &str) -> bool {
    name.len() < 64
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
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

/// Whether the runtime and the data directories of this process are those
/// the user has when neither variable is set: those of their own Gypaete,
/// and not of a test or a trial, whatever says where they are. A client that
/// starts a program gives it the variable of the runtime directory, which is
/// then the one it would have had anyway.
pub fn directories_are_the_users() -> bool {
    directories_are_the_users_with(|name| std::env::var_os(name).map(PathBuf::from))
}

fn directories_are_the_users_with(variable: impl Fn(&str) -> Option<PathBuf>) -> bool {
    let without = |unset: &'static str| {
        let variable = &variable;
        move |name: &str| if name == unset { None } else { variable(name) }
    };
    let absolute = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
    absolute(resolve(&variable)) == absolute(resolve(without(RUNTIME_DIR_VARIABLE)))
        && absolute(resolve_data_dir(&variable))
            == absolute(resolve_data_dir(without(DATA_DIR_VARIABLE)))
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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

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

    /// A program that a client starts is given the variable of the runtime
    /// directory: it is still the Gypaete of the user when the variable
    /// names the directory it would have had.
    #[test]
    fn the_directories_of_the_user_are_told_from_those_of_a_trial() {
        let users = |variables: &[(&str, &str)]| {
            directories_are_the_users_with(|name| {
                variables
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| PathBuf::from(value))
            })
        };
        let session = [
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("HOME", "/home/someone"),
        ];
        assert!(users(&session));
        let started = [(RUNTIME_DIR_VARIABLE, "/run/user/1000/gypaete")];
        assert!(users(&[started[0], session[0], session[1]]));
        let data = [(DATA_DIR_VARIABLE, "/home/someone/.local/share/gypaete")];
        assert!(users(&[data[0], session[0], session[1]]));
        for trial in [
            (RUNTIME_DIR_VARIABLE, "/tmp/trial/run"),
            (DATA_DIR_VARIABLE, "/tmp/trial/data"),
        ] {
            assert!(!users(&[trial, session[0], session[1]]), "{trial:?}");
        }
    }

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
    fn a_computer_is_reached_through_a_socket_named_after_it() {
        let directory = RuntimeDir::new("/run/gypaete");
        assert_eq!(
            directory.computer_socket("desktop"),
            Some(PathBuf::from("/run/gypaete/computers/desktop/daemon.sock"))
        );
        assert!(directory.computer_socket("my-Laptop.home_2").is_some());
        let long = "a".repeat(64);
        for name in [
            "",
            ".",
            "..",
            "../daemon",
            "a/b",
            "-a",
            ".hidden",
            "é",
            &long,
        ] {
            assert_eq!(directory.computer_socket(name), None, "{name:?}");
        }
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
        for path in [
            directory.path().to_owned(),
            directory.hosts(),
            directory.windows(),
        ] {
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{}", path.display());
        }
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_package_says_which_build_its_programs_are() {
        let base = std::env::temp_dir().join(format!("gypaete-package-{}", std::process::id()));
        let package = |name: &str, build: &str| {
            let root = base.join(name);
            std::fs::create_dir_all(root.join("bin")).expect("create");
            std::fs::create_dir_all(root.join("share/gypaete")).expect("create");
            std::fs::write(root.join(BUILD_FILE), build).expect("write");
            let program = root.join("bin/gypaete");
            std::fs::write(&program, name).expect("write");
            build_of(&program)
        };
        assert_eq!(
            package("one", "abc-programs\n").as_deref(),
            Some("abc-programs")
        );
        assert_eq!(
            package("two", "abc-programs\n"),
            package("one", "abc-programs\n")
        );
        assert_ne!(
            package("three", "def-programs\n"),
            package("one", "abc-programs\n")
        );
        // One that says nothing is told by its file.
        let empty = package("four", "\n").expect("a file has a build");
        assert!(empty.contains("four/bin/gypaete"), "{empty}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_build_is_told_by_the_file_of_the_program() {
        let base = std::env::temp_dir().join(format!("gypaete-build-test-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("create");
        let program = base.join("program");
        std::fs::write(&program, "one").expect("write");
        let build = build_of(&program).expect("a file has a build");
        assert_eq!(build_of(&program).as_ref(), Some(&build));

        // Whatever name leads to the file.
        let link = base.join("link");
        std::os::unix::fs::symlink(&program, &link).expect("link");
        assert_eq!(build_of(&link).as_ref(), Some(&build));
        // The same program elsewhere is another build.
        let copy = base.join("copy");
        std::fs::copy(&program, &copy).expect("copy");
        assert_ne!(build_of(&copy).as_ref(), Some(&build));

        // Built again where it was: of the same length, at another time.
        let written = std::fs::metadata(&program)
            .and_then(|about| about.modified())
            .expect("date");
        let file = std::fs::File::options()
            .write(true)
            .open(&program)
            .expect("open");
        file.set_modified(written + std::time::Duration::from_secs(1))
            .expect("date it");
        let again = build_of(&program).expect("a file has a build");
        assert_ne!(again, build);
        // At the same time, of another length.
        std::fs::write(&program, "three").expect("write");
        file.set_modified(written + std::time::Duration::from_secs(1))
            .expect("date it");
        assert_ne!(build_of(&program), Some(again));

        // A name that only the `PATH` would find, or nothing at all.
        assert_eq!(build_of(Path::new("gypaete-that-is-nowhere")), None);
        assert_eq!(build_of(&base.join("missing")), None);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn the_process_of_the_daemon_is_read_from_its_lock() {
        let base = std::env::temp_dir().join(format!("gypaete-pid-test-{}", std::process::id()));
        let directory = RuntimeDir::new(&base);
        assert_eq!(directory.daemon_pid(), None);
        directory.create().expect("create");
        std::fs::write(directory.daemon_lock(), "4242\n").expect("write");
        assert_eq!(directory.daemon_pid(), Some(4242));
        std::fs::write(directory.daemon_lock(), "").expect("write");
        assert_eq!(directory.daemon_pid(), None);
        let _ = std::fs::remove_dir_all(base);
    }
}
