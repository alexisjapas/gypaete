//! The `gypaete` program as it is installed: a daemon and hosts that are
//! processes of their own, started by the commands a user types.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufReader, ErrorKind, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_client::{
    Client, ClientEvent, CreateSession, InWorktree, QuestionStep, RemoteEvent, RemoteTerminal,
    SessionId, SessionInfo, Status,
};
use gypaete_daemon::DATA_DIR_VARIABLE;
use gypaete_proto::handshake::{self, Protocol, Told};
use gypaete_proto::local::{RUNTIME_DIR_VARIABLE, RuntimeDir, SESSION_VARIABLE};
use gypaete_proto::{ClientMessage, ErrorCode, ErrorReply, ServerMessage, ServerReply};
use gypaete_term::pty;
use gypaete_term::{GridSize, Modes, Snapshot, Terminal, TerminalConfig, TerminalEvent};

/// How long a test waits for something before it is declared missing.
const PATIENCE: Duration = Duration::from_secs(20);

const GYPAETE: &str = env!("CARGO_BIN_EXE_gypaete");

/// A runtime directory of its own, with whatever daemon and sessions the
/// test started in it. Dropping it ends them all.
struct Sandbox(RuntimeDir);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        // Short on purpose: the path of a socket is limited to about a
        // hundred bytes.
        let path = std::env::temp_dir().join(format!(
            "gyp-x-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self(RuntimeDir::new(path))
    }

    /// What every `gypaete` of the test is started with, the daemon among
    /// them: directories of its own, and a git that neither reads the
    /// configuration of whoever runs the tests nor looks for a repository
    /// above the directories of the test.
    fn env(&self) -> Vec<(OsString, OsString)> {
        let above = self.0.path().parent().unwrap_or(Path::new("/"));
        vec![
            (RUNTIME_DIR_VARIABLE.into(), self.0.path().into()),
            (DATA_DIR_VARIABLE.into(), self.data().into()),
            // Not a directory the tests put anything in: no path they list
            // is shortened to `~`.
            ("HOME".into(), self.programs().join("home").into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CEILING_DIRECTORIES".into(), above.into()),
        ]
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(GYPAETE);
        command
            .args(args)
            .envs(self.env())
            .env_remove("GYPAETE_BIN")
            .env_remove("GYPAETE_LOG")
            // The tests can be run in a session of Gypaete.
            .env_remove("GYPAETE_REPOSITORY")
            .env_remove("GYPAETE_WORKTREE")
            // Not in the project the tests are of, which describes an
            // environment.
            .env_remove("DIRENV_DIFF")
            .current_dir(std::env::temp_dir());
        command
    }

    /// Runs `gypaete` in `directory`, with no terminal.
    fn run_in(&self, directory: &Path, args: &[&str]) -> Run {
        let output = self
            .command(args)
            .current_dir(directory)
            .stdin(Stdio::null())
            .output()
            .expect("gypaete runs");
        Run::from(output)
    }

    /// Where the daemon of the test keeps what outlasts it.
    fn data(&self) -> PathBuf {
        let mut name = self.0.path().as_os_str().to_owned();
        name.push("-data");
        PathBuf::from(name)
    }

    /// Makes a repository with one commit on `main`, and returns where it
    /// is, as git names it.
    fn repository(&self, name: &str) -> PathBuf {
        let path = self.programs().join(name);
        std::fs::create_dir_all(&path).expect("create the repository");
        let path = path.canonicalize().expect("a real path");
        git(&path, &["init", "--quiet", "--initial-branch", "main"]);
        std::fs::write(path.join("README"), "one\n").expect("write a file");
        git(&path, &["add", "README"]);
        git(&path, &["commit", "--quiet", "--message", "first"]);
        path
    }

    /// Where the daemon puts the worktree `name` of a repository.
    fn worktree(&self, repository: &str, name: &str) -> PathBuf {
        let data = self.data().canonicalize().expect("a data directory");
        data.join("worktrees").join(repository).join(name)
    }

    /// Runs `gypaete` with no terminal and returns what it printed.
    fn run(&self, args: &[&str]) -> Run {
        let output = self
            .command(args)
            .stdin(Stdio::null())
            .output()
            .expect("gypaete runs");
        Run::from(output)
    }

    /// Runs `gypaete` in a terminal of 80 by 24, as a user would.
    fn in_a_terminal(&self, args: &[&str]) -> Outer {
        self.in_a_terminal_at(None, args)
    }

    /// The same, typed in `directory`.
    fn in_a_terminal_at(&self, directory: Option<&Path>, args: &[&str]) -> Outer {
        let (sender, events) = mpsc::channel();
        let config = TerminalConfig {
            command: pty::Command {
                env: self.env(),
                cwd: directory.map(Path::to_owned),
                ..pty::Command::new(GYPAETE).args(args)
            },
            size: GridSize::new(80, 24),
            ..TerminalConfig::default()
        };
        let terminal = Terminal::spawn(config, move |event| {
            let _ = sender.send(event);
        })
        .expect("the terminal starts");
        Outer {
            terminal,
            events,
            exit: Cell::new(None),
        }
    }

    /// A directory next to the runtime directory, for the programs a test
    /// writes.
    fn programs(&self) -> PathBuf {
        let mut name = self.0.path().as_os_str().to_owned();
        name.push("-bin");
        PathBuf::from(name)
    }

    /// Writes a stand-in for Claude Code and returns its path. It runs the
    /// hooks it finds in the settings it is started with, the way Claude
    /// Code does: one command, given a JSON object on its standard input.
    /// What it reports is decided by the words typed into it.
    fn fake_agent(&self) -> String {
        write_program(&self.programs().join("claude"), FAKE_AGENT)
            .into_os_string()
            .into_string()
            .expect("a path that is text")
    }

    /// Runs `gypaete hook` as an agent would, with what the agent says on
    /// its standard input.
    fn hook(&self, args: &[&str], session: Option<&str>, said: &str) -> Run {
        let mut command = self.command(args);
        match session {
            Some(session) => command.env(SESSION_VARIABLE, session),
            None => command.env_remove(SESSION_VARIABLE),
        };
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("gypaete runs");
        let written = child
            .stdin
            .take()
            .expect("a pipe")
            .write_all(said.as_bytes());
        // A hook that is run the wrong way ends without reading what it is
        // told, and can have ended before it is written to.
        assert!(
            written
                .as_ref()
                .map_or_else(|error| error.kind() == ErrorKind::BrokenPipe, |()| true),
            "write to the hook: {written:?}"
        );
        Run::from(child.wait_with_output().expect("the hook ends"))
    }

    fn client(&self) -> (Client, Receiver<ClientEvent>) {
        let (sender, events) = mpsc::channel();
        let client = Client::connect(&self.0.daemon_socket(), "test client", move |event| {
            let _ = sender.send(event);
        })
        .expect("connect to the daemon");
        (client, events)
    }

    /// The same program installed elsewhere: another build of it. Returns
    /// where it is.
    fn another_build(&self) -> PathBuf {
        let other = self.programs().join("other").join("gypaete");
        std::fs::create_dir_all(other.parent().expect("a directory")).expect("create");
        // Copied by another process: a file this one wrote could still be
        // open in a child that another test is starting, and a program that
        // is open for writing cannot be run.
        let copied = Command::new("cp")
            .arg(GYPAETE)
            .arg(&other)
            .status()
            .expect("cp runs");
        assert!(copied.success(), "the program could not be copied");
        other
    }

    fn daemon_pid(&self) -> u32 {
        std::fs::read_to_string(self.0.daemon_lock())
            .expect("the daemon wrote its process identifier")
            .trim()
            .parse()
            .expect("a process identifier")
    }

    /// Kills the daemon as a crash would, and returns once it is dead.
    fn kill_daemon(&self) {
        let pid = self.daemon_pid();
        signal("KILL", &[pid]);
        self.wait_for_no_daemon();
    }

    /// Returns once the daemon is gone. Its lock goes with it: waiting for
    /// the lock is waiting for it.
    fn wait_for_no_daemon(&self) {
        let lock = File::open(self.0.daemon_lock()).expect("the lock file");
        lock.lock().expect("lock");
    }

    /// Stops every session and the daemon, as the icon of the notification
    /// area does when it is asked to stop everything.
    fn stop_everything(&self) {
        let (client, _events) = self.client();
        client.quit().expect("everything stops");
        self.wait_for_no_daemon();
    }

    /// Waits until the daemon says that a session is stopped, woken by
    /// what it reports.
    fn wait_for_stopped(&self, session: &str) {
        let (client, events) = self.client();
        client.subscribe().expect("subscribe");
        loop {
            let sessions = client.list_sessions().expect("list");
            let info = sessions
                .into_iter()
                .find(|info| info.id.as_str() == session)
                .expect("the session exists");
            if info.stopped {
                return;
            }
            events
                .recv_timeout(PATIENCE)
                .unwrap_or_else(|_| panic!("session {session} was never stopped; it is {info:?}"));
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // A daemon to ask, even if the test killed its own.
        let _ = self.run(&["list"]);
        if let Ok(client) = Client::connect(&self.0.daemon_socket(), "test cleanup", |_| {}) {
            for session in client.list_sessions().unwrap_or_default() {
                let _ = client.close_session(&session.id);
            }
        }
        if let Ok(pid) = std::fs::read_to_string(self.0.daemon_lock()) {
            let _ = Command::new("sh")
                .args(["-c", &format!("kill -KILL {}", pid.trim())])
                .status();
        }
        let _ = std::fs::remove_dir_all(self.0.path());
        let _ = std::fs::remove_dir_all(self.programs());
        let _ = std::fs::remove_dir_all(self.data());
    }
}

/// Sends a signal to processes, as `kill` does.
fn signal(name: &str, pids: &[u32]) {
    let pids: Vec<String> = pids.iter().map(u32::to_string).collect();
    let sent = Command::new("sh")
        .args(["-c", &format!("kill -{name} {}", pids.join(" "))])
        .status()
        .expect("sh runs");
    assert!(sent.success(), "{pids:?} could not be sent {name}");
}

/// Writes a script and makes it a program. Returns where it is.
///
/// Written by another process: a file this one wrote could still be open in
/// a child that another test is starting, and a program that is open for
/// writing cannot be run.
fn write_program(path: &Path, script: &str) -> PathBuf {
    use std::io::Write as _;

    let directory = path.parent().expect("a file in a directory");
    std::fs::create_dir_all(directory).expect("create the directory of the program");
    let mut install = Command::new("install")
        .args(["-m", "755", "/dev/stdin"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("install runs");
    install
        .stdin
        .take()
        .expect("its input is a pipe")
        .write_all(script.as_bytes())
        .expect("write the program");
    let installed = install.wait().expect("install ends");
    assert!(installed.success(), "the program could not be written");
    path.to_owned()
}

/// Runs git in `directory` without the configuration of whoever runs the
/// tests, and returns what it printed.
fn git(directory: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// The setup script of the repositories of these tests: it says where it
/// runs, gives the new worktree a file that git does not track, the way a
/// real one copies a `.env`, and fails in a worktree called `broken`. In a
/// worktree called `slow` it waits for a line, and in one called `careful`
/// it waits too, but finishes what it does when it is interrupted.
const SETUP: &str = r#"#!/bin/sh
echo "setting up $(basename "$PWD") from $(basename "$GYPAETE_REPOSITORY")"
[ "$(basename "$PWD")" = broken ] && exit 3
case $(basename "$PWD") in
slow)
    echo WAITING-FOR-A-LINE
    read -r line
    echo WENT-ON
    ;;
careful)
    trap 'echo CLEANED-UP; exit 0' INT
    echo WAITING-FOR-A-LINE
    read -r line
    ;;
esac
cp "$GYPAETE_REPOSITORY/.env" .env
"#;

/// See [`Sandbox::fake_agent`].
const FAKE_AGENT: &str = r#"#!/bin/sh
if [ "$1" != --settings ]; then
    echo "started without settings: $*"
    exit 64
fi
hook=$(sed -n 's/^ *"command": "\(.* hook claude\)",\{0,1\}$/\1/p' "$2" | head -n 1)
shift 2
say() {
    printf '%s' "$1" | sh -c "$hook" || echo "the hook failed: $?"
}
say '{"hook_event_name":"SessionStart","source":"startup","session_id":"conversation-7"}'
echo "started with: $*"
while read -r word; do
    case $word in
    prompt) say '{"hook_event_name":"UserPromptSubmit","session_id":"conversation-7","prompt":"Run the tests."}' ;;
    tool) say '{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"cargo test"}}' ;;
    ask) say '{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"cargo test","description":"Run the tests"}}' ;;
    batch) say '{"hook_event_name":"PostToolBatch","tool_calls":[]}' ;;
    stop) say '{"hook_event_name":"Stop","last_assistant_message":"All tests pass."}' ;;
    end)
        say '{"hook_event_name":"SessionEnd","reason":"prompt_input_exit"}'
        exit 0
        ;;
    esac
    echo "did $word"
done
"#;

/// A stand-in for Codex: it runs the hook it is given on its command line,
/// and shows what follows the options that hold the hooks.
const FAKE_CODEX: &str = r#"#!/bin/sh
hook=$(printf '%s' "$2" | sed -n 's/.*,command="\([^"]*\)",.*/\1/p')
while [ "$1" = -c ]; do
    case $2 in
    hooks.*) shift 2 ;;
    *) break ;;
    esac
done
say() {
    printf '%s' "$1" | sh -c "$hook" || echo "the hook failed: $?"
}
echo "started with: $*"
while read -r word; do
    case $word in
    prompt)
        say '{"hook_event_name":"SessionStart","source":"startup","session_id":"thread-7"}'
        say '{"hook_event_name":"UserPromptSubmit","session_id":"thread-7","prompt":"Run the tests."}'
        ;;
    ask) say '{"hook_event_name":"PermissionRequest","session_id":"thread-7","tool_name":"Bash","tool_input":{"command":"cargo test","description":"May I run the tests?"}}' ;;
    ran) say '{"hook_event_name":"PostToolUse","session_id":"thread-7","tool_name":"Bash","tool_input":{"command":"cargo test"}}' ;;
    fail) say '{"hook_event_name":"PostModelRequest","session_id":"thread-7","kind":"sampling","status":"failed","error":"Try again later."}' ;;
    esac
    echo "did $word"
done
"#;

/// What one run of `gypaete` printed, and how it ended.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

impl From<Output> for Run {
    fn from(output: Output) -> Self {
        Self {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code(),
        }
    }
}

impl Run {
    fn ok(stdout: &str, stderr: &str) -> Self {
        Self {
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            code: Some(0),
        }
    }

    fn failed(stderr: &str) -> Self {
        Self {
            stdout: String::new(),
            stderr: stderr.to_owned(),
            code: Some(1),
        }
    }
}

/// The terminal a user runs `gypaete` in.
struct Outer {
    terminal: Terminal,
    events: Receiver<TerminalEvent>,
    /// How `gypaete` ended, once it has.
    exit: Cell<Option<Option<u32>>>,
}

impl Outer {
    fn screen(&self) -> Snapshot {
        let mut screen = Snapshot::default();
        self.terminal.snapshot(&mut screen);
        screen
    }

    /// Waits until the screen satisfies `done`, woken by what the terminal
    /// reports.
    fn wait_for(&self, what: &str, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let screen = self.screen();
            if done(&screen) {
                return screen;
            }
            if !self.wait_for_event(deadline) {
                panic!(
                    "the terminal never showed {what}; it shows:\n{}",
                    screen.text()
                );
            }
        }
    }

    fn wait_for_text(&self, text: &str) -> Snapshot {
        self.wait_for(text, |screen| screen.text().contains(text))
    }

    /// Waits until the screen shows all of `texts`. The end of a program
    /// and its last words reach a client by two ways, in either order: what
    /// a test expects of both is waited for together.
    fn wait_for_all(&self, texts: &[&str]) -> Snapshot {
        self.wait_for(&texts.join(" and "), |screen| {
            let shown = screen.text();
            texts.iter().all(|text| shown.contains(text))
        })
    }

    fn type_bytes(&self, bytes: &[u8]) {
        self.terminal.send_input(bytes.to_vec());
    }

    /// Waits for the terminal to report something, and notes the end of
    /// `gypaete` if that is what it reports. Returns `false` when nothing
    /// came in time.
    fn wait_for_event(&self, deadline: Instant) -> bool {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match self.events.recv_timeout(remaining) {
            Ok(TerminalEvent::Exited { code }) => self.exit.set(Some(code)),
            Ok(_) => {}
            Err(_) => return false,
        }
        true
    }

    /// Waits for `gypaete` to end and returns its exit code.
    fn wait_for_exit(&self) -> Option<u32> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(code) = self.exit.get() {
                return code;
            }
            if !self.wait_for_event(deadline) {
                panic!("gypaete did not end; it shows:\n{}", self.screen().text());
            }
        }
    }
}

/// A terminal of the client library with the last screen read from it.
struct Watched {
    terminal: RemoteTerminal,
    events: Receiver<RemoteEvent>,
    screen: Snapshot,
}

impl Watched {
    fn attach(client: &Client, session: &str) -> Self {
        let (sender, events) = mpsc::channel();
        let terminal = client
            .attach(&SessionId::new(session), move |event| {
                let _ = sender.send(event);
            })
            .expect("attach to the session");
        Self {
            terminal,
            events,
            screen: Snapshot::default(),
        }
    }

    fn screen_until(&mut self, done: impl Fn(&Snapshot) -> bool) {
        loop {
            self.terminal.snapshot(&mut self.screen);
            if done(&self.screen) {
                return;
            }
            loop {
                match self.events.recv_timeout(PATIENCE) {
                    Ok(RemoteEvent::Screen) => break,
                    Ok(_) => {}
                    Err(_) => panic!(
                        "the screen never showed what was expected:\n{}",
                        self.screen.text()
                    ),
                }
            }
        }
    }
}

#[test]
fn sessions_are_created_listed_and_closed() {
    let sandbox = Sandbox::new();
    // No daemon runs yet: the first command starts one.
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));

    let created = sandbox.run(&[
        "new", "-d", "--name", "demo", "-C", "/", "--", "sh", "-c", "cat",
    ]);
    assert_eq!(created, Run::ok("1\n", ""));
    let created = sandbox.run(&["new", "--detached", "--cwd=/", "--", "sh", "-c", "exit 7"]);
    assert_eq!(created, Run::ok("2\n", ""));

    // The second program is gone by the time anyone hears of its exit.
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    while client.list_sessions().expect("list")[1].exit.is_none() {
        events.recv_timeout(PATIENCE).expect("the program exits");
    }
    assert_eq!(
        sandbox.run(&["list"]),
        Run::ok(
            "\
ID  STATE     NAME  COMMAND       WHERE
1   running   demo  sh -c cat     /
2   exited 7  -     sh -c exit 7  /
",
            ""
        )
    );

    assert_eq!(sandbox.run(&["close", "1", "2"]), Run::ok("", ""));
    assert_eq!(sandbox.run(&["ls"]), Run::ok("", "No session.\n"));
    assert_eq!(
        sandbox.run(&["close", "1"]),
        Run::failed("gypaete: there is no session 1\n")
    );
}

#[test]
fn mistakes_are_reported_without_side_effects() {
    let sandbox = Sandbox::new();

    // Without a terminal there is nothing to attach to it, and no session
    // is left behind.
    let run = sandbox.run(&["new", "--", "cat"]);
    assert_eq!(run.code, Some(1));
    assert!(run.stderr.contains("attaching needs a terminal"), "{run:?}");
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));

    assert_eq!(
        sandbox.run(&["new", "-d", "--", "gypaete-no-such-program"]),
        Run::failed("gypaete: program not found: \"gypaete-no-such-program\"\n")
    );
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));

    let run = sandbox.run(&["frobnicate"]);
    assert_eq!(run.code, Some(2));
    assert!(
        run.stderr
            .starts_with("gypaete: \"frobnicate\" is not a command\n\nUsage:")
    );

    let run = sandbox.run(&["--version"]);
    // With the commit it was built from, which is not known everywhere.
    let version = format!("gypaete {} (", env!("CARGO_PKG_VERSION"));
    assert_eq!(run.code, Some(0));
    assert!(run.stdout.starts_with(&version), "{run:?}");
    assert!(run.stdout.ends_with(")\n"), "{run:?}");
    assert!(
        sandbox
            .run(&["--help"])
            .stdout
            .starts_with("Usage: gypaete")
    );
}

#[test]
fn a_program_runs_where_and_as_the_command_was_typed() {
    let sandbox = Sandbox::new();
    // The daemon is started first, without the variable: the program must
    // get it from the command that creates the session.
    sandbox.run(&["list"]);
    let created = sandbox
        .command(&[
            "new",
            "-d",
            "-C",
            "/",
            "--",
            "sh",
            "-c",
            r#"printf '%s in %s on %s' "$GYPAETE_TEST_MARKER" "$PWD" "$TERM"; cat"#,
        ])
        .env("GYPAETE_TEST_MARKER", "marked")
        .stdin(Stdio::null())
        .output()
        .expect("gypaete runs");
    assert_eq!(Run::from(created), Run::ok("1\n", ""));

    let (client, _events) = sandbox.client();
    let mut watched = Watched::attach(&client, "1");
    watched.screen_until(|screen| screen.row_text(0) == "marked in / on xterm-256color");
}

#[test]
fn sessions_survive_a_daemon_that_is_killed() {
    let sandbox = Sandbox::new();
    let script = concat!(
        r"printf '\033[?1049h\033[?1002h\033[?1006h\033]2;agent\007'; ",
        r"i=0; while [ $i -lt 2000 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"printf '\033[1;35mdone\033[0m'; read -r _; printf '\r\nstill here'; read -r _",
    );
    assert_eq!(
        sandbox.run(&["new", "-d", "-C", "/", "--", "sh", "-c", script]),
        Run::ok("1\n", "")
    );
    assert_eq!(
        sandbox.run(&["new", "-d", "-C", "/", "--", "cat"]),
        Run::ok("2\n", "")
    );

    let (client, events) = sandbox.client();
    let mut watched = Watched::attach(&client, "1");
    watched.screen_until(|screen| screen.row_text(23) == "done");
    let before = watched.screen.clone();
    let listed = sandbox.run(&["list"]);
    assert!(listed.stdout.contains("1   running  agent"), "{listed:?}");

    // The daemon dies without a chance to do anything about it.
    let first_daemon = sandbox.daemon_pid();
    sandbox.kill_daemon();
    // After whatever the session it follows still had to say.
    loop {
        match events.recv_timeout(PATIENCE) {
            Ok(ClientEvent::SessionChanged(_)) => {}
            other => {
                assert_eq!(other, Ok(ClientEvent::Disconnected));
                break;
            }
        }
    }

    // The next command starts another, which finds both sessions.
    assert_eq!(sandbox.run(&["list"]), listed);
    assert_ne!(sandbox.daemon_pid(), first_daemon);

    let (client, _events) = sandbox.client();
    let mut watched = Watched::attach(&client, "1");
    watched.screen_until(|screen| !screen.cells.is_empty());
    assert_eq!(watched.screen, before, "the screen is exactly what it was");
    assert!(
        watched
            .terminal
            .modes()
            .contains(Modes::ALT_SCREEN | Modes::MOUSE_DRAG | Modes::MOUSE_SGR)
    );
    watched.terminal.send_input(b"\r".to_vec());
    watched.screen_until(|screen| screen.row_text(23) == "still here");

    // And a new session does not take the place of an old one.
    assert_eq!(
        sandbox.run(&["new", "-d", "-C", "/", "--", "cat"]),
        Run::ok("3\n", "")
    );
}

#[test]
fn a_repository_is_called_after_its_directory_as_near_as_a_name_can_be() {
    let sandbox = Sandbox::new();
    // A directory whose name is not one a repository can have: it is added
    // all the same, and the command says under which name.
    let hidden = sandbox.repository(".nixos-config");
    assert_eq!(
        sandbox.run_in(&hidden, &["repo", "add"]),
        Run::ok(&format!("nixos-config  {}\n", hidden.display()), "")
    );
    let listed = sandbox.run(&["repo", "list"]);
    assert!(listed.stdout.contains("nixos-config  "), "{listed:?}");

    // A name that is typed is not changed into another: it is refused.
    let other = sandbox.repository("other");
    assert_eq!(
        sandbox.run_in(&other, &["repo", "add", "--name", ".other"]),
        Run::failed(
            "gypaete: \".other\" cannot be the name of a repository: a name is made of \
             letters, digits, '.', '_' and '-', starts with a letter or a digit and has at \
             most 64 characters\n"
        )
    );
}

#[test]
fn a_daemon_is_stopped_and_replaced_without_its_sessions() {
    let sandbox = Sandbox::new();
    assert_eq!(
        sandbox.run(&["daemon", "stop"]),
        Run::ok("", "No daemon is running.\n")
    );
    assert_eq!(
        sandbox.run(&["new", "-d", "-C", "/", "--", "cat"]),
        Run::ok("1\n", "")
    );
    let listed = sandbox.run(&["list"]);
    assert!(listed.stdout.contains("1   running"), "{listed:?}");
    assert_eq!(listed.stderr, "");
    let first = sandbox.daemon_pid();

    // The daemon stops, and by the time the command returns nothing
    // listens any more. Its other clients are hung up on.
    let (_client, events) = sandbox.client();
    assert_eq!(
        sandbox.run(&["daemon", "stop"]),
        Run::ok("", "The daemon stopped. Its sessions keep running.\n")
    );
    assert!(!sandbox.0.daemon_socket().exists());
    assert_eq!(events.recv_timeout(PATIENCE), Ok(ClientEvent::Disconnected));

    // The next command starts another daemon, which finds the session.
    assert_eq!(sandbox.run(&["list"]), listed);
    let second = sandbox.daemon_pid();
    assert_ne!(second, first);

    // Replaced in one command.
    assert_eq!(
        sandbox.run(&["daemon", "restart"]),
        Run::ok("", "The daemon was replaced. Its sessions keep running.\n")
    );
    let third = sandbox.daemon_pid();
    assert_ne!(third, second);
    assert_eq!(sandbox.run(&["list"]), listed);
    assert_eq!(sandbox.daemon_pid(), third);

    // And the session still takes what is typed.
    let (client, _events) = sandbox.client();
    let mut watched = Watched::attach(&client, "1");
    watched.terminal.send_input(b"still here\r".to_vec());
    watched.screen_until(|screen| screen.row_text(1) == "still here");

    // With no daemon to replace, one is started.
    sandbox.run(&["daemon", "stop"]);
    assert_eq!(
        sandbox.run(&["daemon", "restart"]),
        Run::ok("", "No daemon was running: one was started.\n")
    );
    assert_eq!(sandbox.run(&["list"]), listed);
}

#[test]
fn the_log_of_the_daemon_is_put_aside_when_it_grew_too_large() {
    let sandbox = Sandbox::new();
    sandbox.0.create().expect("create the directory");
    let log = sandbox.0.path().join("daemon.log");
    let aside = sandbox.0.path().join("daemon.log.old");
    let size = |path: &Path| std::fs::metadata(path).map(|file| file.len()).ok();

    // A log within its limit is added to by the daemon that starts.
    std::fs::write(&log, "what an earlier daemon logged\n").expect("write the log");
    assert_eq!(
        sandbox.run(&["new", "-d", "-C", "/", "--", "cat"]),
        Run::ok("1\n", "")
    );
    assert_eq!(size(&aside), None);
    assert!(
        std::fs::read_to_string(&log)
            .expect("read the log")
            .starts_with("what an earlier daemon logged\n")
    );

    // It grows past a mebibyte, and the next daemon starts a new one. The
    // session, whose host has the old one open, goes on.
    let large = vec![b'x'; (1 << 20) + 1];
    std::fs::write(&log, &large).expect("write the log");
    assert_eq!(
        sandbox.run(&["daemon", "restart"]),
        Run::ok("", "The daemon was replaced. Its sessions keep running.\n")
    );
    assert_eq!(size(&aside), Some(large.len() as u64));
    assert!(size(&log).is_some_and(|size| size < 1 << 20));
    let listed = sandbox.run(&["list"]);
    assert!(listed.stdout.contains("1   running"), "{listed:?}");
}

#[test]
fn a_daemon_of_another_build_is_told_and_replaced() {
    let sandbox = Sandbox::new();
    let other = sandbox.another_build();
    let run_other = |args: &[&str]| {
        let output = Command::new(&other)
            .args(args)
            .envs(sandbox.env())
            .env_remove("GYPAETE_BIN")
            .env_remove("GYPAETE_LOG")
            .stdin(Stdio::null())
            .output()
            .expect("the other gypaete runs");
        Run::from(output)
    };
    assert_eq!(
        run_other(&["new", "-d", "-C", "/", "--", "cat"]),
        Run::ok("1\n", "")
    );
    let its_daemon = sandbox.daemon_pid();

    // This program lists what that daemon has, and says what it found.
    let listed = sandbox.run(&["list"]);
    assert!(listed.stdout.contains("1   running"), "{listed:?}");
    assert_eq!(
        listed.stderr,
        "note: the daemon is another build of gypaete than this program; `gypaete daemon \
         restart` replaces it, and its sessions keep running\n"
    );
    assert_eq!(sandbox.daemon_pid(), its_daemon);

    // Replaced by a daemon of this program, there is nothing to say of the
    // daemon. The session keeps the host it was started with, which is
    // the other build.
    assert_eq!(
        sandbox.run(&["daemon", "restart"]),
        Run::ok("", "The daemon was replaced. Its sessions keep running.\n")
    );
    let replacement = sandbox.daemon_pid();
    assert_ne!(replacement, its_daemon);
    let other_host = "note: session 1 runs in a host of another build of gypaete than the \
                      daemon, and keeps it until it ends\n";
    assert_eq!(sandbox.run(&["list"]), Run::ok(&listed.stdout, other_host));

    // The other program is now the one that is out of date, and is told
    // so: the daemon it finds took the place of its own. It starts none.
    let from_the_other = run_other(&["list"]);
    assert_eq!(from_the_other.stdout, listed.stdout);
    assert_eq!(
        from_the_other.stderr,
        format!(
            "note: the daemon is a build of gypaete that replaced the build of this program; \
             `gypaete daemon restart` would bring that build back\n{other_host}"
        )
    );
    assert_eq!(sandbox.daemon_pid(), replacement);

    // A session started now has a host of the build of the daemon: only
    // the first one is named.
    assert_eq!(
        sandbox.run(&["new", "-d", "-C", "/", "--", "cat"]),
        Run::ok("2\n", "")
    );
    assert_eq!(sandbox.run(&["list"]).stderr, other_host);

    // Asked for, the build that was replaced comes back, and it is this
    // program that is told so. Both sessions go on, each with its host.
    assert_eq!(
        run_other(&["daemon", "restart"]),
        Run::ok("", "The daemon was replaced. Its sessions keep running.\n")
    );
    let listed = sandbox.run(&["list"]);
    assert!(listed.stdout.contains("1   running"), "{listed:?}");
    assert!(listed.stdout.contains("2   running"), "{listed:?}");
    assert_eq!(
        listed.stderr,
        "note: the daemon is a build of gypaete that replaced the build of this program; \
         `gypaete daemon restart` would bring that build back\n\
         note: session 2 runs in a host of another build of gypaete than the daemon, and \
         keeps it until it ends\n"
    );
}

#[test]
fn a_client_of_the_build_that_is_replaced_finds_the_daemon_that_was_asked_for() {
    let sandbox = Sandbox::new();
    let other = sandbox.another_build();
    // What a client of that build starts its daemon with. Through a script,
    // for that daemon to get the directories of the test and not those of
    // whoever runs it.
    let mut script = String::from("#!/bin/sh\n");
    for (name, value) in sandbox.env() {
        let (name, value) = (name.to_string_lossy(), value.to_string_lossy());
        script.push_str(&format!("export {name}='{value}'\n"));
    }
    script.push_str(&format!("exec '{}' \"$@\"\n", other.display()));
    let starter = write_program(&sandbox.programs().join("start-other"), &script);

    let (sender, events) = mpsc::channel();
    let client = Client::connect_or_start(&sandbox.0, &starter, "test window", move |event| {
        let _ = sender.send(event);
    })
    .expect("the client starts the daemon of its build");
    assert_eq!(client.daemon_is_build_of(&other), Some(true));
    let its_daemon = sandbox.daemon_pid();

    // Hung up on, it connects again at once, and starts the daemon of its
    // build if it finds none: what a window does.
    let directory = sandbox.0.clone();
    let window = thread::spawn(move || {
        let event = events.recv_timeout(PATIENCE).expect("an event");
        assert_eq!(event, ClientEvent::Disconnected);
        let client = Client::connect_or_start(&directory, &starter, "test window", |_| {})
            .expect("the client connects again");
        (
            client.daemon_is_build_of(&other),
            client.daemon_replaced_build_of(&other),
        )
    });

    // The daemon that was asked for is the one it finds, which tells it
    // that its build was replaced: the daemon of that build did not come
    // back because its client was the first to look for a daemon.
    assert_eq!(
        sandbox.run(&["daemon", "restart"]),
        Run::ok("", "The daemon was replaced. Its sessions keep running.\n")
    );
    assert_eq!(
        window.join().expect("the client ended"),
        (Some(false), Some(true))
    );
    assert_ne!(sandbox.daemon_pid(), its_daemon);
    // The daemon that runs is the one of this program: nothing is said
    // of it.
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));
    drop(client);
}

#[test]
fn a_daemon_too_old_to_be_asked_to_stop_is_said_to_be() {
    let sandbox = Sandbox::new();
    sandbox.0.create().expect("create the runtime directory");
    // What stands in for the process of the daemon: one of the test, since
    // the sandbox ends whatever the lock names.
    let mut process = Command::new("sleep")
        .arg("600")
        .spawn()
        .expect("sleep runs");
    std::fs::write(sandbox.0.daemon_lock(), format!("{}\n", process.id())).expect("write");
    // A daemon holds the lock of its directory for as long as it runs: it
    // is what tells a daemon that is to take its place that it is there.
    let lock = File::options()
        .write(true)
        .open(sandbox.0.daemon_lock())
        .expect("open the lock");
    lock.lock().expect("lock");

    // A daemon from before the request existed: it shakes hands, tells no
    // build, and does not know what it is asked.
    let listener = UnixListener::bind(sandbox.0.daemon_socket()).expect("bind");
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            if handshake::accept(
                &mut stream,
                Protocol::Client,
                Told::software("gypaete 0.0.0"),
            )
            .is_err()
            {
                continue;
            }
            let Ok(writing) = stream.try_clone() else {
                continue;
            };
            let mut requests =
                gypaete_proto::Receiver::<_, ClientMessage>::new(BufReader::new(stream));
            let mut replies = gypaete_proto::Sender::<_, ServerMessage>::new(writing);
            while let Ok(message) = requests.receive() {
                let refusal = ErrorReply::new(
                    ErrorCode::Unsupported,
                    "gypaete 0.0.0 does not know this request",
                );
                let reply = ServerMessage::Reply {
                    to: message.id,
                    reply: ServerReply::Error(refusal),
                };
                if replies.send(&reply).is_err() {
                    break;
                }
            }
        }
    });

    let expected = format!(
        "gypaete: the daemon is too old to be asked to stop. End its process with `kill {}`: \
         its sessions keep running, and the next command starts a daemon that finds them\n",
        process.id()
    );
    for command in ["stop", "restart"] {
        let run = sandbox.run(&["daemon", command]);
        assert_eq!(run, Run::failed(&expected), "daemon {command}");
    }

    let _ = process.kill();
    let _ = process.wait();
    drop(lock);
    // Nothing of the test is left under that number.
    std::fs::remove_file(sandbox.0.daemon_lock()).expect("remove the lock");
}

#[test]
fn a_second_daemon_leaves_the_first_one_alone() {
    let sandbox = Sandbox::new();
    sandbox.run(&["list"]);
    let pid = sandbox.daemon_pid();

    // It says that a daemon is ready, which is true, and ends.
    let second = sandbox.run(&["daemon"]);
    assert_eq!(
        second,
        Run::ok("ready\n", "gypaete: a daemon is already running\n")
    );
    assert_eq!(sandbox.daemon_pid(), pid);
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));
}

#[test]
fn attach_shows_a_session_in_the_terminal_and_detaches() {
    let sandbox = Sandbox::new();
    let outer = sandbox.in_a_terminal(&[
        "new",
        "-C",
        "/",
        "--",
        "sh",
        "-c",
        r"printf '\033[1;32mhello\033[0m\r\n'; stty size; cat",
    ]);

    // The session has the size of the terminal, and its colors.
    let screen = outer.wait_for_text("24 80");
    assert_eq!(screen.row_text(0), "hello");
    assert!(screen.modes.contains(Modes::ALT_SCREEN));
    let (plain, green) = (screen.row(1)[0], screen.row(0)[0]);
    assert_ne!(green.fg, plain.fg);
    assert_eq!(green.bg, plain.bg);

    // What is typed reaches the program, whose echo comes back.
    outer.type_bytes(b"typed\r");
    outer.wait_for("the echo", |screen| {
        screen.row_text(2) == "typed" && screen.row_text(3) == "typed"
    });

    // The terminal is resized: so is the session.
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    outer.terminal.resize(GridSize::new(60, 10), (0, 0));
    loop {
        match events
            .recv_timeout(PATIENCE)
            .expect("the session is resized")
        {
            ClientEvent::SessionChanged(info) if info.size == GridSize::new(60, 10) => break,
            _ => {}
        }
    }

    // Ctrl+\ detaches: the terminal is given back, the session goes on.
    outer.type_bytes(b"\x1c");
    let screen = outer.wait_for_text("[detached from session 1]");
    assert!(!screen.modes.contains(Modes::ALT_SCREEN));
    assert_eq!(outer.wait_for_exit(), Some(0));
    assert!(sandbox.run(&["list"]).stdout.contains("1   running"));

    // Attaching again shows the session as it is.
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for("the session again", |screen| {
        screen.row_text(0) == "hello" && screen.row_text(3) == "typed"
    });
    outer.type_bytes(b"\x1c");
    assert_eq!(outer.wait_for_exit(), Some(0));
}

#[test]
fn attach_passes_on_modes_and_says_when_the_program_exits() {
    let sandbox = Sandbox::new();
    let outer = sandbox.in_a_terminal(&[
        "new",
        "-C",
        "/",
        "--",
        "sh",
        "-c",
        r"printf '\033[?1h\033[?2004h\033[?1000h\033[?1006h\033]2;busy\007ready'; read -r _; exit 3",
    ]);

    // The outer terminal encodes keys and the mouse as the program asked.
    let wanted = Modes::APP_CURSOR | Modes::BRACKETED_PASTE | Modes::MOUSE_CLICK | Modes::MOUSE_SGR;
    outer.wait_for("the modes of the program", |screen| {
        screen.row_text(0) == "ready" && screen.modes.contains(wanted)
    });

    outer.type_bytes(b"\r");
    let screen = outer.wait_for_text("[the program exited with status 3; press a key to leave]");
    assert_eq!(screen.cursor, None);
    assert!(!screen.modes.intersects(wanted), "{:?}", screen.modes);

    outer.type_bytes(b"q");
    let screen = outer.wait_for_text("`gypaete close 1` forgets it]");
    assert!(
        screen
            .text()
            .contains("[session 1: the program exited with status 3;")
    );
    assert_eq!(outer.wait_for_exit(), Some(0));

    // The session is still there, with its last screen, until it is closed.
    assert!(sandbox.run(&["list"]).stdout.contains("1   exited 3"));
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for_text("press a key to leave");
    assert_eq!(outer.screen().row_text(0), "ready");
    outer.type_bytes(b" ");
    assert_eq!(outer.wait_for_exit(), Some(0));
}

#[test]
fn attach_ends_when_the_session_is_closed_elsewhere() {
    let sandbox = Sandbox::new();
    let outer = sandbox.in_a_terminal(&["new", "-C", "/", "--", "sh", "-c", "printf up; cat"]);
    outer.wait_for_text("up");

    assert_eq!(sandbox.run(&["close", "1"]), Run::ok("", ""));
    outer.wait_for_text("[session 1 was closed]");
    assert_eq!(outer.wait_for_exit(), Some(0));

    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for_text("gypaete: there is no session 1");
    assert_eq!(outer.wait_for_exit(), Some(1));
}

/// Waits until a session has this status, woken by what the daemon reports.
fn wait_for_status(
    client: &Client,
    events: &Receiver<ClientEvent>,
    session: &str,
    status: Status,
) -> SessionInfo {
    loop {
        let sessions = client.list_sessions().expect("list");
        let info = sessions
            .into_iter()
            .find(|info| info.id.as_str() == session)
            .expect("the session exists");
        if info.status == status {
            return info;
        }
        events.recv_timeout(PATIENCE).unwrap_or_else(|_| {
            panic!("session {session} never became {status:?}; it is {info:?}")
        });
    }
}

#[test]
fn an_agent_reports_its_status_through_its_hooks() {
    let sandbox = Sandbox::new();
    let agent = sandbox.fake_agent();
    let created = sandbox.run(&["new", "-d", "-C", "/", "--", &agent, "--resume"]);
    assert_eq!(created, Run::ok("1\n", ""));

    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let mut watched = Watched::attach(&client, "1");
    let say = |word: &str| {
        watched
            .terminal
            .send_input(format!("{word}\r").into_bytes())
    };

    // Its first hook says that it is there, before anything is asked of it.
    let idle = wait_for_status(&client, &events, "1", Status::Idle);
    assert_eq!(idle.agent, "claude");
    assert_eq!(idle.args, ["--resume"]);

    say("prompt");
    wait_for_status(&client, &events, "1", Status::Working);
    say("tool");
    say("ask");
    let waiting = wait_for_status(&client, &events, "1", Status::Waiting);
    assert_eq!(waiting.status_detail, "Bash: Run the tests");
    let listed = sandbox.run(&["list"]);
    let lines: Vec<&str> = listed.stdout.lines().collect();
    assert!(
        lines[0].starts_with("ID  STATE    NAME") && lines[0].ends_with("  STATUS"),
        "{listed:?}"
    );
    assert!(
        lines[1].starts_with("1   waiting  -") && lines[1].ends_with("  Bash: Run the tests"),
        "{listed:?}"
    );

    say("batch");
    wait_for_status(&client, &events, "1", Status::Working);
    say("stop");
    let done = wait_for_status(&client, &events, "1", Status::Done);
    assert_eq!(done.status_detail, "All tests pass.");

    watched.screen_until(|screen| {
        let text = screen.text();
        text.contains("started with: --resume") && !text.contains("the hook failed")
    });

    // An agent that is left takes its session along.
    watched.terminal.send_input(b"end\r".to_vec());
    loop {
        let event = events.recv_timeout(PATIENCE).expect("the session goes");
        if matches!(event, ClientEvent::SessionRemoved(id) if id.as_str() == "1") {
            break;
        }
    }
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));
}

#[test]
fn a_stopped_session_is_listed_and_attach_starts_it_again() {
    let sandbox = Sandbox::new();
    let script = r"printf 'one\r\n'; cat";
    let created = sandbox.run(&[
        "new", "-d", "--name", "demo", "-C", "/", "--", "sh", "-c", script,
    ]);
    assert_eq!(created, Run::ok("1\n", ""));
    {
        let (client, _events) = sandbox.client();
        let mut watched = Watched::attach(&client, "1");
        watched.screen_until(|screen| screen.row_text(0) == "one");
    }

    // Everything stops. The next command starts a daemon, which lists the
    // session: nothing runs in it.
    sandbox.stop_everything();
    let listed = sandbox.run(&["list"]);
    let lines: Vec<&str> = listed.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{listed:?}");
    assert!(
        lines[1].starts_with("1   stopped  demo  sh -c ") && lines[1].ends_with("  /"),
        "{listed:?}"
    );
    // Without a terminal nothing attaches, and nothing is started either.
    assert_eq!(
        sandbox.run(&["attach", "1"]),
        Run::failed("gypaete: attaching needs a terminal on standard input and output\n")
    );
    assert!(sandbox.run(&["list"]).stdout.contains("1   stopped"));

    // Attaching starts it. Its terminal shows what it showed, and its
    // program, which is neither a shell nor an agent, waits to be asked
    // for: it would do again whatever it did.
    let ones = |screen: &Snapshot| screen.text().lines().filter(|line| *line == "one").count();
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    let screen = outer.wait_for_text("Press Enter to run again: sh -c ");
    assert_eq!(screen.row_text(0), "one");
    assert_eq!(ones(&screen), 1);
    assert!(sandbox.run(&["list"]).stdout.contains("1   running  demo"));
    outer.type_bytes(b"\r");
    outer.wait_for("the program, run again", |screen| ones(screen) == 2);
    outer.type_bytes(b"typed\r");
    outer.wait_for("the echo", |screen| {
        screen
            .text()
            .lines()
            .filter(|line| *line == "typed")
            .count()
            == 2
    });
    outer.type_bytes(b"\x1c");
    outer.wait_for_text("[detached from session 1]");
    assert_eq!(outer.wait_for_exit(), Some(0));

    // Stopped under a terminal that shows it, a session says so there.
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for("the session again", |screen| ones(screen) == 2);
    sandbox.stop_everything();
    outer.wait_for_text("[session 1 was stopped; `gypaete attach 1` starts it again]");
    assert_eq!(outer.wait_for_exit(), Some(0));

    // A program that is not asked for is not run: the session is then one
    // whose program ended.
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for_text("Press Enter to run again: sh -c ");
    outer.type_bytes(b"\x04");
    let screen = outer.wait_for_all(&[
        "[gypaete: nothing was run.]",
        "[the program exited with status 0; press a key to leave]",
    ]);
    assert_eq!(ones(&screen), 2);
    outer.type_bytes(b" ");
    assert_eq!(outer.wait_for_exit(), Some(0));

    // Closing a session that is stopped forgets it.
    sandbox.stop_everything();
    assert!(sandbox.run(&["list"]).stdout.contains("1   stopped"));
    assert_eq!(sandbox.run(&["close", "1"]), Run::ok("", ""));
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));
    // And the next session is not given its place.
    let created = sandbox.run(&["new", "-d", "-C", "/", "--", "sh", "-c", "cat"]);
    assert_eq!(created, Run::ok("2\n", ""));
}

#[test]
fn an_agent_that_was_stopped_goes_on_with_its_conversation() {
    let sandbox = Sandbox::new();
    let agent = sandbox.fake_agent();
    let created = sandbox.run(&[
        "new",
        "-d",
        "-C",
        "/",
        "--",
        &agent,
        "--model",
        "opus",
        "Fix the parser",
    ]);
    assert_eq!(created, Run::ok("1\n", ""));
    {
        // What is said to it tells which conversation it is in: before that,
        // there is none to go on with.
        let (client, events) = sandbox.client();
        client.subscribe().expect("subscribe");
        wait_for_status(&client, &events, "1", Status::Idle);
        let mut watched = Watched::attach(&client, "1");
        watched.screen_until(|screen| {
            screen
                .text()
                .contains("started with: --model opus Fix the parser")
        });
        watched.terminal.send_input(b"prompt\r".to_vec());
        wait_for_status(&client, &events, "1", Status::Working);
    }

    sandbox.stop_everything();
    let listed = sandbox.run(&["list"]);
    assert!(listed.stdout.contains("1   stopped"), "{listed:?}");

    // Attaching starts the agent at once, on that conversation and without
    // what was first asked of it, below what its terminal showed.
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    let screen = outer.wait_for_text("started with: --model opus --resume conversation-7");
    let text = screen.text();
    assert!(
        text.contains("started with: --model opus Fix the parser"),
        "{text}"
    );
    assert!(!text.contains("Press Enter"), "{text}");
    assert!(!text.contains("the hook failed"), "{text}");

    // It reports as before, and is listed as what was asked for.
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let idle = wait_for_status(&client, &events, "1", Status::Idle);
    assert_eq!(idle.agent, "claude");
    assert_eq!(idle.args, ["--model", "opus", "Fix the parser"]);
    outer.type_bytes(b"prompt\r");
    wait_for_status(&client, &events, "1", Status::Working);
    outer.type_bytes(b"\x1c");
    assert_eq!(outer.wait_for_exit(), Some(0));
}

#[test]
fn a_conversation_where_nothing_is_trusted_says_where_it_is_asked() {
    let sandbox = Sandbox::new();
    let agent = sandbox.fake_agent();
    let refused = sandbox.run(&["new", "-d", "--conversation", "-C", "/", "--", &agent]);
    assert_eq!((refused.code, refused.stdout.as_str()), (Some(1), ""));
    for words in [
        "files of / can be trusted",
        "start one there from the window",
    ] {
        assert!(refused.stderr.contains(words), "{refused:?}");
    }
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));
}

#[test]
fn codex_reports_and_goes_on_with_its_conversation() {
    let sandbox = Sandbox::new();
    let codex = write_program(&sandbox.programs().join("codex"), FAKE_CODEX);
    let codex = codex.to_str().expect("a path that is text");
    let created = sandbox.run(&[
        "new", "-d", "-C", "/", "--", codex, "-m", "gpt-5.4", "Fix it",
    ]);
    assert_eq!(created, Run::ok("1\n", ""));

    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for_text("started with: -m gpt-5.4 Fix it");
    outer.type_bytes(b"prompt\r");
    let working = wait_for_status(&client, &events, "1", Status::Working);
    assert_eq!(working.agent, "codex");
    assert_eq!(working.args, ["-m", "gpt-5.4", "Fix it"]);
    outer.type_bytes(b"ask\r");
    let waiting = wait_for_status(&client, &events, "1", Status::Waiting);
    assert_eq!(waiting.status_detail, "Bash: May I run the tests?");
    outer.type_bytes(b"ran\r");
    wait_for_status(&client, &events, "1", Status::Working);
    outer.type_bytes(b"fail\r");
    let done = wait_for_status(&client, &events, "1", Status::Done);
    assert_eq!(done.status_detail, "Try again later.");
    let text = outer.wait_for_text("did fail").text();
    assert!(!text.contains("the hook failed"), "{text}");
    outer.type_bytes(b"\x1c");
    assert_eq!(outer.wait_for_exit(), Some(0));

    // Stopped with everything else, it goes on where it was.
    sandbox.stop_everything();
    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    outer.wait_for_text("started with: -m gpt-5.4 resume thread-7");
    outer.type_bytes(b"\x1c");
    assert_eq!(outer.wait_for_exit(), Some(0));
}

#[test]
fn what_is_told_to_end_ends_as_when_it_is_asked_to() {
    let sandbox = Sandbox::new();
    // The program tells which process hosts its session: its parent.
    let script = r#"printf 'host %s\r\n' "$PPID"; cat"#;
    let created = sandbox.run(&["new", "-d", "-C", "/", "--", "sh", "-c", script]);
    assert_eq!(created, Run::ok("1\n", ""));
    let host: u32 = {
        let (client, _events) = sandbox.client();
        let mut watched = Watched::attach(&client, "1");
        watched.screen_until(|screen| {
            screen.row_text(1).is_empty() && screen.cursor.is_some_and(|cursor| cursor.row == 1)
        });
        let said = watched.screen.row_text(0);
        said.strip_prefix("host ")
            .and_then(|pid| pid.parse().ok())
            .unwrap_or_else(|| panic!("expected the host, got {said:?}"))
    };

    // A daemon that is told to end stops as when it is asked to: its
    // sessions go on, and the next daemon finds them.
    signal("TERM", &[sandbox.daemon_pid()]);
    sandbox.wait_for_no_daemon();
    assert!(!sandbox.0.daemon_socket().exists());
    assert!(sandbox.run(&["list"]).stdout.contains("1   running"));

    // A machine that shuts down tells every process to end. The host
    // keeps what its terminal shows, and the session is then stopped, for
    // the next daemon as for this one.
    signal("TERM", &[host]);
    sandbox.wait_for_stopped("1");
    signal("TERM", &[sandbox.daemon_pid()]);
    sandbox.wait_for_no_daemon();
    assert!(sandbox.run(&["list"]).stdout.contains("1   stopped"));

    let outer = sandbox.in_a_terminal(&["attach", "1"]);
    let screen = outer.wait_for_text("Press Enter to run again: sh -c ");
    assert_eq!(screen.row_text(0), format!("host {host}"));
    outer.type_bytes(b"\x1c");
    assert_eq!(outer.wait_for_exit(), Some(0));
}

#[test]
fn an_agent_can_be_named_and_found_on_the_path() {
    let sandbox = Sandbox::new();
    sandbox.fake_agent();
    let path = std::env::join_paths(std::iter::once(sandbox.programs()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .expect("a path");
    let created = sandbox
        .command(&["new", "-d", "-C", "/", "--agent", "claude"])
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .expect("gypaete runs");
    assert_eq!(Run::from(created), Run::ok("1\n", ""));

    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let idle = wait_for_status(&client, &events, "1", Status::Idle);
    assert_eq!(idle.agent, "claude");
    assert_eq!(idle.program, "claude");

    assert_eq!(
        sandbox.run(&["new", "-d", "--agent", "clod", "--", "cat"]),
        Run::failed(
            "gypaete: \"clod\" is not an agent this daemon knows: it knows claude, codex\n"
        )
    );
}

#[test]
fn a_hook_never_answers_its_agent() {
    let sandbox = Sandbox::new();
    assert_eq!(sandbox.run(&["new", "-d", "--", "cat"]), Run::ok("1\n", ""));
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let stop = r#"{"hook_event_name":"Stop","last_assistant_message":"Done."}"#;

    // Whatever it is run with, and whether or not there is someone to report
    // to, a hook prints nothing and succeeds: its agent would take anything
    // else for an answer.
    for (args, session, said) in [
        (&["hook"][..], Some("1"), stop),
        (&["hook", "clod"], Some("1"), stop),
        (&["hook", "claude", "more"], Some("1"), stop),
        (&["hook", "claude"], None, stop),
        (&["hook", "claude"], Some("99"), stop),
        (&["hook", "claude"], Some("1"), "not json"),
        (&["hook", "claude"], Some("1"), ""),
    ] {
        let run = sandbox.hook(args, session, said);
        assert_eq!((run.code, run.stdout.as_str()), (Some(0), ""), "{args:?}");
    }
    assert_eq!(
        client.list_sessions().expect("list")[0].status,
        Status::None
    );

    // Any program in a session can report for it this way.
    assert_eq!(
        sandbox.hook(&["hook", "claude"], Some("1"), stop),
        Run::ok("", "")
    );
    let done = wait_for_status(&client, &events, "1", Status::Done);
    assert_eq!(done.status_detail, "Done.");

    // Without a daemon, it gives up at once and starts none.
    sandbox.kill_daemon();
    assert_eq!(
        sandbox.hook(&["hook", "claude"], Some("1"), stop),
        Run::ok("", "")
    );
    assert!(
        Client::connect(&sandbox.0.daemon_socket(), "test client", |_| {}).is_err(),
        "a hook started a daemon"
    );
}

/// A repository with a setup script and a file git does not track, known
/// to the daemon of the sandbox as `app`.
fn known_repository(sandbox: &Sandbox) -> PathBuf {
    let app = sandbox.repository("app");
    write_program(&app.join(".gypaete/setup"), SETUP);
    std::fs::write(app.join(".env"), "SECRET=1\n").expect("write a file");
    assert_eq!(
        sandbox.run_in(&app, &["repo", "add"]),
        Run::ok(&format!("app  {}\n", app.display()), "")
    );
    app
}

#[test]
fn a_task_gets_a_branch_a_worktree_and_what_its_repository_sets_up() {
    let sandbox = Sandbox::new();
    assert_eq!(
        sandbox.run(&["repo", "list"]),
        Run::ok("", "No repository.\n")
    );
    assert_eq!(
        sandbox.run(&["worktree", "list"]),
        Run::ok("", "No repository.\n")
    );
    let app = known_repository(&sandbox);
    assert_eq!(
        sandbox.run(&["repo", "list"]),
        Run::ok(&format!("NAME  DIRECTORY\napp   {}\n", app.display()), "")
    );

    // Typed in the repository: the branch is created with its worktree, the
    // script of the repository sets the worktree up in the terminal of the
    // session, and only then does the program start, in the worktree.
    let outer = sandbox.in_a_terminal_at(
        Some(&app),
        &[
            "new",
            "-w",
            "feat/scroll",
            "--",
            "sh",
            "-c",
            r#"echo "now in $(basename "$PWD") with $(cat .env)"; exec cat"#,
        ],
    );
    let screen = outer.wait_for_text("now in feat-scroll with SECRET=1");
    let shown = screen.text();
    assert!(
        shown.contains("[gypaete: setting up this worktree with"),
        "{shown}"
    );
    assert!(shown.contains("setting up feat-scroll from app"), "{shown}");
    let worktree = sandbox.worktree("app", "feat-scroll");
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "feat/scroll");

    // The session is listed by its worktree, and described by the program
    // that was asked for, not by what set the worktree up.
    let listed = sandbox.run(&["list"]).stdout;
    let row: Vec<&str> = listed
        .lines()
        .nth(1)
        .expect("a session")
        .split_whitespace()
        .collect();
    assert_eq!(row[..5], ["1", "running", "-", "sh", "-c"], "{listed}");
    assert_eq!(row.last(), Some(&"app/feat-scroll"), "{listed}");

    let listed = sandbox.run(&["worktree", "list"]).stdout;
    let rows: Vec<Vec<&str>> = listed
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    let (app_path, worktree_path) = (app.to_string_lossy(), worktree.to_string_lossy());
    assert_eq!(
        rows,
        [
            vec!["REPOSITORY", "WORKTREE", "BRANCH", "SESSIONS", "DIRECTORY"],
            vec!["app", "-", "main", "-", &app_path],
            vec!["app", "feat-scroll", "feat/scroll", "1", &worktree_path],
        ],
        "{listed}"
    );
    assert_eq!(sandbox.run(&["worktree", "ls", "app"]).stdout, listed);

    // A worktree is not removed under a program that runs in it. Without a
    // repository, the one the command is typed in is meant.
    assert_eq!(
        sandbox.run_in(&app, &["worktree", "remove", "feat-scroll"]),
        Run::failed("gypaete: session 1 still runs in feat-scroll: close it first\n")
    );
    assert_eq!(sandbox.run(&["close", "1"]), Run::ok("", ""));
    assert_eq!(outer.wait_for_exit(), Some(0));
    // Nor when it holds what git does not have, here the file the script
    // left: git refuses, and only `--force` gets past that.
    let refused = sandbox.run(&["worktree", "remove", "-r", "app", "feat-scroll"]);
    assert_eq!(refused.code, Some(1));
    assert!(
        refused.stderr.starts_with("gypaete: git refused: "),
        "{refused:?}"
    );
    assert!(worktree.join(".env").exists());
    assert_eq!(
        sandbox.run(&["worktree", "rm", "--force", "-r", "app", "feat-scroll"]),
        Run::ok("", "")
    );
    assert!(!worktree.exists());
    // The branch outlives its worktree.
    assert_eq!(
        git(&app, &["branch", "--list", "feat/scroll"]),
        "feat/scroll"
    );
    assert_eq!(
        sandbox.run(&["worktree", "remove", "-r", "app", "feat-scroll", "other"]),
        Run::failed(
            "gypaete: app has no worktree called feat-scroll\n\
             gypaete: app has no worktree called other\n"
        )
    );

    assert_eq!(sandbox.run(&["repo", "remove", "app"]), Run::ok("", ""));
    assert_eq!(
        sandbox.run(&["repo", "list"]),
        Run::ok("", "No repository.\n")
    );
    assert_eq!(
        sandbox.run(&["repo", "remove", "app"]),
        Run::failed("gypaete: no repository is called app\n")
    );
    assert!(app.join("README").exists());
}

#[test]
fn an_agent_says_that_its_worktree_is_ready_to_be_merged() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    let commit = ["commit", "--quiet", "--allow-empty", "--message", "work"];
    sandbox.run_in(&app, &["repo", "add"]);
    let started = sandbox.run_in(&app, &["new", "-d", "-w", "fix", "--", "cat"]);
    assert_eq!(started.code, Some(0), "{started:?}");
    let fix = sandbox.worktree("app", "fix");

    assert_eq!(
        sandbox.run_in(&fix, &["ready"]),
        Run::failed(
            "gypaete: fix has no commit that main does not have: there is nothing to merge\n"
        )
    );
    git(&fix, &commit);
    let said = "fix is ready: 1 commit to merge into main. The user merges it from the window of Gypaete, which then removes the worktree: leave both to them.\n";
    assert_eq!(
        sandbox.run_in(&fix, &["ready", "the wheel scrolls"]),
        Run::ok(said, "")
    );
    let listed = sandbox.run(&["worktree", "list"]).stdout;
    assert!(
        listed.trim_end().ends_with("1 commit: the wheel scrolls"),
        "{listed}"
    );
    // A card for the user on the standard input, which has to be one.
    let at = fix.to_string_lossy().into_owned();
    let refused = sandbox.hook(&["ready", "-C", &at, "the wheel"], None, "It scrolls.\n");
    assert_eq!(refused.code, Some(1), "{refused:?}");
    assert!(
        refused.stderr.starts_with(
            "gypaete: the card is not taken: it starts with words under no heading; its \
             headings are \"## For you\""
        ),
        "{refused:?}"
    );
    let card = "## For you\nThe wheel scrolls the page.\n";
    assert_eq!(
        sandbox.hook(&["ready", "-C", &at, "the wheel scrolls"], None, card),
        Run::ok(said, "")
    );
    assert_eq!(
        sandbox.run_in(&fix, &["ready", "--undo"]),
        Run::ok("Not ready to be merged any more.\n", "")
    );
    assert!(!sandbox.run(&["worktree", "list"]).stdout.contains("READY"));
    // From elsewhere, and what has moved on is said. In other words than the
    // commit of the worktree: made in the same second, it would be the same.
    git(
        &app,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--message",
            "elsewhere",
        ],
    );
    let refused = sandbox.run(&["ready", "-C", &fix.to_string_lossy()]);
    assert_eq!(refused.code, Some(1));
    assert!(
        refused
            .stderr
            .starts_with("gypaete: main has 1 commit that fix does not have: merge main"),
        "{refused:?}"
    );
}

#[test]
fn a_setup_that_fails_keeps_the_program_from_starting() {
    let sandbox = Sandbox::new();
    let app = known_repository(&sandbox);

    let outer = sandbox.in_a_terminal(&[
        "new",
        "--repository",
        "app",
        "--worktree",
        "broken",
        "--",
        "sh",
        "-c",
        "echo THE-PROGRAM-RAN; exec cat",
    ]);
    let screen = outer.wait_for_all(&[
        "setting up broken from app",
        "the setup script failed (exit status: 3)",
        "[the program exited with status 3; press a key to leave]",
    ]);
    let shown = screen.text();
    assert!(!shown.contains("THE-PROGRAM-RAN"), "{shown}");
    outer.type_bytes(b"q");
    assert_eq!(outer.wait_for_exit(), Some(0));

    // The worktree is there, as the script left it, and can be removed.
    let worktree = sandbox.worktree("app", "broken");
    assert!(worktree.join("README").exists());
    assert!(!worktree.join(".env").exists());
    assert_eq!(
        sandbox.run_in(&app, &["worktree", "remove", "broken"]),
        Run::ok("", "")
    );
    assert!(!worktree.exists());
}

#[test]
fn a_setup_that_is_interrupted_is_the_one_that_decides() {
    let sandbox = Sandbox::new();
    known_repository(&sandbox);
    let task = |worktree: &'static str| {
        sandbox.in_a_terminal(&[
            "new",
            "--repository",
            "app",
            "--worktree",
            worktree,
            "--",
            "sh",
            "-c",
            "echo THE-PROGRAM-RAN; exec cat",
        ])
    };

    // Ctrl+C: the terminal of the session turns it into a signal for the
    // script and for what waits for it. The script ends on it, and that is
    // said, with the code a shell gives to such an end.
    let outer = task("slow");
    outer.wait_for_text("WAITING-FOR-A-LINE");
    outer.type_bytes(b"\x03");
    let screen = outer.wait_for_all(&[
        "the setup script failed (signal: 2 (SIGINT))",
        "[the program exited with status 130; press a key to leave]",
    ]);
    let shown = screen.text();
    assert!(!shown.contains("WENT-ON"), "{shown}");
    assert!(!shown.contains("THE-PROGRAM-RAN"), "{shown}");
    outer.type_bytes(b"q");
    assert_eq!(outer.wait_for_exit(), Some(0));

    // A script that takes the signal to finish its work, and says that all
    // went well, is followed by the program.
    let outer = task("careful");
    outer.wait_for_text("WAITING-FOR-A-LINE");
    outer.type_bytes(b"\x03");
    let screen = outer.wait_for_all(&["CLEANED-UP", "THE-PROGRAM-RAN"]);
    let shown = screen.text();
    assert!(!shown.contains("the setup script failed"), "{shown}");
    // And the program is back to ending on that key.
    outer.type_bytes(b"\x03");
    outer.wait_for_text("; press a key to leave]");
    outer.type_bytes(b"q");
    assert_eq!(outer.wait_for_exit(), Some(0));
}

#[test]
fn what_cannot_be_done_with_a_repository_is_said() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    let outside = sandbox.programs().join("outside");
    std::fs::create_dir_all(&outside).expect("create a directory");

    let run = sandbox.run_in(&outside, &["repo", "add"]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.stderr.starts_with(&format!(
            "gypaete: {} is not in a git repository: git says: ",
            outside.canonicalize().expect("a real path").display()
        )),
        "{run:?}"
    );
    // A worktree is only created in a repository that was added.
    assert_eq!(
        sandbox.run_in(&app, &["new", "-d", "-w", "fix", "--", "cat"]),
        Run::failed(&format!(
            "gypaete: the repository at {} is not one Gypaete knows: it has to be added first\n",
            app.display()
        ))
    );
    assert_eq!(
        sandbox.run_in(&app, &["worktree", "remove", "fix"]).code,
        Some(1)
    );

    // Under a name that is given, and from another directory.
    assert_eq!(
        sandbox.run(&["repo", "add", "--name", "site", &app.to_string_lossy()]),
        Run::ok(&format!("site  {}\n", app.display()), "")
    );
    assert_eq!(
        sandbox.run(&["new", "-d", "-r", "site", "-w", "a b", "--", "cat"]),
        Run::failed("gypaete: \"a b\" cannot be the name of a branch\n")
    );
    assert_eq!(
        sandbox
            .run(&[
                "new", "-d", "-r", "site", "-w", "fix", "-b", "nowhere", "--", "cat"
            ])
            .code,
        Some(1)
    );
    assert_eq!(sandbox.run(&["list"]), Run::ok("", "No session.\n"));
    assert_eq!(git(&app, &["branch", "--list"]), "* main");

    // At a glance, by its name or from inside it.
    let project = sandbox.run(&["project", "site"]);
    assert_eq!(project.code, Some(0), "{project:?}");
    let lines: Vec<&str> = project.stdout.lines().collect();
    assert_eq!(lines[0], "site, on main: 1 commit");
    assert!(lines[1].starts_with("Last commit "), "{project:?}");
    assert_eq!(sandbox.run_in(&app, &["project"]).stdout, project.stdout);
    assert_eq!(
        sandbox.run(&["project", "nothing"]),
        Run::failed("gypaete: no repository is called nothing\n")
    );

    // Where a new branch starts can be said.
    let first = git(&app, &["rev-parse", "HEAD"]);
    git(
        &app,
        &["commit", "--quiet", "--allow-empty", "--message", "second"],
    );
    let created = sandbox.run(&[
        "new", "-d", "-r", "site", "-w", "earlier", "--base", &first, "--", "cat",
    ]);
    // Which number it got is not the point: the sessions that could not be
    // started each took one.
    assert_eq!(
        (created.code, created.stderr.as_str()),
        (Some(0), ""),
        "{created:?}"
    );
    assert_eq!(
        git(&sandbox.worktree("site", "earlier"), &["rev-parse", "HEAD"]),
        first
    );
}

#[test]
fn the_topics_of_a_project_are_kept_in_its_files() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    let topic = |directory: &Path, words: &[&str]| {
        sandbox.run_in(directory, &[&["topic"][..], words].concat())
    };
    let none = "No topic. `gypaete topic --help` says what they are and how one is written.\n";
    assert_eq!(topic(&app, &["list"]), Run::ok("", none));
    assert_eq!(
        topic(
            &app,
            &[
                "new",
                "La page d'accueil",
                "--name",
                "home",
                "--kind",
                "look",
                "--stage",
                "design",
                "--lasting",
                "--goal",
                "Voir tous les projets.",
                "--step",
                "Dessiner",
                "--step",
                "Choisir",
            ]
        ),
        Run::ok(".gypaete/topics/home.md\n", "")
    );
    let file = app.join(".gypaete/topics/home.md");
    let text = "# La page d'accueil\n\n- Kind: look\n- Stage: design\n- Meant to last: yes\n\n\
                Voir tous les projets.\n\n## Steps\n\n- [ ] Dessiner\n- [ ] Choisir\n";
    assert_eq!(std::fs::read_to_string(&file).expect("the file"), text);
    assert_eq!(
        topic(&app, &["new", "Home"]),
        Run::failed("gypaete: there is a topic \"home\" already\n")
    );
    git(&app, &["add", "--all"]);
    git(&app, &["commit", "--quiet", "--message", "topics"]);

    // In a folder of a worktree, on the files of that worktree and no other.
    let worktree = sandbox.programs().join("wt");
    let path = worktree.to_string_lossy();
    git(&app, &["worktree", "add", "--quiet", "-b", "home", &path]);
    let deep = worktree.join("src/deep");
    std::fs::create_dir_all(&deep).expect("a directory");
    assert_eq!(
        topic(&deep, &["step", "home", "1"]),
        Run::ok("home: design, 1 of 2 steps\n", "")
    );
    assert_eq!(
        topic(&deep, &["stage", "home", "prototype"]),
        Run::ok("home: prototype, 1 of 2 steps\n", "")
    );
    assert_eq!(std::fs::read_to_string(&file).expect("the file"), text);
    assert_eq!(
        topic(&deep, &["list"]),
        Run::ok(
            "TOPIC   STAGE      STEPS   MISSING  THEME  KIND  LASTS  TITLE\n\
             home *  prototype  1 of 2  -        -      look  yes    La page d'accueil\n",
            "* the branch checked out here works on it\n"
        )
    );
    // The one of the branch, without its name.
    let shown = topic(&deep, &["show"]);
    assert_eq!(shown.code, Some(0), "{shown:?}");
    assert!(
        shown
            .stdout
            .ends_with("\n1. [x] Dessiner\n2. [ ] Choisir\n"),
        "{shown:?}"
    );
    assert_eq!(
        topic(&app, &["show"]).stderr,
        "gypaete: no topic is tied to the branch main: `gypaete topic list` has those there are, \
         and `gypaete topic branch <topic>` ties one\n"
    );

    // Finished, it is folded; and a mistake is said with its line.
    assert_eq!(topic(&deep, &["step", "home", "2"]).code, Some(0));
    assert_eq!(topic(&deep, &["stage", "home", "shipped"]).code, Some(0));
    assert_eq!(
        topic(&deep, &["list"]),
        Run::ok(
            "",
            "1 finished: `gypaete topic list --all` shows them too\n"
        )
    );
    assert_eq!(
        topic(&deep, &["check"]),
        Run::ok("", "1 topic, nothing to correct.\n")
    );
    std::fs::write(&file, text.replace("look", "big")).expect("write the file");
    assert_eq!(
        topic(&app, &["check"]),
        Run {
            code: Some(1),
            stdout: ".gypaete/topics/home.md: line 3: \"big\" is not a kind: it is one of \
                     feature, look, fix, study, maintenance\n"
                .to_owned(),
            stderr: String::new(),
        }
    );
    // No daemon was started for any of it.
    assert!(!sandbox.0.daemon_lock().exists());

    let outside = sandbox.programs().join("outside");
    std::fs::create_dir_all(&outside).expect("a directory");
    assert_eq!(topic(&outside, &["list"]).code, Some(1));
}

#[test]
fn what_a_topic_needs_is_said_and_checked() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    let topic = |words: &[&str]| sandbox.run_in(&app, &[&["topic"][..], words].concat());
    for (title, stage) in [("Link", "shipped"), ("Page", "design"), ("Graph", "idea")] {
        let made = topic(&["new", title, "--stage", stage, "--goal", "It is wanted."]);
        assert_eq!(made.code, Some(0), "{made:?}");
    }
    let home = [
        "new", "Home", "-g", "All.", "-t", "Projects", "--needs", "graph",
    ];
    assert_eq!(topic(&home), Run::ok(".gypaete/topics/home.md\n", ""));
    let graph = Run::ok("graph: idea\n", "");
    assert_eq!(topic(&["needs", "graph", "page", "link"]), graph);
    assert_eq!(topic(&["theme", "graph", "Projects"]), graph);
    assert_eq!(
        topic(&["needs", "graph", "pages"]).stderr,
        "gypaete: there is no topic \"pages\" here: `gypaete topic list --all` has those there \
         are\n"
    );
    let shown = topic(&["show", "graph"]).stdout;
    assert_eq!(
        shown,
        ".gypaete/topics/graph.md\nto finish first, in this order: page\n\
         opens the way to: home\n\n# Graph\n\n- Stage: idea\n- Needs: page, link\n\
         - Theme: Projects\n\nIt is wanted.\n"
    );
    assert!(
        topic(&["show", "home"])
            .stdout
            .contains("\nto finish first, in this order: page, graph\n")
    );
    assert!(
        topic(&["list"])
            .stdout
            .contains("home   idea    -      2        Projects")
    );
    assert_eq!(topic(&["check"]).code, Some(0));

    // The file of what is finished goes with its milestone: nothing is said
    // to be missing, and the line that still names it is.
    std::fs::remove_file(app.join(".gypaete/topics/link.md")).expect("it was there");
    let shown = topic(&["show", "graph"]);
    assert!(
        shown
            .stdout
            .contains("in this order: page\ntaken as done, without a file: link\n"),
        "{shown:?}"
    );
    assert!(shown.stderr.contains("needs link, which has no file here"));
    assert_eq!(topic(&["check"]).code, Some(1));
    assert_eq!(topic(&["needs", "graph", "link", "--undo"]), graph);
    assert_eq!(topic(&["check"]).code, Some(0));

    // Two agents can say something of one topic at the same moment.
    std::thread::scope(|scope| {
        for step in 0..12 {
            let text = format!("Step {step}");
            scope.spawn(move || topic(&["step", "page", "--add", &text]));
        }
    });
    assert!(
        topic(&["show", "page"])
            .stdout
            .contains("\n0 of 12 steps\n")
    );

    // Those that wait for each other are read all the same.
    let round = topic(&["needs", "page", "home"]);
    assert_eq!(round.code, Some(0), "{round:?}");
    assert_eq!(
        topic(&["check"]),
        Run {
            code: Some(1),
            stdout: ".gypaete/topics/graph.md: line 4: it needs page, which needs home, which \
                     needs graph: they wait for each other, and none can be first\n"
                .to_owned(),
            stderr: String::new(),
        }
    );
    assert_eq!(topic(&["list"]).code, Some(0));
    assert_eq!(topic(&["needs", "page", "page"]).code, Some(1));
}

#[test]
fn an_agent_is_told_of_the_topics_of_its_repository() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    assert_eq!(sandbox.run_in(&app, &["repo", "add"]).code, Some(0));
    let new = ["topic", "new", "Phone app", "--kind", "feature"];
    let run = sandbox.run_in(&app, &new);
    assert_eq!(run.code, Some(0), "{run:?}");
    git(&app, &["add", "--all"]);
    git(&app, &["commit", "--quiet", "--message", "topics"]);
    let start = r#"'{"hook_event_name":"SessionStart","source":"startup"}'"#;
    let script = format!("printf '%s' {start} | '{GYPAETE}' hook claude > told; exec cat");
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let args = ["new", "--detached", "-w", "fix", "--", "sh", "-c", &script];
    let run = sandbox.run_in(&app, &args);
    assert_eq!(run.code, Some(0), "{run:?}");
    wait_for_status(&client, &events, "1", Status::Idle);
    let told = sandbox.worktree("app", "fix").join("told");
    let words = std::fs::read_to_string(told).expect("read it");
    assert!(
        words.contains(&format!("{GYPAETE} topic show <name>")),
        "{words}"
    );
}

#[test]
fn an_agent_is_told_how_to_say_that_its_worktree_is_ready_and_says_it() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    assert_eq!(sandbox.run_in(&app, &["repo", "add"]).code, Some(0));
    // It says what its hook answers, then waits.
    let start = r#"'{"hook_event_name":"SessionStart","source":"startup"}'"#;
    let script = format!("printf '%s' {start} | '{GYPAETE}' hook claude > told; exec cat");
    let new = |more: &[&str]| {
        let args = [&["new", "--detached"], more, &["--", "sh", "-c", &script]].concat();
        let run = sandbox.run_in(&app, &args);
        assert_eq!(run.code, Some(0), "{run:?}");
    };
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    let told = |session: &str, directory: &Path| {
        // It answers before it reports.
        wait_for_status(&client, &events, session, Status::Idle);
        std::fs::read_to_string(directory.join("told")).expect("read it")
    };

    // In the main working tree there is nothing to merge.
    new(&[]);
    let words = told("1", &app);
    assert!(words.contains(&format!("{GYPAETE} propose")), "{words}");
    assert!(!words.contains(&format!("{GYPAETE} ready")), "{words}");
    std::fs::remove_file(app.join("told")).expect("delete it");
    new(&["-w", "fix"]);
    let fix = sandbox.worktree("app", "fix");
    let words = told("2", &fix);
    assert!(words.contains("additionalContext"), "{words}");
    assert!(words.contains(&format!("{GYPAETE} ready")), "{words}");
    // This repository has no topics: nothing is said of them.
    assert!(!words.contains(&format!("{GYPAETE} topic")), "{words}");
    std::fs::remove_file(fix.join("told")).expect("delete it");

    // The window is told where it was said.
    git(
        &fix,
        &["commit", "--quiet", "--allow-empty", "--message", "work"],
    );
    let output = sandbox
        .command(&["ready", "the wheel scrolls"])
        .current_dir(&fix)
        .env(SESSION_VARIABLE, "2")
        .output()
        .expect("gypaete runs");
    let said = Run::from(output);
    assert_eq!(said.code, Some(0), "{said:?}");
    assert!(said.stdout.contains("leave both to them"), "{said:?}");
    let listed = client.list_worktrees("app").expect("list");
    let readiness = listed[1].readiness.clone().expect("it is ready");
    assert_eq!(readiness.session, Some(SessionId::new("2")));
}

#[test]
fn an_agent_proposes_a_session_that_only_the_user_starts() {
    let sandbox = Sandbox::new();
    let agent = sandbox.fake_agent();
    let app = sandbox.repository("app");
    assert_eq!(sandbox.run_in(&app, &["repo", "add"]).code, Some(0));
    let new = ["new", "-d", "-r", "app", "-w", "fix", "--", &agent];
    assert_eq!(sandbox.run(&new).code, Some(0));
    let (client, events) = sandbox.client();
    client.subscribe().expect("subscribe");
    wait_for_status(&client, &events, "1", Status::Idle);
    // Work that is not merged, which is not to go with what is proposed.
    let fix = sandbox.worktree("app", "fix");
    git(
        &fix,
        &["commit", "--quiet", "--allow-empty", "--message", "work"],
    );

    let propose = |session: Option<&str>, args: &[&str], message: &str| {
        let mut command = sandbox.command(&[&["propose"], args].concat());
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        command.stderr(Stdio::piped()).env_remove(SESSION_VARIABLE);
        if let Some(session) = session {
            command.env(SESSION_VARIABLE, session);
        }
        let mut child = command.spawn().expect("gypaete runs");
        let mut input = child.stdin.take().expect("it is piped");
        // One that refuses before it reads hangs up.
        let _ = input.write_all(message.as_bytes());
        drop(input);
        Run::from(child.wait_with_output().expect("it ends"))
    };
    let runs = ["--agent", "claude", "--model", "opus", "--effort", "high"];
    let about = [&runs[..], &["--name", "bones", "Animate the bones"]].concat();
    assert_eq!(propose(None, &about, "Draw it.").code, Some(1));
    assert_eq!(propose(Some("1"), &about, " \n").code, Some(1));
    let odd = [&runs[..], &["--name", "../bones", "Animate the bones"]].concat();
    assert_eq!(propose(Some("1"), &odd, "Draw it.").code, Some(1));
    // The user is told what it runs with, which can be had.
    let said = propose(Some("1"), &["--name", "bones", "Animate"], "Draw it.");
    assert!(
        said.stderr.contains("--agent, --model and --effort"),
        "{said:?}"
    );
    for (agent, effort, why) in [
        ("vibe", "high", "the user keeps claude, codex"),
        ("claude", "huge", "it has low, medium, high, xhigh, max"),
    ] {
        let runs = ["-a", agent, "-m", "opus", "-e", effort];
        let about = [&runs[..], &["--name", "bones", "Animate"]].concat();
        let said = propose(Some("1"), &about, "Draw it.");
        assert!(said.stderr.contains(why), "{said:?}");
    }
    let said = propose(Some("1"), &about, "--help\nDraw \"it\" first.\n");
    assert_eq!(said.code, Some(0), "{said:?}");
    assert!(said.stdout.contains("leave it to them"), "{said:?}");

    // Alone, it says where a request can go: nobody else is there, and once
    // a worktree is, an agent can be proposed in it or asked there.
    let said = propose(Some("1"), &[], "");
    assert_eq!(said.code, Some(0), "{said:?}");
    assert!(said.stdout.contains("with --name."), "{said:?}");
    assert_eq!(propose(None, &[], "").code, Some(1));
    let there = sandbox.worktree("app", "there");
    let there = there.to_str().expect("a path that is text");
    git(&app, &["worktree", "add", "--quiet", "-b", "there", there]);
    let said = propose(Some("1"), &[], "");
    assert!(
        said.stdout.contains("- there; no agent; --in there\n"),
        "{said:?}"
    );
    let to = ["--to", "7", "Animate the bones"];
    let said = propose(Some("1"), &to, "Draw it.");
    assert!(said.stderr.contains("there is no session 7"), "{said:?}");

    // Nothing started, and every client is told of it.
    let sessions = client.list_sessions().expect("list");
    assert_eq!(sessions.len(), 1);
    let [proposal] = &sessions[0].proposals[..] else {
        panic!("one is proposed: {sessions:?}");
    };
    assert_eq!(proposal.summary, "Animate the bones");
    assert_eq!(
        (&*proposal.agent, &*proposal.model, &*proposal.effort),
        ("claude", "opus", "high")
    );

    // Something took the name meanwhile: what is there is left alone.
    git(&app, &["branch", "bones"]);
    let start = || {
        client.create_session(CreateSession {
            program: agent.clone(),
            proposal: proposal.id,
            ..CreateSession::default()
        })
    };
    let started = start().expect("it starts");
    assert_eq!(
        (&*started.repository, &*started.worktree),
        ("app", "bones-2")
    );
    assert_eq!(
        started.args,
        [
            "--model",
            "opus",
            "--effort",
            "high",
            "--",
            "--help\nDraw \"it\" first."
        ]
    );
    assert_eq!(
        git(&sandbox.worktree("app", "bones-2"), &["rev-parse", "HEAD"]),
        git(&app, &["rev-parse", "HEAD"])
    );
    // It is started once.
    assert!(start().is_err());
    let proposed = || {
        let sessions = client.list_sessions().expect("list");
        sessions[0].proposals.clone()
    };
    assert_eq!(proposed(), []);

    let said = propose(
        Some("1"),
        &[&runs[..], &["-n", "docs", "Write"]].concat(),
        "Write it.",
    );
    assert_eq!(said.code, Some(0), "{said:?}");
    assert!(said.stdout.contains("If they dismiss it"), "{said:?}");
    client
        .dismiss_proposal(proposed()[0].id, "")
        .expect("it is dismissed");
    assert_eq!(proposed(), []);
    // Without a reason, its agent is told as its next turn starts, once.
    let prompt = r#"{"hook_event_name":"UserPromptSubmit","prompt":"Go on."}"#;
    let turn = sandbox.hook(&["hook", "claude"], Some("1"), prompt);
    assert!(turn.stdout.contains("\"additionalContext\""), "{turn:?}");
    assert!(turn.stdout.contains("dismissed the session"), "{turn:?}");
    assert!(turn.stdout.contains("Write"), "{turn:?}");
    let turn = sandbox.hook(&["hook", "claude"], Some("1"), prompt);
    assert_eq!(turn.stdout, "", "{turn:?}");

    // Started on another computer, it is not proposed any more, and its agent
    // is not told that it was dismissed.
    let said = propose(
        Some("1"),
        &[&runs[..], &["-n", "far", "Far"]].concat(),
        "Do it there.",
    );
    assert_eq!(said.code, Some(0), "{said:?}");
    client
        .started_elsewhere(proposed()[0].id)
        .expect("it is forgotten");
    assert_eq!(proposed(), []);
    let turn = sandbox.hook(&["hook", "claude"], Some("1"), prompt);
    assert_eq!(turn.stdout, "", "{turn:?}");
    // The daemon that starts it knows nothing of it, and takes a free name.
    let started = client
        .create_session(CreateSession {
            program: agent.clone(),
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: "bones".to_owned(),
                base: String::new(),
            }),
            fresh: true,
            ..CreateSession::default()
        })
        .expect("it starts");
    assert_eq!(started.worktree, "bones-3");
}

#[test]
fn what_sets_a_worktree_up_then_becomes_the_program() {
    let sandbox = Sandbox::new();
    let script = write_program(
        &sandbox.programs().join("setup"),
        "#!/bin/sh\necho set up\nexit \"${SETUP_CODE:-0}\"\n",
    );
    let script = script.to_str().expect("a path that is text");
    let run = |args: &[&str], code: &str, typed: &str| {
        let mut child = sandbox
            .command(args)
            .env("SETUP_CODE", code)
            .env("SHELL", "sh")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("gypaete runs");
        child
            .stdin
            .take()
            .expect("a pipe")
            .write_all(typed.as_bytes())
            .expect("write to the program");
        Run::from(child.wait_with_output().expect("the program ends"))
    };

    // The script, then the program, which ends the way it ends.
    let ran = run(
        &[
            "after-setup",
            script,
            "--",
            "sh",
            "-c",
            "echo then $0 $1; exit 9",
            "a",
            "b",
        ],
        "0",
        "",
    );
    assert_eq!(ran.stdout, "set up\nthen a b\n");
    assert_eq!(ran.code, Some(9));
    assert_eq!(
        ran.stderr,
        format!("[gypaete: setting up this worktree with {script}]\n")
    );

    // A script that fails: its exit code, and no program.
    let ran = run(
        &["after-setup", script, "--", "sh", "-c", "echo then"],
        "3",
        "",
    );
    assert_eq!(ran.stdout, "set up\n");
    assert_eq!(ran.code, Some(3));
    assert!(
        ran.stderr
            .contains("the setup script failed (exit status: 3): nothing else was started"),
        "{ran:?}"
    );

    // Without a program, the shell of the user.
    let ran = run(&["after-setup", script, "--"], "0", "echo from the shell\n");
    assert!(ran.stdout.ends_with("from the shell\n"), "{ran:?}");
    assert_eq!(ran.code, Some(0));

    // What cannot be run is said, with the codes a shell would give.
    let missing = sandbox.programs().join("no-such-script");
    let ran = run(
        &[
            "after-setup",
            &missing.to_string_lossy(),
            "--",
            "echo",
            "then",
        ],
        "0",
        "",
    );
    assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(126)));
    assert!(
        ran.stderr.contains("the setup script could not be run"),
        "{ran:?}"
    );
    let plain = sandbox.programs().join("not-a-program");
    std::fs::write(&plain, "#!/bin/sh\n").expect("write a file");
    let ran = run(
        &[
            "after-setup",
            &plain.to_string_lossy(),
            "--",
            "echo",
            "then",
        ],
        "0",
        "",
    );
    assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(126)));
    assert!(ran.stderr.contains("(is it executable?)"), "{ran:?}");
    let ran = run(
        &["after-setup", script, "--", "gypaete-no-such-program"],
        "0",
        "",
    );
    assert_eq!((ran.stdout.as_str(), ran.code), ("set up\n", Some(127)));
    assert!(
        ran.stderr
            .contains("gypaete: cannot start gypaete-no-such-program: "),
        "{ran:?}"
    );
    for args in [&["after-setup"][..], &["after-setup", script, "sh"]] {
        let ran = run(args, "0", "");
        assert_eq!((ran.stdout.as_str(), ran.code), ("", Some(2)), "{args:?}");
    }

    // In a session, the daemon is left word that the program never ran, and
    // only then.
    let directory = sandbox.programs().join("runtime");
    let noted = directory.join("agents/7/setup-failed");
    for (code, failed) in [("0", false), ("3", true)] {
        let status = sandbox
            .command(&["after-setup", script, "--", "true"])
            .env("SETUP_CODE", code)
            .env("GYPAETE_SESSION", "7")
            .env("GYPAETE_RUNTIME_DIR", &directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("gypaete runs");
        assert_eq!(status.success(), !failed);
        assert_eq!(noted.exists(), failed);
    }
}

/// A stand-in for `direnv`, which finds the file above it as the real one
/// does, and keeps what is allowed in the directory `$ALLOWED`. What it loads
/// is what the file holds, as JSON; a file that holds `broken` fails.
const FAKE_DIRENV: &str = r#"#!/bin/sh
key() { printf '%s' "$1" | tr / _; }
find_file() {
    at=$PWD
    while [ ! -f "$at/.envrc" ]; do
        [ "$at" = / ] && return 1
        at=$(dirname "$at")
    done
    file=$at/.envrc
}
case $1 in
status)
    find_file || { echo '{"state":{"foundRC":null}}'; exit; }
    allowed=1
    [ -f "$ALLOWED/$(key "$file")" ] && allowed=0
    echo "{\"state\":{\"foundRC\":{\"allowed\":$allowed,\"path\":\"$file\"}}}"
    ;;
allow) : > "$ALLOWED/$(key "$2")" ;;
export)
    find_file || { echo '{"TOOL":null,"DIRENV_DIFF":null}'; exit; }
    [ "$(cat "$file")" = broken ] && { echo 'direnv: it is broken' >&2; exit 1; }
    [ "$DIRENV_DIFF" = "$file" ] || cat "$file"
    ;;
esac
"#;

#[test]
fn a_program_is_given_the_environment_of_its_project() {
    let sandbox = Sandbox::new();
    write_program(&sandbox.programs().join("direnv"), FAKE_DIRENV);
    let root = sandbox.programs().join("projects");
    let (app, fix) = (root.join("app"), root.join("fix"));
    let allowed = root.join("allowed");
    for directory in [&app.join("src"), &fix, &allowed, &root.join("plain")] {
        std::fs::create_dir_all(directory).expect("create a directory");
    }
    let path = std::env::join_paths(std::iter::once(sandbox.programs()).chain(
        std::env::split_paths(&std::env::var_os("PATH").expect("a PATH")),
    ))
    .expect("a PATH");
    let describe = |directory: &Path, tool: &str| {
        let file = directory.join(".envrc");
        let content = format!(
            r#"{{"TOOL":"{tool}","GONE":null,"DIRENV_DIFF":"{}"}}"#,
            file.display()
        );
        std::fs::write(file, content).expect("write");
    };
    let allow = |file: &Path| {
        let name = file.to_string_lossy().replace('/', "_");
        std::fs::write(allowed.join(name), "").expect("write");
    };
    let start = |directory: &Path, args: &[&str]| {
        sandbox
            .command(args)
            .current_dir(directory)
            .env("PATH", &path)
            .env("ALLOWED", &allowed)
            .env("GONE", "still there")
            .env_remove("DIRENV_DIFF")
            .env("GYPAETE_REPOSITORY", &app)
            .env(
                "GYPAETE_WORKTREE",
                if directory.starts_with(&fix) {
                    &fix
                } else {
                    &app
                },
            )
            .env("SHELL", "sh")
            .stdin(Stdio::null())
            .output()
            .map(Run::from)
            .expect("gypaete runs")
    };
    let shows = [
        "with-environment",
        "--",
        "sh",
        "-c",
        "echo tool ${TOOL-none} ${GONE-gone}",
    ];

    // Not allowed yet: said, and the program runs all the same.
    describe(&app, "one");
    let ran = start(&app, &shows);
    assert_eq!(
        (ran.stdout.as_str(), ran.code),
        ("tool none still there\n", Some(0))
    );
    assert!(ran.stderr.contains(".envrc is not allowed"), "{ran:?}");

    // Allowed: in the directory of the file and below.
    allow(&app.join(".envrc"));
    for directory in [app.clone(), app.join("src")] {
        let ran = start(&directory, &shows);
        assert_eq!(ran.stdout, "tool one gone\n", "{ran:?}");
        assert_eq!(
            ran.stderr,
            format!("[gypaete: loading the environment of {}]\n", app.display())
        );
    }

    // A worktree with another file is asked about, and one with the same is
    // not: a shell there finds it allowed too.
    describe(&fix, "other");
    let ran = start(&fix, &shows);
    assert_eq!(ran.stdout, "tool none still there\n", "{ran:?}");
    std::fs::copy(app.join(".envrc"), fix.join(".envrc")).expect("copy");
    let ran = start(&fix, &["with-environment", "--"]);
    assert_eq!((ran.stderr.as_str(), ran.code), ("", Some(0)));
    assert!(
        allowed
            .join(fix.join(".envrc").to_string_lossy().replace('/', "_"))
            .exists()
    );
    let ran = start(&fix, &shows);
    assert_eq!(ran.stdout, "tool one gone\n", "{ran:?}");

    // What sets a worktree up has the environment, and can change it.
    let setup = write_program(
        &sandbox.programs().join("setup"),
        "#!/bin/sh\necho set up with ${TOOL-none}\n",
    );
    let script = setup.to_str().expect("a path that is text");
    let mut after_setup = vec!["after-setup", script];
    after_setup.extend(&shows[1..]);
    let ran = start(&app, &after_setup);
    assert_eq!(ran.stdout, "set up with one\ntool one gone\n", "{ran:?}");
    assert_eq!(ran.stderr.matches("loading the environment").count(), 1);

    // One that fails is said, and changes nothing.
    std::fs::write(app.join(".envrc"), "broken").expect("write");
    let ran = start(&app, &shows);
    assert_eq!(
        (ran.stdout.as_str(), ran.code),
        ("tool none still there\n", Some(0))
    );
    assert!(ran.stderr.contains("direnv: it is broken"), "{ran:?}");
    assert!(ran.stderr.contains("Going on without it."), "{ran:?}");

    // Nothing to load, and what could not be started.
    let ran = start(&root.join("plain"), &shows);
    assert_eq!(
        (ran.stdout.as_str(), ran.stderr.as_str()),
        ("tool none still there\n", "")
    );
    let ran = start(
        &root,
        &["with-environment", "--", "gypaete-no-such-program"],
    );
    assert_eq!(ran.code, Some(127));
    assert_eq!(start(&root, &["with-environment", "sh"]).code, Some(2));
}

/// Stands for `direnv` in the project `$PROJECT`, whose environment is what
/// its file `tools` says. A file is allowed when `$ALLOWED` holds what is in
/// it. A project that is broken has the environment before, with an error, as
/// nix-direnv does.
const FAKE_WATCHING_DIRENV: &str = r#"#!/bin/sh
allowed=1
cmp -s "$PROJECT/.envrc" "$ALLOWED" && allowed=0
case $1 in
status) echo "{\"state\":{\"foundRC\":{\"allowed\":$allowed}}}" ;;
show_dump)
    [ "$2" = dump ] || exit 1
    echo "[{\"path\":\"$PROJECT/.envrc\"},{\"path\":\"$PROJECT/tools\"},"
    echo "{\"path\":\"$PROJECT/.direnv/made\"}]"
    ;;
export)
    [ $allowed = 0 ] || { echo '{"DIRENV_WATCHES":"dump"}'; echo 'error: blocked' >&2; exit 1; }
    fell_back=null
    if [ "$(cat "$PROJECT/tools")" = broken ]; then
        fell_back='"1"'
        echo 'nix-direnv: looking' >&2
        echo 'error: it is broken' >&2
    else
        cp "$PROJECT/tools" "$PROJECT/made"
    fi
    echo "{\"TOOL\":\"$(cat "$PROJECT/made")\",\"DIRENV_WATCHES\":\"dump\","
    echo "\"NIX_DIRENV_DID_FALLBACK\":$fell_back}"
    ;;
esac
"#;

#[test]
fn the_environment_of_an_agent_that_runs_follows_its_project() {
    let sandbox = Sandbox::new();
    write_program(&sandbox.programs().join("direnv"), FAKE_WATCHING_DIRENV);
    let app = sandbox.programs().join("app");
    std::fs::create_dir_all(&app).expect("create a directory");
    let write = |name: &str, content: &str| {
        std::fs::write(app.join(name), content).expect("write");
    };
    let path = std::env::join_paths(std::iter::once(sandbox.programs()).chain(
        std::env::split_paths(&std::env::var_os("PATH").expect("a PATH")),
    ))
    .expect("a PATH");
    let with_environment = |command: &mut Command| {
        command
            .current_dir("/")
            .env("PATH", &path)
            .env("PROJECT", &app)
            .env("ALLOWED", app.join("allowed"))
            .env("CLAUDE_ENV_FILE", app.join("preamble"))
            .env_remove("DIRENV_DIFF")
            .env_remove("DIRENV_WATCHES")
            .env_remove("GYPAETE_REPOSITORY")
            .env_remove("GYPAETE_WORKTREE")
            .env("TOOL", "first");
    };
    // What the agent does when something happens, and what it is answered.
    let tell = |event: &str| -> serde_json::Value {
        let script = app.join("environment.sh");
        let mut hook = sandbox.command(&["keep-environment", "claude"]);
        hook.args([&app, &script]);
        with_environment(&mut hook);
        let mut hook = hook
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the hook runs");
        let payload = serde_json::json!({
            "hook_event_name": event,
            "file_path": app.join("tools"),
        });
        let mut stdin = hook.stdin.take().expect("its input");
        std::io::Write::write_all(&mut stdin, payload.to_string().as_bytes()).expect("told");
        drop(stdin);
        let ran = hook.wait_with_output().expect("the hook ends");
        assert!(ran.status.success());
        serde_json::from_slice(&ran.stdout).expect("an answer")
    };
    // What a command of the agent has, and what it is told.
    let command = || {
        let mut shell = Command::new("sh");
        shell.args(["-c", ". \"$CLAUDE_ENV_FILE\"; echo \"$TOOL\""]);
        with_environment(&mut shell);
        let ran = Run::from(shell.output().expect("sh runs"));
        (ran.stdout.trim_end().to_owned(), ran.stderr)
    };
    let watched = |answer: &serde_json::Value| {
        let files = answer["hookSpecificOutput"]["watchPaths"].as_array();
        let files = files.expect("files to watch").iter();
        files
            .map(|file| {
                let file = Path::new(file.as_str().expect("a path"));
                let name = file.strip_prefix(&app).expect("a file of the project");
                name.display().to_string()
            })
            .collect::<Vec<_>>()
    };

    // A project that describes nothing yet can come to.
    let answer = tell("SessionStart");
    assert_eq!(watched(&answer), [".envrc", "flake.nix", "flake.lock"]);
    assert_eq!(command(), ("first".to_owned(), String::new()));

    // What the user did not allow is not run, and they are told.
    write(".envrc", "use tools");
    write("tools", "second");
    assert_eq!(watched(&tell("CwdChanged")), [".envrc", "tools"]);
    let answer = tell("FileChanged");
    let words = answer["systemMessage"].as_str().expect("it is said");
    assert!(words.contains("direnv allow"), "{words}");
    let (tool, said) = command();
    assert_eq!(tool, "first");
    assert!(said.contains("It is for the user to allow"), "{said}");

    // Once it is, the next command has it, and says so once.
    write("allowed", "use tools");
    let answer = tell("FileChanged");
    assert_eq!(watched(&answer), [".envrc", "tools"]);
    assert_eq!(answer.get("systemMessage"), None);
    let (tool, said) = command();
    assert_eq!(tool, "second");
    assert!(said.starts_with("[gypaete: ") && said.contains("the new one"));
    assert_eq!(command(), ("second".to_owned(), String::new()));

    // What makes no difference is not told.
    tell("FileChanged");
    assert_eq!(command(), ("second".to_owned(), String::new()));

    // One that is broken keeps the one before, and the reason is told.
    write("tools", "broken");
    let answer = tell("FileChanged");
    let words = answer["systemMessage"].as_str().expect("it is said");
    assert!(words.ends_with("error: it is broken"), "{words}");
    let (tool, said) = command();
    assert_eq!(tool, "second");
    assert!(said.contains("commands have the one before"), "{said}");

    // Going elsewhere changes nothing: it is that of the project.
    std::fs::remove_file(app.join("preamble")).expect("forgotten by the agent");
    assert_eq!(watched(&tell("CwdChanged")), [".envrc", "tools"]);
    assert_eq!(command(), ("second".to_owned(), String::new()));
}

#[test]
fn an_agent_asks_and_a_daemon_that_is_killed_loses_nothing() {
    let sandbox = Sandbox::new();
    let agent = sandbox.fake_agent();
    let app = sandbox.repository("app");
    assert_eq!(sandbox.run_in(&app, &["repo", "add"]).code, Some(0));
    let new = ["new", "-d", "-r", "app", "-w", "fix", "--", &agent];
    assert_eq!(sandbox.run(&new).code, Some(0));
    let gypaete = |session: Option<&str>, args: &[&str], input: &str| {
        let mut command = sandbox.command(args);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        command.stderr(Stdio::piped()).env_remove(SESSION_VARIABLE);
        if let Some(session) = session {
            command.env(SESSION_VARIABLE, session);
        }
        let mut child = command.spawn().expect("gypaete runs");
        let mut stdin = child.stdin.take().expect("it is piped");
        // One that refuses before it reads hangs up.
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        Run::from(child.wait_with_output().expect("it ends"))
    };

    let help = gypaete(None, &["ask", "--help"], "");
    assert_eq!(help.code, Some(0), "{help:?}");
    assert!(help.stdout.contains("* Yes, only when"), "{help:?}");
    let document = app.join("0043.md");
    std::fs::write(&document, "# One panel\n").expect("write");
    let read = document.to_str().expect("a path that is text");
    let ask = ["ask", "--read", read, "Accept ADR-0043"];
    let asked = "What it changes.\n\n?\n* Yes\n- No\n";
    assert_eq!(gypaete(None, &ask, asked).code, Some(1));
    let refused = gypaete(Some("1"), &ask, "Do you agree?");
    assert!(refused.stderr.contains("starts with ?"), "{refused:?}");
    let said = gypaete(Some("1"), &ask, asked);
    assert_eq!(said.code, Some(0), "{said:?}");
    assert!(said.stdout.contains("ask --answered 1 "), "{said:?}");
    assert!(said.stdout.contains("comes to you as a message"));
    let point = ["follow", "Try the icon"];
    assert_eq!(gypaete(Some("1"), &point, "").code, Some(0));

    // Whoever was answered can count on it.
    sandbox.kill_daemon();
    assert_eq!(sandbox.run(&["list"]).code, Some(0));
    let (client, _events) = sandbox.client();
    let list = client.list_questions().expect("list");
    let [question] = &list.questions[..] else {
        panic!("one is asked: {list:?}");
    };
    assert_eq!(question.title, "Accept ADR-0043");
    assert_eq!(question.context, "What it changes.");
    assert_eq!(
        (&*question.worktree, &*question.document),
        ("fix", "0043.md")
    );
    // As it was then.
    std::fs::remove_file(&document).expect("remove it");
    let kept = client.read_document(question.id).expect("it is kept");
    assert_eq!(kept.text, "# One panel");
    assert_eq!(list.follow_ups[0].text, "Try the icon");
    assert_eq!(list.follow_ups[0].worktree, "fix");

    let answered = ["ask", "--answered", "1", "Yes, for now"];
    assert_eq!(gypaete(Some("1"), &answered, "").code, Some(0));
    assert_eq!(gypaete(Some("1"), &answered, "").code, Some(1));
    let list = client.list_questions().expect("list");
    let step = QuestionStep::InTerminal("Yes, for now".to_owned());
    assert_eq!(list.questions[0].step, step);
}

#[test]
fn what_the_owner_has_to_decide_is_said_in_a_topic() {
    let sandbox = Sandbox::new();
    let app = sandbox.repository("app");
    let topic = |words: &[&str]| sandbox.run_in(&app, &[&["topic"][..], words].concat());
    let made = topic(&["new", "Phone", "--goal", "Answer from a phone."]);
    assert_eq!(made.code, Some(0), "{made:?}");
    std::fs::create_dir_all(app.join("docs")).expect("create a directory");
    std::fs::write(app.join("docs/study.md"), "# Study\n").expect("write a file");
    let phone = Run::ok("phone: idea\n", "");
    let first = [
        "decide",
        "phone",
        "Which first?",
        "--read",
        "docs/study.md",
        "--recommended",
        "Android",
    ];
    assert_eq!(topic(&first), phone);
    assert_eq!(topic(&["decide", "phone", "Now", "or", "later?"]), phone);
    let shown = topic(&["show", "phone"]).stdout;
    assert_eq!(
        shown,
        ".gypaete/topics/phone.md\nto decide, 1: Which first?\nto decide, 2: Now or later?\n\n\
         # Phone\n\n- Stage: idea\n- Decide: [Which first?](../../docs/study.md)\n  \
         Recommended: Android\n- Decide: Now or later?\n\nAnswer from a phone.\n"
    );
    assert_eq!(topic(&["check"]).code, Some(0));
    let outside = topic(&["decide", "phone", "This?", "--read", "/etc/hostname"]);
    assert_eq!(outside.code, Some(1), "{outside:?}");

    std::fs::remove_file(app.join("docs/study.md")).expect("it was there");
    let checked = topic(&["check"]);
    assert_eq!(checked.code, Some(1));
    assert_eq!(
        checked.stdout,
        ".gypaete/topics/phone.md: line 4: the document of this decision, docs/study.md, is not \
         there\n"
    );
    let several = topic(&["decide", "phone", "--undo"]);
    assert!(several.stderr.contains("2 decisions"), "{several:?}");
    assert_eq!(topic(&["decide", "phone", "--undo", "1"]), phone);
    assert_eq!(topic(&["decide", "phone", "--undo"]), phone);
    assert_eq!(topic(&["check"]).code, Some(0));
    assert_eq!(topic(&["decide", "phone", "--undo"]).code, Some(1));

    // What the owner will not see is said.
    for number in 1..=20 {
        assert_eq!(topic(&["decide", "phone", &format!("{number}?")]), phone);
    }
    let many = topic(&["decide", "phone", "21?"]);
    assert!(
        many.stderr
            .contains("has 21 decisions, and the first 20 are shown"),
        "{many:?}"
    );
    git(&app, &["add", "--all"]);
    git(&app, &["commit", "--quiet", "--message", "topics"]);
    let other = app.with_file_name("other");
    let path = other.to_string_lossy().into_owned();
    git(&app, &["worktree", "add", "--quiet", "--detach", &path]);
    let decide = ["topic", "decide", "phone", "1?"];
    let detached = sandbox.run_in(&other, &decide);
    assert!(
        detached.stderr.contains("no branch is checked out here"),
        "{detached:?}"
    );
    git(&other, &["checkout", "--quiet", "-b", "other"]);
    let untied = sandbox.run_in(&other, &decide);
    assert!(untied.stderr.contains("is not tied to phone"), "{untied:?}");
}
