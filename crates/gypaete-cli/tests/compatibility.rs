//! Two versions of Gypaete that meet, as they do on devices that are not
//! updated at the same moment: the programs of an earlier one against those
//! of this checkout, each on either side. `scripts/compatibility` builds
//! the earlier ones and names their directory in [`PREVIOUS`].
//!
//! Without it the programs of the checkout meet themselves, in every run of
//! the tests: what is asked here then stays something that works at all.
//! Two links are left out of that, which has tests of its own.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use gypaete_client::{Client, ClientError, RuntimeDir};
use gypaete_term::{GridSize, Snapshot, Terminal, TerminalConfig, TerminalEvent, pty};

/// Names the directory of the programs of the earlier version.
const PREVIOUS: &str = "GYPAETE_COMPATIBILITY_PREVIOUS";

/// Names the directory of the schemas of the protocols of that version.
const PREVIOUS_SCHEMAS: &str = "GYPAETE_COMPATIBILITY_PREVIOUS_SCHEMAS";

/// The schema that has the requests of this checkout.
const SCHEMA: &str = include_str!("../../gypaete-proto/proto/client.proto");

const PATIENCE: Duration = Duration::from_secs(20);

/// The programs of one version.
#[derive(Clone, Debug)]
struct Programs {
    directory: PathBuf,
    /// How its `gypaete` names itself.
    version: String,
    /// The schema that has the requests it knows.
    schema: String,
}

impl Programs {
    fn in_directory(directory: PathBuf, schema: String) -> Self {
        let output = Command::new(directory.join("gypaete"))
            .arg("--version")
            .output()
            .unwrap_or_else(|error| panic!("no gypaete in {}: {error}", directory.display()));
        let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Self {
            directory,
            version,
            schema,
        }
    }

    fn these() -> Self {
        let gypaete = Path::new(env!("CARGO_BIN_EXE_gypaete"));
        Self::in_directory(
            gypaete.parent().expect("a directory").to_owned(),
            SCHEMA.to_owned(),
        )
    }

    fn previous() -> Option<Self> {
        let directory = std::env::var_os(PREVIOUS)?;
        let schemas = std::env::var_os(PREVIOUS_SCHEMAS)
            .unwrap_or_else(|| panic!("{PREVIOUS_SCHEMAS} goes with {PREVIOUS}"));
        let schema = Path::new(&schemas).join("client.proto");
        let schema = fs::read_to_string(&schema)
            .unwrap_or_else(|error| panic!("{}: {error}", schema.display()));
        Some(Self::in_directory(directory.into(), schema))
    }
}

/// Has `meet` run with each version on either side.
fn both_ways(meet: impl Fn(&Programs, &Programs)) {
    let these = Programs::these();
    let Some(previous) = Programs::previous() else {
        println!("{PREVIOUS} is not set: {} meets itself", these.version);
        return meet(&these, &these);
    };
    for (one, other) in [(&these, &previous), (&previous, &these)] {
        println!("{} meets {}", one.version, other.version);
        meet(one, other);
    }
}

/// A computer with directories of its own, on which the programs of either
/// version run. All that runs there ends with it.
struct Computer {
    root: PathBuf,
}

/// What one command said, and whether it succeeded.
#[derive(Debug)]
struct Said {
    out: String,
    err: String,
    ok: bool,
}

impl Computer {
    fn new() -> Self {
        static NEXT: AtomicU16 = AtomicU16::new(0);
        // Short: the path of a socket is limited to about a hundred bytes.
        let root = std::env::temp_dir().join(format!(
            "gyp-v-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let computer = Self { root };
        for directory in ["run", "data", "home", "config"] {
            let directory = computer.root.join(directory);
            fs::create_dir_all(&directory).expect("create its directories");
            fs::set_permissions(&directory, Permissions::from_mode(0o700)).expect("for the user");
        }
        computer
    }

    /// The port its link listens on, from the list of its computers.
    fn link_port(&self) -> u16 {
        let book = fs::read(self.root.join("data/computers.json")).expect("its list");
        let book: serde_json::Value = serde_json::from_slice(&book).expect("a list");
        book["port"]
            .as_u64()
            .and_then(|port| port.try_into().ok())
            .expect("a port")
    }

    fn runtime(&self) -> RuntimeDir {
        RuntimeDir::new(self.root.join("run"))
    }

    /// Everything its programs have in their environment: nothing of the
    /// user who runs the tests, whose sessions must not be reached.
    fn env(&self, programs: &Programs) -> Vec<(OsString, OsString)> {
        let at = |name: &str| self.root.join(name).into_os_string();
        vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("GYPAETE_RUNTIME_DIR".into(), at("run")),
            ("GYPAETE_DATA_DIR".into(), at("data")),
            (
                "GYPAETE_BIN".into(),
                programs.directory.join("gypaete").into(),
            ),
            ("HOME".into(), at("home")),
            ("XDG_CONFIG_HOME".into(), at("config")),
            ("XDG_RUNTIME_DIR".into(), at("run")),
            ("SHELL".into(), "/bin/sh".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            (
                "GIT_CEILING_DIRECTORIES".into(),
                std::env::temp_dir().into(),
            ),
        ]
    }

    fn command(&self, programs: &Programs, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(programs.directory.join(program));
        command
            .args(args)
            .env_clear()
            .envs(self.env(programs))
            .current_dir(self.root.join("home"))
            .stdin(Stdio::null());
        command
    }

    /// Runs `gypaete` of these programs, whatever it answers.
    fn says(&self, programs: &Programs, args: &[&str]) -> Said {
        self.told(programs, None, args, "")
    }

    /// Whether `gypaete` of these programs has this command.
    fn has(&self, programs: &Programs, command: &str) -> bool {
        let help = self.run(programs, &["--help"]);
        help.lines()
            .any(|line| line.split_whitespace().take(2).any(|word| word == command))
    }

    /// Runs `gypaete` of these programs as the agent of a session would,
    /// with `input` on its standard input.
    fn told(&self, programs: &Programs, session: Option<&str>, args: &[&str], input: &str) -> Said {
        let mut command = self.command(programs, "gypaete", args);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        if let Some(session) = session {
            command.env("GYPAETE_SESSION", session);
        }
        let mut child = command.spawn().expect("gypaete runs");
        // One that reads nothing can have ended already.
        let _ = child
            .stdin
            .take()
            .expect("a pipe")
            .write_all(input.as_bytes());
        let output = child.wait_with_output().expect("it ends");
        Said {
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
            ok: output.status.success(),
        }
    }

    /// Runs `gypaete` of these programs, which has to succeed, and returns
    /// what it printed.
    #[track_caller]
    fn run(&self, programs: &Programs, args: &[&str]) -> String {
        let said = self.says(programs, args);
        assert!(said.ok, "{} {args:?}: {said:?}", programs.version);
        said.out
    }

    /// Runs `gypaete` of these programs, and expects `words` in what it
    /// prints.
    #[track_caller]
    fn expect(&self, programs: &Programs, args: &[&str], words: &[&str]) {
        let out = self.run(programs, args);
        for word in words {
            let version = &programs.version;
            assert!(
                out.contains(word),
                "{version} {args:?}: no {word:?} in:\n{out}"
            );
        }
    }

    /// Shows a session in a terminal, with `gypaete attach` of these
    /// programs.
    fn attach(&self, programs: &Programs, session: &str) -> Shown {
        let (sender, events) = mpsc::channel();
        let mut env = self.env(programs);
        env.push(("TERM".into(), "xterm-256color".into()));
        let config = TerminalConfig {
            command: pty::Command {
                env,
                ..pty::Command::new(programs.directory.join("gypaete")).args(["attach", session])
            },
            size: GridSize::new(80, 24),
            ..TerminalConfig::default()
        };
        let terminal = Terminal::spawn(config, move |event| {
            let _ = sender.send(event);
        })
        .expect("the terminal starts");
        Shown {
            terminal,
            events,
            version: programs.version.clone(),
        }
    }

    /// A client of the library of this checkout, as the window is one.
    fn client(&self) -> Client {
        Client::connect(
            &self.runtime().daemon_socket(),
            "compatibility test",
            |_| {},
        )
        .expect("connect to the daemon")
    }

    /// Makes a repository with one commit on `main` and returns its path.
    fn repository(&self, name: &str) -> String {
        let path = self.root.join("home").join(name);
        fs::create_dir_all(&path).expect("create the repository");
        fs::write(path.join("README.md"), "# Tools\n\nWhat it is.\n").expect("write a file");
        for args in [
            &["init", "--quiet", "--initial-branch", "main"][..],
            &["add", "."],
            &["commit", "--quiet", "--message", "first"],
        ] {
            let status = Command::new("git")
                .arg("-C")
                .arg(&path)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?}");
        }
        path.to_str().expect("a path that is text").to_owned()
    }

    /// Starts the daemon of `programs`, and checks that it is theirs.
    fn start_daemon(&self, programs: &Programs) {
        self.run(programs, &["daemon", "restart"]);
        assert_eq!(self.client().daemon(), programs.version);
    }

    /// Ends every session and the daemon, as "stop everything" does.
    fn stop_everything(&self) {
        self.client().quit().expect("everything stops");
        self.wait_for_no_daemon();
    }

    /// The lock of a daemon goes with it.
    fn wait_for_no_daemon(&self) {
        if let Ok(lock) = fs::File::open(self.runtime().daemon_lock()) {
            lock.lock().expect("lock");
        }
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let these = Programs::these();
        let _ = self
            .command(&these, "gypaete-link", &["stop"])
            .stderr(Stdio::null())
            .status();
        // Also what runs under no daemon any more: the next one finds it.
        let _ = self.says(&these, &["list"]);
        let socket = self.runtime().daemon_socket();
        if let Ok(client) = Client::connect(&socket, "compatibility test", |_| {}) {
            for session in client.list_sessions().unwrap_or_default() {
                let _ = client.close_session(&session.id);
            }
            let _ = client.stop_daemon();
            self.wait_for_no_daemon();
        }
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

/// A terminal in which a `gypaete attach` runs.
struct Shown {
    terminal: Terminal,
    events: Receiver<TerminalEvent>,
    version: String,
}

impl Shown {
    fn text(&self) -> String {
        let mut screen = Snapshot::default();
        self.terminal.snapshot(&mut screen);
        screen.text()
    }

    #[track_caller]
    fn wait_for(&self, words: &str) {
        let until = Instant::now() + PATIENCE;
        while !self.text().contains(words) {
            let left = until.saturating_duration_since(Instant::now());
            assert!(
                self.events.recv_timeout(left).is_ok() || self.text().contains(words),
                "{} attach never showed {words:?}, but:\n{}",
                self.version,
                self.text()
            );
        }
    }

    fn types(&self, text: &str) {
        self.terminal.send_input(text.as_bytes().to_vec());
    }

    fn detaches(&self) {
        self.types("\x1c");
        self.wait_for("[detached from session");
    }
}

/// What the window asks of a daemon to show what it has, by the names of the
/// schema. Those the daemon does not know are returned; nothing else may go
/// wrong.
fn asked_as_the_window_does(client: &Client) -> BTreeSet<&'static str> {
    let mut unknown = BTreeSet::new();
    let mut ask = |what: &'static str, answer: Result<(), ClientError>| {
        assert!(has_request(SCHEMA, what), "{what} is not in the schema");
        match answer {
            Ok(()) => {}
            Err(error) if error.is_unsupported() => {
                unknown.insert(what);
            }
            Err(error) => panic!("{what}, of {}: {error}", client.daemon()),
        }
    };
    ask("subscribe", client.subscribe());
    ask("list_sessions", client.list_sessions().map(drop));
    ask("list_repositories", client.list_repositories().map(drop));
    ask("list_worktrees", client.list_worktrees("").map(drop));
    ask("questions", client.list_questions().map(drop));
    ask("list_agents", client.list_agents("").map(drop));
    ask("list_usage", client.list_usage().map(drop));
    ask("read_overview", client.read_overview("tools").map(drop));
    ask(
        "list_changes",
        client.list_changes("tools", "fix").map(drop),
    );
    ask(
        "compare_worktree",
        client.compare_worktree("tools", "fix").map(drop),
    );
    ask("next_activity", client.next_activity(0));
    ask(
        "propose_worktree",
        client.propose_worktree("tools").map(drop),
    );
    ask("set_review", client.set_review("tools", false));
    // The connection is still good after all that.
    client.list_sessions().expect("it still answers");
    unknown
}

/// Whether this schema has a request of that name, whatever its number.
fn has_request(schema: &str, name: &str) -> bool {
    let requests = schema.split("\nmessage ClientMessage {").nth(1);
    let requests = requests.and_then(|rest| rest.split("\n}").next());
    let requests = requests.expect("the messages of a client");
    requests.lines().any(|line| {
        let mut words = line.split_whitespace().skip(1);
        words.next() == Some(name) && words.next() == Some("=")
    })
}

/// The requests a daemon refused though the schema of its own version has
/// them. It is too old for the others, which is allowed.
fn refused_though_known<'a>(refused: &BTreeSet<&'a str>, schema: &str) -> Vec<&'a str> {
    let refused = refused.iter().copied();
    refused.filter(|name| has_request(schema, name)).collect()
}

/// `list_usage` was once moved to another number, with its own one reserved,
/// and nothing here failed.
#[test]
fn a_request_that_changed_its_number_is_an_incompatibility() {
    // The reply of the same name is not the request.
    let schema = |request: &str| {
        format!(
            "\nmessage ClientMessage {{\n  oneof body {{\n    {request}\n  }}\n}}\n\
             message ServerMessage {{\n  Usage list_usage = 91;\n}}\n"
        )
    };
    let refused = BTreeSet::from(["list_usage"]);
    let known = schema("ListUsage list_usage = 91;");
    assert_eq!(refused_though_known(&refused, &known), ["list_usage"]);
    // One that never had it is only too old.
    let without = schema("ListAgents list_agents = 30;");
    assert!(refused_though_known(&refused, &without).is_empty());
}

#[test]
fn a_client_and_a_daemon_of_two_versions_work_together() {
    both_ways(|client, daemon| {
        let computer = Computer::new();
        computer.start_daemon(daemon);

        // Repositories, worktrees and sessions.
        let path = computer.repository("tools");
        computer.expect(client, &["repo", "add", &path], &["tools"]);
        computer.expect(client, &["repo", "list"], &["tools"]);
        let script = "echo hello-$((40 + 2)); cat";
        let new = ["new", "-d", "-n", "one", "--", "sh", "-c", script];
        assert_eq!(computer.run(client, &new), "1\n");
        let new = ["new", "-d", "-r", "tools", "-w", "fix", "--", "cat"];
        assert_eq!(computer.run(client, &new), "2\n");
        computer.expect(client, &["list"], &["1   running  one", "2   running"]);
        computer.expect(client, &["worktree", "list"], &["fix"]);
        // What is new in the later one may be refused by the earlier one, in
        // words that say why. What both have has to work.
        let project = ["project", "tools"];
        match (
            computer.has(client, "project"),
            computer.has(daemon, "project"),
        ) {
            (true, true) => computer.expect(client, &project, &["fix", "first"]),
            (true, false) => {
                let refused = computer.says(client, &project);
                assert!(!refused.ok && refused.err.contains("older"), "{refused:?}");
                println!("  {} does not know `gypaete project`", daemon.version);
            }
            (false, _) => {}
        }

        // A terminal, both ways.
        let shown = computer.attach(client, "1");
        shown.wait_for("hello-42");
        shown.types("typed\r");
        shown.wait_for("typed\ntyped");
        shown.detaches();

        // What an agent reports and asks. Its hook is the program of the
        // daemon that started it, which can have been replaced since.
        let said = r#"{"hook_event_name":"UserPromptSubmit","prompt":"Run the tests."}"#;
        let agent = computer.root.join("claude");
        fs::write(&agent, "#!/bin/sh\nexec cat\n").expect("write a stand-in for it");
        fs::set_permissions(&agent, Permissions::from_mode(0o755)).expect("a program");
        let new = ["new", "-d", "--", agent.to_str().expect("text")];
        assert_eq!(computer.run(client, &new), "3\n");
        let hook = computer.told(client, Some("3"), &["hook", "claude"], said);
        assert!(hook.ok && hook.err.is_empty(), "{hook:?}");
        computer.expect(client, &["list"], &["3   working"]);
        let asks = "There are two.\n\n? Which one?\n* One\n- Two\n";
        let asked = computer.told(client, Some("2"), &["ask", "Which name"], asks);
        assert!(asked.ok, "{asked:?}");
        let questions = computer.client().list_questions().expect("they are listed");
        assert_eq!(questions.questions[0].title, "Which name");
        assert_eq!(questions.questions[0].worktree, "fix");

        let unknown = asked_as_the_window_does(&computer.client());
        println!("  {} does not know: {unknown:?}", daemon.version);
        let refused = refused_though_known(&unknown, &daemon.schema);
        assert!(refused.is_empty(), "{} refuses {refused:?}", daemon.version);

        // And all of it is taken away again.
        computer.run(client, &["close", "1", "2", "3"]);
        computer.expect(client, &["list"], &[]);
        assert!(
            computer
                .client()
                .list_sessions()
                .expect("a list")
                .is_empty()
        );
        computer.run(client, &["worktree", "remove", "-r", "tools", "fix"]);
        computer.run(client, &["repo", "remove", "tools"]);
        assert!(!computer.run(client, &["repo", "list"]).contains("tools"));
        computer.run(client, &["daemon", "stop"]);
    });
}

#[test]
fn a_session_of_one_version_is_kept_by_the_daemon_of_the_other() {
    both_ways(|host, daemon| {
        let computer = Computer::new();
        computer.start_daemon(host);
        let script = "echo hello-$((40 + 2)); cat";
        let new = ["new", "-d", "-n", "kept", "--", "sh", "-c", script];
        assert_eq!(computer.run(host, &new), "1\n");

        // The daemon is replaced by that of the other version, which finds
        // the session where it was.
        computer.start_daemon(daemon);
        computer.expect(daemon, &["list"], &["1   running  kept"]);
        let shown = computer.attach(daemon, "1");
        shown.wait_for("hello-42");
        shown.types("typed\r");
        shown.wait_for("typed\ntyped");
        shown.terminal.resize(GridSize::new(60, 10), (0, 0));
        shown.types("again\r");
        shown.wait_for("again\nagain");
        shown.detaches();

        // And replaced again by the one it was started by.
        computer.start_daemon(host);
        let shown = computer.attach(host, "1");
        shown.wait_for("again\nagain");
        shown.detaches();
        computer.start_daemon(daemon);
        computer.run(daemon, &["close", "1"]);
        assert!(!computer.run(daemon, &["list"]).contains("kept"));
    });
}

#[test]
fn what_one_version_keeps_is_read_by_the_other() {
    both_ways(|writes, reads| {
        let computer = Computer::new();
        computer.start_daemon(writes);
        let path = computer.repository("tools");
        computer.run(writes, &["repo", "add", &path]);
        let script = "echo hello-$((40 + 2)); cat";
        let new = [
            "new", "-d", "-n", "kept", "-r", "tools", "-w", "fix", "--", "sh", "-c", script,
        ];
        assert_eq!(computer.run(writes, &new), "1\n");
        let shown = computer.attach(writes, "1");
        shown.wait_for("hello-42");
        shown.detaches();
        let asks = "There are two.\n\n? Which one?\n* One\n- Two\n";
        let asked = computer.told(writes, Some("1"), &["ask", "Which name"], asks);
        assert!(asked.ok, "{asked:?}");
        let agents = computer.client().list_agents("").expect("its agents");
        let offered = [agents[0].name.clone()];
        let chosen = computer.client().set_agents(&offered, &offered[0]);
        chosen.expect("the agents are chosen");

        // Each reads it in its turn, and what the other one wrote besides.
        let check = |programs: &Programs, repositories: &[&str]| {
            computer.stop_everything();
            computer.start_daemon(programs);
            computer.expect(programs, &["repo", "list"], repositories);
            computer.expect(programs, &["worktree", "list"], &["fix"]);
            computer.expect(programs, &["list"], &["1   stopped  kept"]);
            let client = computer.client();
            let questions = client.list_questions().expect("its questions").questions;
            assert_eq!(questions[0].title, "Which name", "{}", programs.version);
            let agents = client.list_agents("").expect("its agents");
            for agent in agents {
                assert_eq!(agent.preferred, agent.name == offered[0], "{agent:?}");
                assert_eq!(agent.offered, agent.name == offered[0], "{agent:?}");
            }
        };
        check(reads, &["tools"]);
        let more = computer.repository("more");
        computer.run(reads, &["repo", "add", &more]);
        // A session that is stopped is started again, with what it showed.
        let shown = computer.attach(reads, "1");
        shown.wait_for("Press Enter to run again");
        assert!(shown.text().contains("hello-42"), "{}", shown.text());
        shown.detaches();
        check(writes, &["tools", "more"]);
        check(reads, &["tools", "more"]);
        computer.run(reads, &["close", "1"]);
    });
}

/// A link that runs on a computer, and what is typed to pair it.
struct Pairing {
    child: Child,
    said: BufReader<std::process::ChildStdout>,
}

impl Pairing {
    fn start(computer: &Computer, programs: &Programs, args: &[&str]) -> Self {
        let mut child = computer
            .command(programs, "gypaete", args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the pairing starts");
        let said = BufReader::new(child.stdout.take().expect("a pipe"));
        Self { child, said }
    }

    /// What it says after `words`, on the same line or on the next that is
    /// not empty.
    #[track_caller]
    fn after(&mut self, words: &str) -> String {
        let (mut found, mut line, mut all) = (false, String::new(), String::new());
        while self.said.read_line(&mut line).expect("it is read") > 0 {
            all.push_str(&line);
            if found && !line.trim().is_empty() {
                return line.trim().to_owned();
            }
            if let Some(at) = line.find(words) {
                let rest = line[at + words.len()..].trim();
                if !rest.is_empty() && rest != ":" {
                    return rest.to_owned();
                }
                found = true;
            }
            line.clear();
        }
        panic!("it ended without {words:?}:\n{all}");
    }

    fn says_yes(&mut self) {
        let stdin = self.child.stdin.as_mut().expect("a pipe");
        writeln!(stdin, "yes").expect("typed");
    }

    #[track_caller]
    fn ends_paired(mut self) {
        let mut rest = String::new();
        let _ = self.said.read_to_string(&mut rest);
        assert!(self.child.wait().expect("it ends").success(), "{rest}");
    }
}

/// Starts the link of `programs` on a computer, in the place of one that
/// runs there.
fn start_link(computer: &Computer, programs: &Programs) {
    let stopped = computer
        .command(programs, "gypaete-link", &["stop"])
        .stderr(Stdio::null())
        .status();
    assert!(stopped.expect("it runs").success());
    // A link of before 2026-12-31 that starts while the port of the one it
    // replaces is held accepts nobody: a fault since repaired, kept out of
    // what is compared here.
    let until = Instant::now() + PATIENCE;
    while let Err(error) = std::net::UdpSocket::bind(("127.0.0.1", computer.link_port())) {
        assert!(Instant::now() < until, "the port of the link: {error}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut link = computer
        .command(programs, "gypaete-link", &["run"])
        .stdout(Stdio::piped())
        .stderr(fs::File::create(computer.root.join("link.err")).expect("a log"))
        .spawn()
        .expect("the link starts");
    let mut ready = String::new();
    BufReader::new(link.stdout.take().expect("a pipe"))
        .read_line(&mut ready)
        .expect("it is read");
    std::thread::spawn(move || link.wait());
    let log = fs::read_to_string(computer.root.join("link.err")).unwrap_or_default();
    assert_eq!(ready.trim(), "ready", "{}: {log}", programs.version);
}

#[test]
fn two_links_of_two_versions_pair_and_reach_each_other() {
    let these = Programs::these();
    if Programs::previous().is_none() {
        println!("{PREVIOUS} is not set: the tests of gypaete-link pair two of these");
        return;
    }
    static NEXT_PORT: AtomicU16 = AtomicU16::new(0);
    let base = 48_000 + (std::process::id() % 1000) as u16 * 4;
    both_ways(|asked, joins| {
        let (here, there) = (Computer::new(), Computer::new());
        for (computer, programs) in [(&here, asked), (&there, joins)] {
            // Only the loopback interface: nothing is sent beyond this
            // computer, nor listens on another interface.
            let port = base + NEXT_PORT.fetch_add(1, Ordering::Relaxed);
            let book = computer.root.join("data/computers.json");
            let written = format!(
                r#"{{"accepting": true, "port": {port}, "bind": ["127.0.0.1"], "local_network": false, "computers": []}}"#
            );
            fs::write(&book, written).expect("write its list");
            fs::set_permissions(&book, Permissions::from_mode(0o600)).expect("for the user");
            start_link(computer, programs);
        }

        let mut one = Pairing::start(&here, asked, &["pair", "--name", "there"]);
        let line = one.after("gypaete pair with ");
        let mut other = Pairing::start(&there, joins, &["pair", "with", &line, "--name", "here"]);
        let code = one.after("Both screens show a code");
        assert_eq!(code, other.after("Both screens show a code"));
        one.says_yes();
        other.says_yes();
        one.ends_paired();
        other.ends_paired();

        // Each starts something on the other one, and lists it there.
        let reach = |from: &Computer, programs: &Programs, name: &str, session: &str| {
            let list = ["--computer", name, "list"];
            let new = ["--computer", name, "new", "-d", "-n", "far", "--", "cat"];
            assert_eq!(from.run(programs, &new), format!("{session}\n"));
            from.expect(programs, &list, &["running  far"]);
            from.expect(programs, &["computer", "list"], &[name]);
        };
        reach(&here, asked, "there", "1");
        reach(&there, joins, "here", "1");

        // This version says which one is behind, and what the other has.
        let (from, other) = if asked.version == these.version {
            (&here, joins)
        } else {
            (&there, asked)
        };
        let number = other.version.split(' ').nth(1).expect("a version");
        let listed = from.run(&these, &["computer", "list"]);
        println!("{listed}");
        assert!(listed.contains(number), "{listed}");

        // The list of the computers and the key are those of the other
        // version once a computer is updated, or goes back.
        start_link(&here, joins);
        start_link(&there, asked);
        reach(&here, joins, "there", "2");
        reach(&there, asked, "here", "2");
    });
}
