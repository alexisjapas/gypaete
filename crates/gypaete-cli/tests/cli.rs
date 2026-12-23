//! The `gypaete` program as it is installed: a daemon and hosts that are
//! processes of their own, started by the commands a user types.

use std::cell::Cell;
use std::fs::File;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use gypaete_client::{Client, ClientEvent, RemoteEvent, RemoteTerminal, SessionId};
use gypaete_proto::local::{RUNTIME_DIR_VARIABLE, RuntimeDir};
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

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(GYPAETE);
        command
            .args(args)
            .env(RUNTIME_DIR_VARIABLE, self.0.path())
            .env_remove("GYPAETE_BIN")
            .env_remove("GYPAETE_LOG");
        command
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
        let (sender, events) = mpsc::channel();
        let config = TerminalConfig {
            command: pty::Command {
                env: vec![(RUNTIME_DIR_VARIABLE.into(), self.0.path().into())],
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

    fn client(&self) -> (Client, Receiver<ClientEvent>) {
        let (sender, events) = mpsc::channel();
        let client = Client::connect(&self.0.daemon_socket(), "test client", move |event| {
            let _ = sender.send(event);
        })
        .expect("connect to the daemon");
        (client, events)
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
        let killed = Command::new("sh")
            .args(["-c", &format!("kill -KILL {pid}")])
            .status()
            .expect("sh runs");
        assert!(killed.success(), "the daemon could not be killed");
        // Its lock goes with it: waiting for the lock is waiting for it.
        let lock = File::open(self.0.daemon_lock()).expect("the lock file");
        lock.lock().expect("lock");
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
    }
}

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
ID  STATE     NAME  COMMAND       DIRECTORY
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
    assert_eq!(
        run,
        Run::ok(&format!("gypaete {}\n", env!("CARGO_PKG_VERSION")), "")
    );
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
    assert_eq!(events.recv_timeout(PATIENCE), Ok(ClientEvent::Disconnected));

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
