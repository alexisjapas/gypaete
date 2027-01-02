//! The window on the daemons of two computers: this one, and another that
//! the link pairs with it (ADR 0052). The other one is a second daemon in
//! the test process, where the link would give its socket, and the link a
//! stand-in that says what a link says when it is watched.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gypaete_client::{
    AnswerDecision, Anywhere, Ask, Client, CreateSession, DecisionChoice, InWorktree, Query,
    RuntimeDir, SessionId,
};
use gypaete_daemon::{Daemon, DaemonConfig, LeakTools};

use super::{Harness, git, repository};
use crate::menu::{Action, Runs};
use crate::places::{Place, Row};
use crate::workspace::{Workspace, session_to_create};

/// What the computer the tests pair with this one is called.
const DESKTOP: &str = "desktop";

/// The other computer: its daemon, a client of it, and the stand-in for
/// the link, to which what it says next is sent.
pub(super) struct Desktop {
    daemon: Option<Daemon>,
    pub(super) client: Client,
    runtime_dir: RuntimeDir,
    data_dir: std::path::PathBuf,
    link: mpsc::Sender<String>,
}

impl Desktop {
    /// Starts the daemon of the other computer, where the link gives its
    /// socket, and a link that says it is connected.
    fn start(harness: &Harness) -> Self {
        let desktop = Self::unheard(harness);
        desktop.say(true, 1, true);
        desktop
    }

    /// The same with a link that says nothing yet.
    fn unheard(harness: &Harness) -> Self {
        let here = harness.connector.runtime_dir.path().to_path_buf();
        let runtime_dir = RuntimeDir::new(here.join("computers").join(DESKTOP));
        std::fs::create_dir_all(runtime_dir.path()).expect("create its directory");
        let data_dir = here.join("desktop-data");
        let daemon = start_daemon(&runtime_dir, &data_dir);
        let client = Client::connect(&runtime_dir.daemon_socket(), "test", |_| {})
            .expect("connect to the other daemon");
        let link = serve_link(&here.join("link.sock"));
        Self {
            daemon: Some(daemon),
            client,
            runtime_dir,
            data_dir,
            link,
        }
    }

    /// Has the link say whether this computer is open, and how many
    /// connections it has to the other one.
    fn say(&self, accepting: bool, out: u64, nearby: bool) {
        let status = serde_json::json!({
            "accepting": accepting,
            "computers": [{
                "name": DESKTOP, "in": 0, "out": out, "paired": 1,
                "connected": out, "nearby": nearby,
            }],
        });
        self.link
            .send(status.to_string())
            .expect("the link is there");
    }

    /// The other computer answers again, as when it is turned on.
    fn start_again(&mut self) {
        self.daemon = Some(start_daemon(&self.runtime_dir, &self.data_dir));
        self.client = Client::connect(&self.runtime_dir.daemon_socket(), "test", |_| {})
            .expect("connect to the other daemon");
    }

    /// The other computer stops answering, as when it is turned off.
    pub(super) fn stop(&mut self) {
        if let Some(daemon) = self.daemon.take() {
            for session in self.client.list_sessions().unwrap_or_default() {
                let _ = self.client.close_session(&session.id);
            }
            drop(daemon);
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(self.runtime_dir.path());
    }
}

fn start_daemon(runtime_dir: &RuntimeDir, data_dir: &Path) -> Daemon {
    let connector = crate::workspace::Connector {
        runtime_dir: runtime_dir.clone(),
        voice_program: "gypaete-voice".into(),
        agents_path: None,
        daemon_program: None,
        starts_daemon: false,
        reopen: None,
    };
    Daemon::start(DaemonConfig {
        data_dir: data_dir.to_path_buf(),
        programs: None,
        leaks: LeakTools::default(),
        ..super::daemon_config(&connector)
    })
    .expect("the other daemon starts")
}

/// A stand-in for the link at `socket`: it takes the watch of one window
/// and writes it each line that is sent.
fn serve_link(socket: &Path) -> mpsc::Sender<String> {
    let listener = UnixListener::bind(socket).expect("listen where the link does");
    let (sender, lines) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut asked = String::new();
        let mut reader = BufReader::new(stream.try_clone().expect("the same stream"));
        if reader.read_line(&mut asked).is_err() {
            return;
        }
        assert!(asked.contains("\"watch\""), "{asked}");
        let mut stream = stream;
        for line in lines {
            if writeln!(stream, "{line}").is_err() {
                return;
            }
        }
    });
    sender
}

/// The commit a working tree is on.
fn head_of(directory: &Path) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("run git");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Whether git says yes.
fn git_succeeds(directory: &Path, args: &[&str]) -> bool {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("run git");
    status.success()
}

/// Whether `done` comes to be true before the patience of the tests ends.
fn wait_for(done: impl Fn() -> bool) -> bool {
    let until = std::time::Instant::now() + super::TIMEOUT;
    while std::time::Instant::now() < until {
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// A repository with one commit at `path`, or a clone of `from`.
fn make_repository(path: &Path, from: Option<&Path>) {
    match from {
        Some(from) => git(
            path.parent().expect("somewhere"),
            &[
                "clone",
                "--quiet",
                &from.to_string_lossy(),
                &path.to_string_lossy(),
            ],
        ),
        None => {
            std::fs::create_dir_all(path).expect("create the repository");
            git(path, &["init", "--quiet", "--initial-branch", "main"]);
            std::fs::write(path.join("README"), "one\n").expect("write a file");
            git(path, &["add", "README"]);
            git(path, &["commit", "--quiet", "--message", "first"]);
        }
    }
}

#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_other_computer_is_in_the_window() {
    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let place = harness.connector.runtime_dir.path().to_path_buf();
    let mine = place.join("app");
    make_repository(&mine, None);
    let here = Client::connect(
        &harness.connector.runtime_dir.daemon_socket(),
        "test",
        |_| {},
    )
    .expect("connect to the daemon");
    here.add_repository(&mine.to_string_lossy(), "")
        .expect("the repository is added");

    // The other computer has the same repository, and one of its own.
    let mut desktop = Desktop::start(&harness);
    let theirs = place.join("desktop-app");
    make_repository(&theirs, Some(&mine));
    desktop
        .client
        .add_repository(&theirs.to_string_lossy(), "app")
        .expect("the repository is added there");
    let lib = place.join("lib");
    make_repository(&lib, None);
    git(
        &lib,
        &["commit", "--quiet", "--amend", "--message", "other"],
    );
    desktop
        .client
        .add_repository(&lib.to_string_lossy(), "")
        .expect("the other repository is added there");

    // What the link says is followed, and the other computer is reached.
    harness.wait_for_window("the other computer is reached", |window| {
        window.answers("desktop/app") && window.others.same.contains_key("desktop/app")
    });
    harness.wait_for_window("the indicator says so", |window| {
        window
            .others
            .indicator()
            .is_some_and(|indicator| indicator.in_words() == "Open · 1 of 1 connected")
    });

    // A worktree there is under the repository of this computer, below
    // what this one has, and the repository it has alone is its own.
    let create = gypaete_client::CreateSession {
        worktree: Some(gypaete_client::InWorktree {
            repository: "app".to_owned(),
            branch: "fix".to_owned(),
            base: String::new(),
        }),
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    let started = desktop
        .client
        .create_session(create)
        .expect("it starts there");
    let started_here = crate::computers::Computer::paired(DESKTOP, 1).session(&started.id);
    harness.wait_for_window("its worktree is listed", |window| {
        window
            .worktrees
            .iter()
            .any(|worktree| worktree.repository == "desktop/app" && worktree.name == "fix")
    });
    let rows = harness.rows();
    let at = |row: &Row| rows.iter().position(|known| known == row);
    let app = at(&repository("app")).expect("the repository is shown once");
    assert!(at(&repository("desktop/app")).is_none(), "{rows:?}");
    let fix = rows.iter().position(
        |row| matches!(row, Row::Worktree(line) if line.place == Place::new("desktop/app", "fix")),
    );
    let fix = fix.expect("its worktree is shown");
    assert!(app < fix, "{rows:?}");
    assert!(at(&repository("desktop/lib")).is_some(), "{rows:?}");
    // Its main working tree is above it, though nothing runs there.
    assert!(
        rows.iter().any(|row| matches!(
            row,
            Row::Worktree(line) if line.place == Place::new("desktop/app", "")
        )),
        "{rows:?}"
    );
    harness.part("elsewhere:app");
    harness.picture("other_computer");

    // What waits there is in the panel.
    let ask = Ask {
        title: "Which name".to_owned(),
        context: "There are two.".to_owned(),
        queries: vec![Query {
            text: "Which one?".to_owned(),
            why: "They differ.".to_owned(),
            choices: vec!["One".to_owned(), "Two".to_owned()],
            recommended: Some(0),
        }],
        document: None,
        replaces: None,
    };
    let asked = desktop
        .client
        .ask(&started.id, ask)
        .expect("it is asked there");
    harness.wait_for_window("the question is in the panel", |window| {
        let mut questions = window.known_questions().questions.iter();
        questions.any(|question| {
            crate::computers::number_in(question.id) == asked
                && !gypaete_client::names::is_of_this_computer(question.id)
        })
    });

    // The page of the project has its worktrees and what waits there too,
    // and that of a repository only the other computer has is asked of it.
    harness.resize(1160., 720.);
    harness.click_on("name:app");
    harness.wait_for_window("the page is shown", |window| {
        window.project_shown() == Some("app") && window.project_told().is_some()
    });
    harness.picture("project_on_two_computers");
    harness.part("project-waiting");
    harness.part("project-place:desktop/app/fix");
    harness.click_on("name:desktop/lib");
    harness.wait_for_window("the page of the other is shown", |window| {
        window.project_shown() == Some("desktop/lib")
            && window.project_told().is_some_and(|told| told.commits == 1)
    });
    harness.press("escape");
    harness.wait_for_window("the terminal is back", |window| {
        window.project_shown().is_none() && window.place.is_loose()
    });
    // The page of all projects has one line for what both have, and one for
    // what only the other computer has, which is asked of it.
    harness.press("ctrl-shift-h");
    harness.wait_for_window("both are read", |window| {
        window.home_told() == ["app", "desktop/lib"]
    });
    harness.part("home-line:app");
    harness.part("home-line:desktop/lib");
    harness.picture("home-two-computers");
    harness.press("escape");
    harness.wait_for_window("it is closed", |window| !window.home_shown());
    harness.resize(900., 190.);

    // The arrow beside the "+" starts a worktree there.
    harness.act(|window, w, cx| {
        let action = Action::NewWorktree {
            repository: "desktop/app".to_owned(),
            runs: Runs::Terminal,
        };
        window.choose(action, w, cx);
    });
    let name = harness.agree_to_the_name();
    harness.wait_for_window("a session starts there", |window| {
        window.sessions.iter().any(|session| {
            session.repository == "desktop/app" && session.id.as_str() != started.id.as_str()
        })
    });
    let there = desktop.client.list_sessions().expect("its sessions");
    assert_eq!(there.len(), 2, "{there:?}");
    assert!(here.list_sessions().expect("those here").len() == 1);

    // It is merged on its own computer, into the main branch there.
    let worktrees = desktop.client.list_worktrees("app").expect("its worktrees");
    let made = worktrees.iter().find(|worktree| worktree.name == name);
    let made = Path::new(&made.expect("it is there").path).to_path_buf();
    std::fs::write(made.join("NEW"), "two\n").expect("write a file");
    git(&made, &["add", "NEW"]);
    git(&made, &["commit", "--quiet", "--message", "second"]);
    let head = head_of(&made);
    let (daemons, close) = harness.act_for(|window| {
        let inside = window
            .sessions
            .iter()
            .filter(|session| session.worktree == name);
        let close: Vec<_> = inside.map(|session| session.id.clone()).collect();
        (window.daemons(), close)
    });
    daemons
        .mark_ready("desktop/app", &made.to_string_lossy(), "", None)
        .expect("it is ready there");
    daemons
        .merge_worktree("desktop/app", &name, &head, &close, false)
        .expect("it is merged there");
    let merged =
        wait_for(|| git_succeeds(&theirs, &["merge-base", "--is-ancestor", &head, "main"]));
    assert!(merged, "the main branch there has it");
    assert!(
        !git_succeeds(&mine, &["cat-file", "-e", &head]),
        "nothing came here"
    );

    // Closing one of its tabs ends it there, after a question that says
    // where.
    harness.act(|window, w, cx| window.choose(Action::CloseSession(started_here.clone()), w, cx));
    let title = harness.act_for(Workspace::said_title);
    assert_eq!(title.as_deref(), Some("Close sh on desktop?"));
    harness.press("enter");
    harness.wait_for_window("it is gone", |window| {
        !window
            .sessions
            .iter()
            .any(|session| session.id == started_here)
    });
    let there = desktop.client.list_sessions().expect("its sessions");
    assert!(
        !there.iter().any(|session| session.id == started.id),
        "it ended there"
    );

    // Once it does not answer, what it has stays, as it was last known.
    desktop.stop();
    harness.wait_for_window("it does not answer", |window| {
        !window.answers("desktop/app")
    });
    let rows = harness.rows();
    assert!(
        rows.iter().any(|row| matches!(
            row,
            Row::Worktree(line) if line.place == Place::new("desktop/app", "fix")
        )),
        "{rows:?}"
    );
    harness.picture("other_computer_away");
    // So does what was read of a project that only it has.
    harness.resize(1160., 720.);
    harness.press("ctrl-shift-h");
    harness.wait_for_window("its project is there", |window| {
        window.home_shown() && window.home_told() == ["app", "desktop/lib"]
    });
    harness.part("home-line:desktop/lib");
    harness.picture("home-computer-away");
    harness.press("escape");
    harness.wait_for_window("it is closed", |window| !window.home_shown());
    harness.resize(900., 190.);
    desktop.say(false, 0, false);
    harness.wait_for_window("the indicator says it", |window| {
        window
            .others
            .indicator()
            .is_some_and(|indicator| indicator.in_words() == "Closed · 0 of 1 connected")
    });

    // It is tried again when the link hears it on the network.
    desktop.start_again();
    desktop.say(false, 0, true);
    harness.wait_for_window("it answers again", |window| {
        window.answers("desktop/app")
            && !window
                .sessions
                .iter()
                .any(|session| session.id == started_here)
    });
}

/// The icon leads to a session of another computer that does not answer
/// yet, and without an icon the window tells what happens there.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_session_of_another_computer_is_shown_once_it_answers_and_the_others_are_told_of() {
    use gypaete_client::{AgentEvent, AgentEventKind, WindowRequest};

    let mut harness = Harness::start("printf one; cat");
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let desktop = Desktop::unheard(&harness);
    let start = |name: &str| {
        let create = gypaete_client::CreateSession {
            name: name.to_owned(),
            ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
        };
        let started = desktop.client.create_session(create);
        started.expect("it starts there").id
    };
    let (shown, other) = (start("shown"), start("other"));
    let ask = |title: &str| {
        let ask = Ask {
            title: title.to_owned(),
            context: "There are two.".to_owned(),
            queries: vec![Query {
                text: "Which one?".to_owned(),
                choices: vec!["One".to_owned(), "Two".to_owned()],
                ..Query::default()
            }],
            document: None,
            replaces: None,
        };
        let asked = desktop.client.ask(&other, ask);
        asked.expect("it is asked there")
    };
    ask("Asked before");

    let named = crate::computers::Computer::paired(DESKTOP, 1).session(&shown);
    let show = WindowRequest::Show(Some(named.clone()));
    harness.act(|window, w, cx| window.asked(show, w, cx));
    assert_ne!(
        harness.act_for(|window| window.selected().cloned()),
        Some(named.clone())
    );
    desktop.say(true, 1, true);
    harness.wait_for_window("the session is shown", |window| {
        window.selected() == Some(&named)
    });

    // What was there when it first answered is no news.
    assert_eq!(harness.act_for(|window| window.notices.len()), 0);
    let report = |kind| {
        let socket = desktop.runtime_dir.daemon_socket();
        let event = AgentEvent::new(kind);
        gypaete_client::report(&socket, "test hook", &other, event, super::TIMEOUT)
            .expect("the daemon there takes it in");
    };
    report(AgentEventKind::TurnStarted);
    report(AgentEventKind::Blocked);
    harness.wait_for_window("the user is told of it", |window| window.notices.len() == 1);
    ask("Asked since");
    harness.wait_for_window("and of what is asked", |window| window.notices.len() == 2);
    let told = harness.act_for(|window| {
        let notices = window.notices.iter();
        notices
            .map(|notice| (notice.title.clone(), notice.body.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(told[0].0, "other on desktop is waiting for you");
    assert_eq!(
        told[1],
        (
            "other on desktop asks you".to_owned(),
            "Asked since".to_owned()
        )
    );
}

/// A real link, with directories of its own and a port of the loopback
/// interface: it uses nothing of the user, and sends nothing beyond this
/// computer. It is stopped when the test ends, and so is the daemon it
/// started for a computer that reached it.
struct RealLink {
    root: std::path::PathBuf,
    runtime: std::path::PathBuf,
    program: std::path::PathBuf,
    /// Waits for its process to end.
    running: Option<std::thread::JoinHandle<()>>,
}

impl RealLink {
    /// Its only relay is one of this computer where nothing listens: a test
    /// never contacts another one.
    fn start(root: &Path, runtime: &Path, port: u16) -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let data = root.join("data");
        for directory in [&data, &root.join("config"), &runtime.to_path_buf()] {
            std::fs::create_dir_all(directory).expect("create its directories");
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                .expect("for the user alone");
        }
        let book = data.join("computers.json");
        std::fs::write(
            &book,
            format!(
                r#"{{"accepting": true, "port": {port}, "bind": ["127.0.0.1"], "local_network": false,
                     "relays": ["http://127.0.0.1:9"], "computers": []}}"#
            ),
        )
        .expect("write its list");
        std::fs::set_permissions(&book, std::fs::Permissions::from_mode(0o600))
            .expect("for the user alone");
        // Beside the programs of the build, which are above the tests.
        let program = std::env::current_exe()
            .ok()
            .and_then(|test| {
                test.ancestors()
                    .map(|directory| directory.join("gypaete-link"))
                    .find(|program| program.is_file())
            })
            .expect("gypaete-link is built: `cargo test --workspace` builds it");
        let mut link = Self {
            root: root.to_path_buf(),
            runtime: runtime.to_path_buf(),
            program,
            running: None,
        };
        let mut running = link
            .command(&["run"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::fs::File::create(root.join("link.err")).expect("a log"))
            .spawn()
            .expect("start the link");
        let mut ready = String::new();
        BufReader::new(running.stdout.take().expect("its output"))
            .read_line(&mut ready)
            .expect("ready");
        link.running = Some(std::thread::spawn(move || {
            let _ = running.wait();
        }));
        assert_eq!(ready.trim(), "ready", "{}", link.log());
        link
    }

    /// A command of the link, with the variables of this one only.
    fn command(&self, args: &[&str]) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("GYPAETE_RUNTIME_DIR", &self.runtime)
            .env("GYPAETE_DATA_DIR", self.root.join("data"))
            .env("GYPAETE_LOG", "debug");
        command
    }

    /// Writes its list with one computer in it, or none: its name, its key,
    /// whether it is disconnected and its port.
    fn lists(&self, port: u16, computer: Option<(&str, &str, bool, u16)>) {
        let computers = computer.map_or(String::new(), |(name, key, disconnected, at)| {
            format!(
                r#"{{"name": "{name}", "key": "{key}", "paired": 1, "connected": 1,
                     "disconnected": {disconnected}, "addresses": ["127.0.0.1:{at}"]}}"#
            )
        });
        let new = self.root.join("data/new");
        std::fs::write(
            &new,
            format!(
                r#"{{"accepting": true, "port": {port}, "bind": ["127.0.0.1"], "local_network": false,
                     "relays": ["http://127.0.0.1:9"], "computers": [{computers}]}}"#
            ),
        )
        .expect("write its list");
        for_the_user_alone(&new, 0o600);
        std::fs::rename(new, self.root.join("data/computers.json")).expect("in its place");
    }

    fn book(&self) -> String {
        std::fs::read_to_string(self.root.join("data/computers.json")).unwrap_or_default()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join("link.err")).unwrap_or_default()
    }

    /// Stops the daemon the link started, which outlives it as the daemon
    /// of a user does, and says whether none is left. A daemon that runs in
    /// the test process is the one of the window: it is left alone.
    fn stop_daemon(&self) -> bool {
        let runtime_dir = RuntimeDir::new(self.runtime.clone());
        if runtime_dir
            .daemon_pid()
            .is_none_or(|pid| pid == std::process::id())
        {
            return true;
        }
        if let Ok(client) = Client::connect(&runtime_dir.daemon_socket(), "test cleanup", |_| {}) {
            let _ = client.stop_daemon();
        }
        // It holds its lock for as long as it runs.
        std::fs::File::open(runtime_dir.daemon_lock())
            .is_ok_and(|lock| wait_for(|| lock.try_lock().is_ok()))
    }
}

impl Drop for RealLink {
    fn drop(&mut self) {
        let _ = self
            .command(&["stop"])
            .stdin(std::process::Stdio::null())
            .output();
        // Its process ends once a daemon it was starting is ready: none
        // comes after that.
        let ended = self
            .running
            .as_ref()
            .is_none_or(|running| wait_for(|| running.is_finished()));
        let stopped = self.stop_daemon();
        assert!(
            (ended && stopped) || std::thread::panicking(),
            "the link or the daemon it started still runs in {}",
            self.runtime.display()
        );
    }
}

/// A computer that forgot this one, or disconnected it, is dialed once: that
/// it was connected to for the instant it took to refuse is no news of it.
/// The user can still have it dialed, and it is shown once it lets this one
/// in.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_refuses_this_one_is_dialed_once() {
    // The keys of a computer whose secret is 32 times the same byte: 7 for
    // this one, 8 for the other, 9 for one that is not there.
    const HERE: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
    const THERE: &str = "1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca";
    const ELSE: &str = "fd1724385aa0c75b64fb78cd602fa1d991fdebf76b13c58ed702eac835e9f618";

    let mut harness = Harness::start("cat");
    let root = harness.connector.runtime_dir.path().to_path_buf();
    let (laptop_port, desktop_port) = ports();
    for (name, byte) in [("laptop", 7), ("desktop", 8)] {
        let data = root.join(name).join("data");
        std::fs::create_dir_all(&data).expect("its directory");
        for_the_user_alone(&data, 0o700);
        std::fs::write(data.join("computer.key"), [byte; 32]).expect("its key");
        for_the_user_alone(&data.join("computer.key"), 0o600);
    }
    let laptop = RealLink::start(&root.join("laptop"), &root, laptop_port);
    let desktop = RealLink::start(&root.join("desktop"), &root.join("other"), desktop_port);
    harness.wait_for_window("the link is followed", |window| {
        window.others.link.is_some()
    });
    let dials = || laptop.log().matches("connected to desktop").count();
    let settle = |harness: &mut Harness| {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            harness.draw();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    for (known, disconnected, why) in [
        (ELSE, false, "does not know this computer"),
        (HERE, true, "disconnected this computer"),
    ] {
        desktop.lists(
            desktop_port,
            Some(("laptop", known, disconnected, laptop_port)),
        );
        settle(&mut harness);
        let before = dials();
        laptop.lists(laptop_port, Some(("desktop", THERE, false, desktop_port)));
        harness.wait_for_window("it is refused", |window| {
            window.others.of("desktop").is_some_and(|other| {
                other
                    .status
                    .refused
                    .as_deref()
                    .is_some_and(|it| it.contains(why))
            })
        });
        settle(&mut harness);
        // On a busy computer the news of the refused connection can come after
        // the dial has failed, and count once: never more.
        let dialed = dials() - before;
        assert!((1..=2).contains(&dialed), "{why}: {dialed}");
        harness.act(|window, whole, cx| window.reach_again("desktop/", whole, cx));
        settle(&mut harness);
        assert_eq!(dials() - before, dialed + 1, "{why}");
        if disconnected {
            desktop.lists(desktop_port, Some(("laptop", HERE, false, laptop_port)));
            settle(&mut harness);
            harness.act(|window, whole, cx| window.reach_again("desktop/", whole, cx));
            harness.wait_for_window("it is let in", |window| {
                window
                    .others
                    .of("desktop")
                    .is_some_and(|other| other.answers() && other.status.refused.is_none())
            });
        }
        laptop.lists(laptop_port, None);
        harness.wait_for_window("none is listed", |window| {
            window.others.computers.is_empty()
        });
    }
}

fn for_the_user_alone(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .expect("for the user alone");
}

/// Two ports of the loopback interface for the links of a test: others for
/// each, in this process and in one that runs at the same time.
fn ports() -> (u16, u16) {
    static TESTS: AtomicU16 = AtomicU16::new(0);
    let test = TESTS.fetch_add(1, Ordering::Relaxed);
    let base = 46_000 + (std::process::id() % 1000) as u16 * 4 + test * 2;
    (base, base + 1)
}

/// The page of the computers pairs this computer with another one, lets
/// it in or not, and forgets it, with no terminal (ADR 0062). The other
/// computer pairs from its command line, as one that has no window would.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_is_paired_closed_and_forgotten_from_the_page_of_the_computers() {
    use crate::workspace::{PairingStep, Said};

    let mut harness = Harness::start("cat");
    // High enough for the whole page.
    harness.resize(1160., 720.);
    let here = harness.connector.runtime_dir.path().to_path_buf();
    let (laptop_port, desktop_port) = ports();
    let laptop = RealLink::start(&here.join("laptop"), &here, laptop_port);
    let desktop = RealLink::start(
        &here.join("desktop"),
        &here.join("desktop/run"),
        desktop_port,
    );
    harness.wait_for_window("the link is followed", |window| {
        window.others.link.is_some()
    });
    harness.wait_for_window("the indicator says that none is paired", |window| {
        window
            .others
            .indicator()
            .is_some_and(|indicator| indicator.in_words() == "No computer paired")
    });
    harness.click_on("indicator");
    harness.wait_for_window("the page is shown", Workspace::computers_are_shown);
    harness.picture("computers-none");

    harness.click_on("pair-by-line");
    harness.wait_for_window("a line can be shown or pasted", |window| {
        window.drawn.at("pair-computer").is_some()
    });
    harness.picture("computers-by-line");
    harness.click_on("pair-computer");
    harness.wait_for_window("the line is shown", |window| {
        matches!(
            window.others.pairing.as_ref().map(|pairing| &pairing.step),
            Some(PairingStep::Waiting { .. })
        )
    });
    harness.picture("computers-waiting");
    let line =
        harness.act_for(
            |window| match &window.others.pairing.as_ref().expect("a pairing").step {
                PairingStep::Waiting { line } => line.clone(),
                _ => unreachable!(),
            },
        );
    let mut joining = desktop
        .command(&["pair", "with", &line, "--name", "laptop"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the desktop joins");
    let mut said = BufReader::new(joining.stdout.take().expect("what it says")).lines();
    let mut code_there = None;
    while let Some(Ok(line)) = said.next() {
        if line.contains("Both screens show a code") {
            code_there = said
                .by_ref()
                .map_while(Result::ok)
                .find(|line| !line.trim().is_empty());
            break;
        }
    }
    let code_there = code_there.expect("the desktop shows a code");
    harness.wait_for_window("the code is shown", |window| {
        matches!(
            window.others.pairing.as_ref().map(|pairing| &pairing.step),
            Some(PairingStep::Code { .. })
        )
    });
    let code_here =
        harness.act_for(
            |window| match &window.others.pairing.as_ref().expect("a pairing").step {
                PairingStep::Code { code, .. } => code.clone(),
                _ => unreachable!(),
            },
        );
    harness.picture("computers-code");
    // Asked with the code, and yes unless the box is unticked.
    let ticked = |window: &Workspace| window.others.pairing.as_ref().map(|it| it.anywhere);
    assert_eq!(harness.act_for(|window| ticked(window)), Some(true));
    harness.click_on("pairing-anywhere");
    harness.wait_for_window("it is unticked", |window| ticked(window) == Some(false));
    harness.click_on("pairing-anywhere");
    harness.wait_for_window("it is ticked again", |window| ticked(window) == Some(true));
    assert_eq!(code_here, code_there.trim(), "both show the same code");
    harness.click_on("code-same");
    writeln!(joining.stdin.as_mut().expect("its terminal"), "yes").expect("yes there");
    harness.wait_for_window("it is paired", |window| {
        matches!(
            window.others.pairing.as_ref().map(|pairing| &pairing.step),
            Some(PairingStep::Paired(_))
        )
    });
    assert!(joining.wait().expect("the desktop ends").success());
    harness.wait_for_window("the computer is listed", |window| {
        window.others.computers.len() == 1
    });
    let anywhere = |window: &Workspace| window.others.link.as_ref().map(|link| link.anywhere);
    harness.wait_for_window("what the box said is done", |window| {
        anywhere(window) == Some(Anywhere::Said(true))
    });
    harness.wait_for_window("and the other computer answers", |window| {
        window.others.computers[0].answers()
    });
    harness.picture("computers-paired");
    harness.click_on("pairing-cancel");
    let name = harness.act_for(|window| {
        window.others.computers[0]
            .computer
            .name()
            .unwrap_or_default()
            .to_owned()
    });

    harness.click_on("anywhere:No");
    harness.wait_for_window("on the same network only", |window| {
        anywhere(window) == Some(Anywhere::Said(false))
    });
    assert!(
        laptop.book().contains("\"anywhere\": false"),
        "{}",
        laptop.book()
    );

    // Closed, then open again.
    harness.click_on("presence:Closed");
    harness.wait_for_window("this computer is closed", |window| {
        window
            .others
            .link
            .as_ref()
            .is_some_and(|link| !link.wants_to_accept)
    });
    assert!(
        laptop.book().contains("\"accepting\": false"),
        "{}",
        laptop.book()
    );
    harness.click_on("presence:Open");
    // On its port again, though it was given up a moment before.
    harness.wait_for_window("this computer is open", |window| {
        window
            .others
            .link
            .as_ref()
            .is_some_and(|link| link.accepting)
    });
    let trouble = harness.act_for(|window| {
        window
            .others
            .link
            .as_ref()
            .and_then(|link| link.trouble.clone())
    });
    assert_eq!(trouble, None, "{}", laptop.log());

    // Disconnected from its menu, then connected again from its line.
    harness.click_on(&format!("computer-menu:{name}"));
    let disconnect = Action::DisconnectComputer {
        name: name.clone(),
        disconnected: true,
    };
    let forget = Action::ForgetComputer(name.clone());
    harness.wait_for_window("its menu is open", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == [disconnect.clone(), forget.clone()])
    });
    harness.act(|window, w, cx| window.choose(disconnect.clone(), w, cx));
    harness.wait_for_window("it is disconnected", |window| {
        window.others.computers[0].status.disconnected
    });
    assert!(
        laptop.book().contains("\"disconnected\": true"),
        "{}",
        laptop.book()
    );
    harness.picture("computers-disconnected");
    harness.click_on(&format!("connect-computer:{name}"));
    harness.wait_for_window("it is connected again", |window| {
        !window.others.computers[0].status.disconnected
    });

    // Offline, then open again.
    harness.click_on("presence:Offline");
    harness.wait_for_window("this computer is offline", |window| {
        window.others.link.as_ref().is_some_and(|link| link.offline)
            && window
                .others
                .indicator()
                .is_some_and(|indicator| indicator.in_words() == "Offline")
    });
    harness.wait_for_window("and has no connection", |window| {
        window
            .others
            .link
            .as_ref()
            .is_some_and(|link| link.connected() == 0)
    });
    harness.picture("computers-offline");
    let pairs = harness.act_for(|window| window.drawn.at("pair-by-line").is_some());
    assert!(!pairs, "offline, it does not pair");
    harness.click_on("presence:Open");
    harness.wait_for_window("this computer is open again", |window| {
        window
            .others
            .link
            .as_ref()
            .is_some_and(|link| !link.offline && link.accepting)
    });

    // Forgotten from its menu, after a question.
    harness.click_on(&format!("computer-menu:{name}"));
    let connected_menu = [
        Action::DisconnectComputer {
            name: name.clone(),
            disconnected: true,
        },
        forget.clone(),
    ];
    harness.wait_for_window("its menu is open", |window| {
        window
            .menu
            .as_ref()
            .is_some_and(|menu| menu.actions == connected_menu)
    });
    harness.act(|window, w, cx| window.choose(forget.clone(), w, cx));
    harness.wait_for_window("it is asked first", |window| {
        window.said == Some(Said::ForgettingComputer(name.clone()))
    });
    harness.picture("computers-forgetting");
    harness.press("enter");
    harness.wait_for_window("it is forgotten", |window| {
        window.others.computers.is_empty()
    });
    assert!(!laptop.book().contains("\"key\""), "{}", laptop.book());
}

/// Another computer asks to be paired while the page is shown: it is shown
/// there, by itself, and refused or accepted (ADR 0067).
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_asks_to_pair_is_shown_on_the_page() {
    use crate::workspace::PairingStep;

    let mut harness = Harness::start("cat");
    harness.resize(1160., 720.);
    let here = harness.connector.runtime_dir.path().to_path_buf();
    let (laptop_port, desktop_port) = ports();
    // Apart from those of the other test, which may run at the same time.
    let (laptop_port, desktop_port) = (laptop_port + 2_000, desktop_port + 2_000);
    let laptop = RealLink::start(&here.join("laptop"), &here, laptop_port);
    let desktop = RealLink::start(
        &here.join("desktop"),
        &here.join("desktop/run"),
        desktop_port,
    );
    harness.wait_for_window("the link is followed", |window| {
        window.others.link.is_some()
    });
    let accepting = |window: &Workspace| {
        let link = window.others.link.as_ref();
        link.is_some_and(|link| link.accepting)
    };
    assert!(!harness.act_for(accepting), "nobody can ask yet");
    harness.click_on("indicator");
    harness.wait_for_window("this computer can be asked", accepting);

    let laptop_dir = RuntimeDir::new(&laptop.runtime);
    let status = gypaete_client::ask_link(&laptop_dir, serde_json::json!({"ask": "status"}))
        .expect("asked")
        .expect("a link runs");
    let request = serde_json::json!({
        "link": 1, "ask": "request", "key": status["key"],
        "addresses": [format!("127.0.0.1:{laptop_port}")],
    });
    let ask = || {
        let mut stream = std::os::unix::net::UnixStream::connect(desktop.runtime.join("link.sock"))
            .expect("the link of the desktop");
        writeln!(stream, "{request}").expect("asked");
        let mut line = String::new();
        let mut said = BufReader::new(stream.try_clone().expect("the same stream"));
        said.read_line(&mut line).expect("it says something");
        let said_first: serde_json::Value = serde_json::from_str(&line).expect("JSON");
        (stream, said, said_first)
    };
    let step = |window: &Workspace| {
        let pairing = window.others.pairing.as_ref();
        pairing.map(|pairing| pairing.step.clone())
    };

    // While a line is being pasted, which is there again after a no.
    harness.click_on("pair-by-line");
    let (_stream, _said, first) = ask();
    harness.wait_for_window("the request is shown", |window| {
        matches!(step(window), Some(PairingStep::Code { .. }))
    });
    harness.picture("computers-asked");
    let Some(PairingStep::Code { code, .. }) = harness.act_for(step) else {
        unreachable!();
    };
    assert_eq!(first["code"], code, "both show the same code");
    harness.click_on("code-differs");
    harness.wait_for_window("the line can be pasted again", |window| {
        matches!(step(window), Some(PairingStep::ByLine))
    });
    assert!(!laptop.book().contains("\"key\""), "{}", laptop.book());
    harness.click_on("pairing-cancel");

    // Left and opened again, the page hears it again.
    harness.press("escape");
    harness.wait_for_window("nobody can ask any more", |window| !accepting(window));
    harness.click_on("indicator");
    harness.wait_for_window("this computer can be asked again", accepting);
    let (mut stream, mut said, _) = ask();
    harness.wait_for_window("the request is shown", |window| {
        matches!(step(window), Some(PairingStep::Code { .. }))
    });
    harness.click_on("code-same");
    writeln!(stream, "{}", serde_json::json!({"answer": true})).expect("yes there");
    harness.wait_for_window("it is paired", |window| {
        matches!(step(window), Some(PairingStep::Paired(_))) && window.others.computers.len() == 1
    });
    let mut line = String::new();
    said.read_line(&mut line).expect("it says how it ended");
    assert!(line.contains("\"confirmed\":true"), "{line}");
    harness.click_on("pairing-cancel");
}

/// A computer of the local network is listed by itself, and a click asks it
/// to pair, by its key. One behind its firewall is said to be, with what
/// opens it. The link is a stand-in: the tests hear no network.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_is_seen_is_asked_with_a_click() {
    use crate::workspace::PairingStep;

    let mut harness = Harness::start("cat");
    harness.resize(1160., 720.);
    let status = serde_json::json!({
        "accepting": true, "computers": [], "name": "laptop", "seen": true,
        "build": gypaete_client::build_of(&gypaete_client::link_program()),
        "pairable": [{"name": "tower", "key": "the key of tower", "line": null}],
    });
    let answer = serde_json::json!({
        "ended": "tower is seen on this network but does not answer: its firewall probably \
                  closes UDP port 7393, and nothing was kept",
        "help": "To open the port: on NixOS, networking.firewall.allowedUDPPorts = [ 7393 ]; \
                 with ufw, sudo ufw allow 7393/udp; with firewalld, sudo firewall-cmd \
                 --permanent --add-port=7393/udp, then sudo firewall-cmd --reload. Pairing may \
                 also work the other way round, asked from tower",
    });
    let socket = harness.connector.runtime_dir.path().join("link.sock");
    let listener = UnixListener::bind(socket).expect("listen where the link does");
    let (heard, asked) = mpsc::channel();
    std::thread::spawn(move || {
        // Kept, as the link keeps them for as long as the window does.
        let mut kept = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.expect("a connection");
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().expect("the same stream"));
            reader.read_line(&mut line).expect("what is asked");
            let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let _ = match request["ask"].as_str() {
                Some("watch") => writeln!(stream, "{status}"),
                Some("request") => writeln!(stream, "{answer}"),
                _ => Ok(()),
            };
            kept.push(stream);
            if heard.send(request).is_err() {
                return;
            }
        }
    });
    harness.wait_for_window("the link is followed", |window| {
        window.others.link.is_some()
    });
    harness.click_on("indicator");
    harness.wait_for_window("it is listed", |window| {
        window.drawn.at("pair-with:tower").is_some()
    });
    harness.picture("computers-near");
    harness.click_on("pair-with:tower");
    harness.wait_for_window("what came of it is shown", |window| {
        let pairing = window.others.pairing.as_ref();
        pairing.is_some_and(|pairing| {
            matches!(&pairing.step, PairingStep::NotPaired { help: Some(_), .. })
        })
    });
    harness.picture("computers-firewall");
    let asked: Vec<serde_json::Value> = asked.try_iter().collect();
    let has = |ask: &str| asked.iter().find(|request| request["ask"] == ask);
    assert!(has("show").is_some(), "it is seen meanwhile: {asked:?}");
    assert_eq!(
        has("request").expect("it was asked")["key"],
        "the key of tower"
    );
}

/// Computers paired before there were relays: the page asks once whether to
/// reach them from anywhere, and says how each one is reached.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_page_asks_once_to_reach_the_computers_from_anywhere_and_says_how_they_are() {
    let mut harness = Harness::start("cat");
    harness.resize(1160., 720.);
    let here = harness.connector.runtime_dir.path().to_path_buf();
    let _others = ["tower", "attic"].map(|name| {
        let runtime_dir = RuntimeDir::new(here.join("computers").join(name));
        std::fs::create_dir_all(runtime_dir.path()).expect("create its directory");
        start_daemon(&runtime_dir, &here.join(format!("{name}-data")))
    });
    let link = serve_link(&here.join("link.sock"));
    let status = |anywhere: serde_json::Value, relay: Option<&str>, accepting: bool| {
        let paired = |name: &str, out: u64, through: Option<bool>| {
            serde_json::json!({
                "name": name, "in": 0, "out": out, "nearby": false, "through_relay": through,
            })
        };
        serde_json::json!({
            "accepting": accepting,
            "wants_to_accept": accepting,
            "name": "laptop",
            "build": gypaete_client::build_of(&gypaete_client::link_program()),
            "anywhere": anywhere,
            "relay": relay,
            "computers": [
                paired("tower", 1, Some(false)),
                paired("attic", u64::from(relay.is_some()), relay.map(|_| true)),
            ],
        })
        .to_string()
    };
    let is_asked = |window: &Workspace| window.drawn.at("anywhere:Yes").is_some();
    link.send(status(serde_json::Value::Null, None, true))
        .expect("the link is there");
    harness.wait_for_window("the two are listed", |window| {
        window.others.computers.len() == 2
    });
    harness.click_on("indicator");
    harness.wait_for_window("it is asked", is_asked);
    harness.picture("computers-anywhere-asked");

    link.send(status(true.into(), Some("relay.example.org"), true))
        .expect("the link is there");
    harness.wait_for_window("one is reached through a relay", |window| {
        window.others.computers[1].status.through_relay == Some(true)
    });
    harness.picture("computers-anywhere");

    link.send(status(true.into(), None, false))
        .expect("the link is there");
    harness.wait_for_window("this computer is closed", |window| {
        window
            .others
            .link
            .as_ref()
            .is_some_and(|link| !link.wants_to_accept)
    });
    harness.picture("computers-anywhere-closed");
}

/// Has both computers have the repository `app`: a client of this one, the
/// other one, and the folder on each.
pub(super) fn both_have_app(harness: &mut Harness) -> (Client, Desktop, PathBuf, PathBuf) {
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let place = harness.connector.runtime_dir.path().to_path_buf();
    let mine = place.join("app");
    make_repository(&mine, None);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let here = Client::connect(&socket, "test", |_| {}).expect("connect");
    here.add_repository(&mine.to_string_lossy(), "")
        .expect("added");
    let desktop = Desktop::start(harness);
    let theirs = place.join("desktop-app");
    make_repository(&theirs, Some(&mine));
    let added = desktop
        .client
        .add_repository(&theirs.to_string_lossy(), "app");
    added.expect("added there");
    harness.wait_for_window("both are one project", |window| {
        window.answers("desktop/app") && window.others.same.contains_key("desktop/app")
    });
    (here, desktop, mine, theirs)
}

fn topic(top: &Path, name: &str, lines: &str) {
    std::fs::create_dir_all(top.join(".gypaete/topics")).expect("a folder");
    let text = format!("# Fix\n\n- Stage: idea\n{lines}\nWords.\n");
    std::fs::write(top.join(format!(".gypaete/topics/{name}.md")), text).expect("written");
}

/// The user comes back to the window, long after.
fn look_again(harness: &mut Harness) {
    harness.cx.advance_clock(Duration::from_secs(61));
    harness.act(|window, w, cx| window.read_old_decisions(w, cx));
}

/// Both computers have the repository, and each decision is there once,
/// whichever of them has it.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn what_waits_on_both_computers_is_there_once() {
    let mut harness = Harness::start("printf one; cat");
    let (_here, desktop, mine, theirs) = both_have_app(&mut harness);
    // The same on both, one on each, and one in a worktree of the other.
    let both = "- Decide: Both?\n";
    topic(&mine, "all", &format!("{both}- Decide: Here?\n"));
    topic(&theirs, "all", &format!("{both}- Decide: There?\n"));
    let create = gypaete_client::CreateSession {
        worktree: Some(gypaete_client::InWorktree {
            repository: "app".to_owned(),
            branch: "fix".to_owned(),
            base: String::new(),
        }),
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    desktop
        .client
        .create_session(create)
        .expect("it starts there");
    let worktrees = desktop.client.list_worktrees("app").expect("listed");
    let fix = worktrees.iter().find(|known| known.name == "fix");
    let fix = std::path::PathBuf::from(&fix.expect("it is there").path);
    topic(&fix, "fix", "- Decide: On a branch there?\n");
    let told = |harness: &mut Harness, expected: &'static [&'static str]| {
        harness.wait_for_window("what waits is as expected", move |window| {
            window.decisions_are_read() && window.decisions_told(Some("app")) == expected
        });
    };
    harness.wait_for_window("its worktree is listed", |window| {
        let mut known = window.worktrees.iter();
        known.any(|known| known.repository == "desktop/app" && known.name == "fix")
    });
    look_again(&mut harness);
    told(
        &mut harness,
        &["Both?", "Here?", "There?", "On a branch there?"],
    );

    // Decided on this one, on the branch that works on it, it is not asked
    // for the other, which has not heard of it.
    let branches = "- Branch: all\n";
    topic(&mine, "all", &format!("{branches}{both}- Decide: Here?\n"));
    git(&mine, &["add", "--all"]);
    git(&mine, &["commit", "--quiet", "--message", "Ask"]);
    let tree = mine.with_file_name("app-all");
    let add = ["worktree", "add", "--quiet", "-b", "all"];
    let path = tree.to_string_lossy().into_owned();
    assert!(git_succeeds(&mine, &[&add[..], &[&path]].concat()));
    topic(&tree, "all", &format!("{branches}- Decide: Here?\n"));
    look_again(&mut harness);
    told(&mut harness, &["Here?", "There?", "On a branch there?"]);
}

/// Starts an agent for `app` on a computer, and has it take the answer to
/// what is written there.
fn answered_by_an_agent(on: &Client) -> SessionId {
    let create = CreateSession {
        worktree: Some(InWorktree {
            repository: "app".to_owned(),
            branch: "fix".to_owned(),
            base: String::new(),
        }),
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    let session = on.create_session(create).expect("it starts").id;
    let mut written = on.read_decisions("app", &[]).expect("read").decisions;
    let answer = AnswerDecision {
        decision: written.remove(0),
        elsewhere: false,
        choice: DecisionChoice::Words,
        words: "Yes".to_owned(),
        to: session.clone(),
        told: "Yes".to_owned(),
        given: true,
    };
    on.decide(answer).expect("it is taken");
    session
}

/// Draws for a while, for what does not end to be seen.
fn go_on(harness: &mut Harness) {
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        harness.draw();
    }
}

/// An answer comes back on one of two computers while the other one takes
/// long to say what is written there.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_answers_late_holds_nothing_up() {
    const LATE: Duration = Duration::from_secs(1000);
    let mut harness = Harness::start("printf one; cat");
    let (here, desktop, mine, _) = both_have_app(&mut harness);
    topic(&mine, "all", "- Decide: Here?\n");
    look_again(&mut harness);
    let waits = |window: &Workspace| window.decisions_told(Some("app")) == ["Here?"];
    harness.wait_for_window("it waits", move |window| {
        window.decisions_are_read() && waits(window)
    });
    let session = answered_by_an_agent(&here);
    let is_out = |window: &Workspace| {
        window.decisions_are_read() && window.decisions_told(Some("app")).is_empty()
    };
    harness.wait_for_window("an agent has it", is_out);
    go_on(&mut harness);

    // The agent was at work here: what is written here is enough.
    let readings = |harness: &mut Harness| {
        harness.act_for(|window| (window.readings_of("app"), window.readings_of("desktop/app")))
    };
    harness.act(|window, _, _| window.delay_decisions("desktop/app", LATE));
    let before = readings(&mut harness);
    here.close_session(&session).expect("closed");
    harness.wait_for_window("it waits again", waits);
    go_on(&mut harness);
    let after = readings(&mut harness);
    assert!(!harness.act_for(|window| window.decisions_are_read()));
    // Once for the answer, and once for the session that is gone.
    assert!(after.0 - before.0 <= 2, "{before:?}, then {after:?}");
    assert_eq!(after.1 - before.1, 1, "{before:?}, then {after:?}");
    assert!(harness.act_for(|window| waits(window)));

    // Nor is it asked again and again once it has answered.
    harness.act(|window, _, _| window.delay_decisions("desktop/app", Duration::ZERO));
    harness.cx.advance_clock(LATE);
    harness.wait_for_window("both have answered", move |window| {
        window.decisions_are_read() && waits(window)
    });
    go_on(&mut harness);
    let last = readings(&mut harness);
    assert!(last.0 - after.0 <= 2, "{after:?}, then {last:?}");
    assert!(last.1 - after.1 <= 2, "{after:?}, then {last:?}");
    drop(desktop);
}

/// The agent was at work on the computer that is late: only that one knows
/// whether the answer was written down, and it is waited for a moment.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_had_the_answer_is_not_waited_for_without_end() {
    let mut harness = Harness::start("printf one; cat");
    let (_here, desktop, mine, theirs) = both_have_app(&mut harness);
    topic(&mine, "all", "- Decide: Here?\n");
    topic(&theirs, "all", "- Decide: Here?\n");
    look_again(&mut harness);
    let waits = |window: &Workspace| window.decisions_told(Some("app")) == ["Here?"];
    harness.wait_for_window("it waits", move |window| {
        window.decisions_are_read() && waits(window)
    });
    let session = answered_by_an_agent(&desktop.client);
    harness.wait_for_window("an agent has it", |window| {
        window.decisions_are_read() && window.decisions_told(Some("app")).is_empty()
    });
    go_on(&mut harness);

    let late = Duration::from_secs(1000);
    harness.act(move |window, _, _| window.delay_decisions("desktop/app", late));
    desktop.client.close_session(&session).expect("closed");
    harness.wait_for_window("its answer came back", |window| {
        let given = window.answers_given();
        matches!(given[..], [gypaete_client::AnswerStep::Back(_)])
    });
    go_on(&mut harness);
    assert!(!harness.act_for(|window| waits(window)));
    harness.cx.advance_clock(Duration::from_secs(9));
    go_on(&mut harness);
    assert!(!harness.act_for(|window| waits(window)));
    harness.cx.advance_clock(Duration::from_secs(2));
    harness.wait_for_window("it waits again", waits);
    harness.act(|window, _, _| window.delay_decisions("desktop/app", Duration::ZERO));
    harness.cx.advance_clock(late);
    harness.wait_for_window("both have answered", move |window| {
        window.decisions_are_read() && waits(window)
    });
}

/// A stand-in for the daemon of the paired computer `name`, which says that
/// it is `software`, has one repository, and knows of nothing that came
/// after the worktrees.
fn serve_daemon(harness: &Harness, name: &str, software: &str) {
    serve(harness, name, software, false);
}

/// The same. One that `hangs_up` has two sessions in a worktree, and ends
/// the connection when it is asked for its worktrees: what the window sees
/// when it cannot read the answer.
fn serve(harness: &Harness, name: &str, software: &str, hangs_up: bool) {
    use gypaete_proto::handshake::{self, Protocol, Told};
    use gypaete_proto::{ClientMessage, ClientRequest, ServerMessage, ServerReply};
    use gypaete_proto::{ErrorCode, ErrorReply, Receiver, Sender};

    let there = harness.connector.runtime_dir.path().join("computers");
    let directory = there.join(name);
    std::fs::create_dir_all(&directory).expect("create its directory");
    let listener = UnixListener::bind(directory.join("daemon.sock")).expect("listen");
    let (repository, software) = (format!("{name}-tools"), software.to_owned());
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            if handshake::accept(&mut stream, Protocol::Client, Told::software(&software)).is_err()
            {
                continue;
            }
            let writing = stream.try_clone().expect("the same stream");
            let mut requests = Receiver::<_, ClientMessage>::new(BufReader::new(stream));
            let mut replies = Sender::<_, ServerMessage>::new(writing);
            while let Ok(message) = requests.receive() {
                let reply = match message.request {
                    ClientRequest::Subscribe => ServerReply::Ok,
                    ClientRequest::ListSessions if hangs_up => {
                        let session = |id| a_session(id, &repository, "fix");
                        ServerReply::Sessions(vec![session("1"), session("2")])
                    }
                    ClientRequest::ListSessions => ServerReply::Sessions(Vec::new()),
                    ClientRequest::ListWorktrees { .. } if hangs_up => break,
                    ClientRequest::ListWorktrees { .. } => {
                        ServerReply::Worktrees(vec![gypaete_client::WorktreeInfo {
                            repository: repository.clone(),
                            path: format!("/home/user/{repository}"),
                            branch: "main".to_owned(),
                            ..Default::default()
                        }])
                    }
                    ClientRequest::ListRepositories => {
                        ServerReply::Repositories(vec![gypaete_client::RepositoryInfo {
                            name: repository.clone(),
                            path: format!("/home/user/{repository}"),
                            review: false,
                            pull_requests: false,
                            first_commits: Vec::new(),
                        }])
                    }
                    _ => ServerReply::Error(ErrorReply::new(
                        ErrorCode::Unsupported,
                        "it does not know this request",
                    )),
                };
                let reply = ServerMessage::Reply {
                    to: message.id,
                    reply,
                };
                if replies.send(&reply).is_err() {
                    break;
                }
            }
        }
    });
}

/// Each paired computer says its version on the page of the computers, and
/// one that is behind or ahead says so. What it is too old for is said
/// where the user meets it, with its version.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_is_behind_says_so_and_what_it_cannot_do() {
    use crate::workspace::version_in_words;
    use gypaete_client::software::{Release, Version};

    // As the program of the window does, for the picture: another test can
    // have asked for the commit before.
    gypaete_client::software::built_from(Some("09946d5"));
    let mut harness = Harness::start("cat");
    harness.resize(1160., 720.);
    let here = Version::HERE;
    let release = Release::of(&format!("gypaete {here} (09946d5)")).expect("a release");
    let ahead = format!("{}.{}.{}", here.major, here.minor, here.patch + 1);
    serve_daemon(&harness, "tower", &format!("gypaete {here} (09946d5)"));
    serve_daemon(&harness, "attic", "gypaete 0.0.0");
    serve_daemon(&harness, "cabin", &format!("gypaete {ahead} (1a2b3c4)"));
    // Built from another commit of the version of this window, whose tests
    // are given a commit for that. One that says none has nothing to compare.
    serve_daemon(&harness, "cellar", &format!("gypaete {here} (5e6f7a8)"));
    let link = serve_link(&harness.connector.runtime_dir.path().join("link.sock"));
    let paired = |name: &str| serde_json::json!({"name": name, "in": 0, "out": 1, "nearby": true});
    let status = serde_json::json!({
        "accepting": true,
        "name": "laptop",
        "build": gypaete_client::build_of(&gypaete_client::link_program()),
        "computers": [paired("tower"), paired("attic"), paired("cabin"), paired("cellar")],
    });
    link.send(status.to_string()).expect("the link is there");
    harness.wait_for_window("the four are reached", |window| {
        window.others.computers.len() == 4 && window.others.computers.iter().all(|it| it.answers())
    });

    let said = harness.act_for(|window| {
        let computers = window.others.computers.iter();
        computers
            .map(|other| version_in_words(other, &release))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        said,
        [
            Some((format!("Gypaete {release}"), false)),
            Some((
                format!(
                    "Gypaete 0.0.0, behind this computer, which has {here}: update it, the two \
                     may not understand each other"
                ),
                true
            )),
            Some((
                format!(
                    "Gypaete {ahead} (1a2b3c4), ahead of this computer, which has {here}: it \
                     works, less what is new there"
                ),
                true
            )),
            Some((
                format!(
                    "Gypaete {here} (5e6f7a8), the same version as this computer, from another \
                     commit"
                ),
                false
            )),
        ]
    );
    harness.click_on("indicator");
    harness.wait_for_window("the page is shown", Workspace::computers_are_shown);
    harness.picture("computers-versions");

    // Its page of a project says which computer is too old for it.
    harness.click_on("name:attic/attic-tools");
    harness.wait_for_window("its daemon does not know of projects", |window| {
        window.project_has_trouble()
    });
    harness.picture("project-of-an-older-computer");
    let why = harness.act_for(|window| window.older_gypaete(Some("attic")));
    assert_eq!(
        why,
        format!(
            "attic has Gypaete 0.0.0, older than this window, which is {}: update it there.",
            Release::here()
        )
    );
    // One that is newer is not the one to update.
    let why = harness.act_for(|window| window.older_gypaete(Some("cabin")));
    assert!(why.contains(", newer than this window"), "{why}");
    assert!(why.ends_with(": update this computer."), "{why}");
    // So does what any other request answers.
    let error = harness.act_for(|window| {
        let daemons = window.daemons();
        let refused = daemons.compare_worktree("attic/attic-tools", "fix");
        crate::describe(&refused.expect_err("it is too old"))
    });
    assert!(
        error.starts_with("attic has Gypaete 0.0.0, which does not know"),
        "{error}"
    );
}

/// The main working tree of the other computer is there as soon as that one
/// answers, with nothing that runs on it, and work is started on it as on
/// the one of this computer.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_main_working_tree_of_the_other_computer_is_there_once_it_answers() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(900., 560.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let folder = harness.connector.runtime_dir.path().to_path_buf();
    let mine = folder.join("app");
    make_repository(&mine, None);
    let socket = harness.connector.runtime_dir.daemon_socket();
    let here = Client::connect(&socket, "test", |_| {}).expect("connect");
    here.add_repository(&mine.to_string_lossy(), "")
        .expect("added");
    // All of it is there before the two computers are connected.
    let mut desktop = Desktop::unheard(&harness);
    let theirs = folder.join("desktop-app");
    make_repository(&theirs, Some(&mine));
    let added = desktop
        .client
        .add_repository(&theirs.to_string_lossy(), "app");
    added.expect("added there");
    let work_on = |client: &Client, branch: &str| {
        let create = CreateSession {
            worktree: Some(InWorktree {
                repository: "app".to_owned(),
                branch: branch.to_owned(),
                base: String::new(),
            }),
            ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
        };
        client.create_session(create).expect("it starts");
    };
    desktop.say(true, 1, true);
    harness.wait_for_window("the other computer answers", |window| {
        window.answers("desktop/app")
    });
    let main = Place::new("desktop/app", "");
    let its_line = "place:desktop/app/";
    let is_drawn = |harness: &mut Harness, part: &str| {
        harness.act_for(|window| window.drawn.at(part).is_some())
    };

    // Nothing is active on either: the repository is folded with both, and
    // its sign shows both, then folds them again.
    harness.draw();
    assert!(!is_drawn(&mut harness, "place:app/") && !is_drawn(&mut harness, its_line));
    harness.click_on("fold:app");
    harness.part("place:app/");
    harness.part(its_line);
    harness.click_on("fold:app");
    harness.draw();
    assert!(!is_drawn(&mut harness, "place:app/") && !is_drawn(&mut harness, its_line));

    // Something is active here only: that shows both too.
    work_on(&here, "search");
    let places = |harness: &mut Harness| crate::places::places(&harness.rows());
    harness.wait_for_window("the worktree here is listed", |window| {
        window.worktrees.iter().any(|known| known.name == "search")
    });
    assert_eq!(
        places(&mut harness),
        [
            Place::default(),
            Place::new("app", ""),
            Place::new("app", "search"),
            main.clone(),
        ]
    );
    harness.part(its_line);

    // Its worktrees are under it.
    work_on(&desktop.client, "invoices");
    harness.wait_for_window("its worktree is listed", |window| {
        window
            .worktrees
            .iter()
            .any(|known| known.name == "invoices")
    });
    assert_eq!(
        places(&mut harness)[3..],
        [main.clone(), Place::new("desktop/app", "invoices")]
    );
    let (above, line, under) = (
        harness.part("place:app/search"),
        harness.part("place:desktop/app/"),
        harness.part("place:desktop/app/invoices"),
    );
    assert!(above.bottom() <= line.top() && line.bottom() <= under.top());

    // A click there is a click on the one of this computer: what can be
    // started is offered, and runs there.
    harness.click_on("place:desktop/app/");
    harness.wait_for_window("it is shown", |window| {
        window.place == main && window.drawn.at("first-terminal").is_some()
    });
    harness.picture("other_main");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.picture("other_main_dark");
    harness.act(|window, _, cx| window.toggle_list(cx));
    // Folded, it has a cell of its own, and so has the one of this computer.
    let (mine_cell, its_cell) = (
        harness.part("place:app/"),
        harness.part("place:desktop/app/"),
    );
    assert!(mine_cell.size.width > its_cell.size.width);
    harness.picture("other_main_folded_dark");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.picture("other_main_folded");
    harness.act(|window, _, cx| window.toggle_list(cx));
    harness.click_on("first-terminal");
    harness.wait_for_window("a terminal runs there", |window| {
        let mut sessions = window.sessions.iter();
        sessions.any(|session| main.holds(session))
    });
    let there = desktop.client.list_sessions().expect("its sessions");
    assert!(
        there
            .iter()
            .any(|session| session.repository == "app" && session.worktree.is_empty()),
        "{there:?}"
    );

    // Once that computer does not answer, the line stays as it was.
    harness.click_on("place:app/search");
    desktop.stop();
    harness.wait_for_window("it does not answer", |window| {
        !window.answers("desktop/app")
    });
    assert!(places(&mut harness).contains(&main));
    harness.picture("other_main_away");
    harness.act(|window, _, cx| window.switch_theme(cx));
    harness.picture("other_main_away_dark");
}

/// A phone is paired from the page: the window shows the code it reads, then
/// the digits, and lists it apart from the computers (ADR 0070).
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_phone_is_paired_from_the_page_and_listed_apart() {
    use crate::workspace::PairingStep;

    let mut harness = Harness::start("cat");
    harness.resize(1160., 900.);
    let here = harness.connector.runtime_dir.path().to_path_buf();
    let (_, port) = ports();
    // Apart from those of the other tests, which may run at the same time.
    let _desktop = RealLink::start(&here.join("desktop"), &here, port + 4_000);
    harness.wait_for_window("the link is followed", |window| {
        window.others.link.is_some()
    });
    harness.click_on("indicator");
    harness.wait_for_window("a phone can be paired", |window| {
        window.drawn.at("pair-phone").is_some()
    });
    harness.picture("computers-no-phone");
    harness.click_on("pair-phone");
    let step = |window: &Workspace| {
        let pairing = window.others.pairing.as_ref();
        pairing.map(|pairing| pairing.step.clone())
    };
    harness.wait_for_window("the code is shown", |window| {
        window.drawn.at("phone-code").is_some()
    });
    harness.picture("computers-phone-code");
    let Some(PairingStep::Waiting { line }) = harness.act_for(step) else {
        panic!("a line in the code");
    };

    let root = here.join("phone");
    std::fs::create_dir_all(root.join("data")).expect("create its directory");
    for_the_user_alone(&root.join("data"), 0o700);
    let runtime = RuntimeDir::new(root.join("run"));
    let phone = gypaete_link::PhoneLink::start(runtime.clone(), root.join("data"), "Pixel 9")
        .expect("the link of the phone");
    let _joining =
        gypaete_client::Pairing::join(&runtime, Path::new(""), &line, |_| {}).expect("it joins");
    harness.wait_for_window("the digits are shown", |window| {
        matches!(step(window), Some(PairingStep::Code { .. }))
    });
    harness.picture("computers-phone-digits");
    harness.click_on("code-same");
    harness.wait_for_window("it is listed", |window| {
        matches!(step(window), Some(PairingStep::Paired(_)))
            && window.drawn.at("computer-menu:Pixel-9").is_some()
    });
    harness.act_for(|window| {
        assert!(window.others.computers.is_empty(), "it is no computer");
        assert!(window.is_a_phone("Pixel-9"));
    });
    harness.click_on("pairing-cancel");
    // The link opens its port again, for the relay it is to use from now on.
    harness.wait_for_window("it lets the phone in", |window| {
        let link = window.others.link.as_ref();
        link.is_some_and(|link| link.accepting && link.trouble.is_none())
    });
    harness.picture("computers-phone");
    drop(phone);
}

/// A session as a daemon tells of it.
fn a_session(id: &str, repository: &str, worktree: &str) -> gypaete_client::SessionInfo {
    gypaete_client::SessionInfo {
        id: SessionId::new(id),
        name: String::new(),
        program: "sh".to_owned(),
        args: Vec::new(),
        cwd: "/".to_owned(),
        created_unix_ms: 0,
        size: gypaete_term::GridSize::default(),
        title: String::new(),
        exit: None,
        pid: 0,
        agent: String::new(),
        status: gypaete_client::Status::Waiting,
        status_detail: String::new(),
        status_unix_ms: 0,
        background_tasks: 0,
        model: String::new(),
        repository: repository.to_owned(),
        worktree: worktree.to_owned(),
        host_is_another_build: false,
        stopped: false,
        conversation: false,
        proposals: Vec::new(),
        handovers: Vec::new(),
        review: None,
    }
}

/// Starts a session in the worktree `fix` of `app`, on a computer.
fn start_in_fix(on: &Client, cwd: &str) -> gypaete_client::SessionInfo {
    let worktree = cwd.is_empty().then(|| InWorktree {
        repository: "app".to_owned(),
        branch: "fix".to_owned(),
        base: String::new(),
    });
    let create = CreateSession {
        worktree,
        ..session_to_create(&["sh".to_owned(), "-c".to_owned(), "cat".to_owned()])
    };
    let cwd = if cwd.is_empty() { &create.cwd } else { cwd }.to_owned();
    on.create_session(CreateSession { cwd, ..create })
        .expect("it starts")
}

/// What was there when a computer answered has its tabs at once, without
/// anything that happens in its sessions.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn the_sessions_a_computer_had_when_it_answered_have_their_tabs() {
    let mut harness = Harness::start("printf one; cat");
    harness.resize(1160., 720.);
    harness.wait_until("the first session", |snapshot| {
        snapshot.row_text(0) == "one"
    });
    let place = harness.connector.runtime_dir.path().to_path_buf();
    let desktop = Desktop::unheard(&harness);
    let theirs = place.join("desktop-app");
    make_repository(&theirs, None);
    let added = desktop
        .client
        .add_repository(&theirs.to_string_lossy(), "app");
    added.expect("added there");
    let first = start_in_fix(&desktop.client, "");
    let second = start_in_fix(&desktop.client, &first.cwd);
    assert_eq!(second.worktree, "fix");

    // Nothing happens there from here on.
    desktop.say(true, 1, true);
    harness.wait_for_window("the other computer is reached", |window| {
        window.answers("desktop/app") && !window.worktrees.is_empty()
    });
    let fix = Place::new("desktop/app", "fix");
    let (mark, _) = harness.act_for(|window| window.told_of(&fix));
    assert!(mark.is_some(), "its line has the mark of its sessions");
    // Before anything is opened: a terminal that gets another size is news,
    // and one that has its size already is none.
    let pages = harness.act_for(|window| window.pages.of(&fix).len());
    assert_eq!(pages, 2, "each has its tab");
    harness.click_on(&super::place("desktop/app", "fix"));
    harness.wait_for_window("it is shown", |window| window.place == fix);
    harness.picture("tabs-of-another-computer");
    for session in [&first, &second] {
        harness.part(&format!("tab:desktop/{}", session.id));
    }
}

/// A worktree of another computer, where main moved on since it was ready,
/// is put together with it and tested there, and the window shows that and
/// what comes of it.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_late_worktree_of_another_computer_is_merged_there() {
    use gypaete_client::TogetherStep;

    let mut harness = Harness::start("printf one; cat");
    harness.resize(1240., 720.);
    let (_here, desktop, mine, theirs) = both_have_app(&mut harness);
    for (key, value) in [("name", "Test"), ("email", "test@example.invalid")] {
        git(&theirs, &["config", &format!("user.{key}"), value]);
    }
    let out = harness.connector.runtime_dir.path().join("out");
    std::fs::create_dir_all(&out).expect("a directory");
    let script = format!(
        "#!/bin/sh\nwhile [ ! -e {}/go ]; do sleep 0.01; done\ntest -f NEW && test -f notes\n",
        out.display()
    );
    super::write_program(&theirs.join(".gypaete/check"), &script);
    git(&theirs, &["add", "."]);
    git(&theirs, &["commit", "--quiet", "--message", "check"]);

    // A worktree is ready there, then main moves on.
    let session = start_in_fix(&desktop.client, "");
    let fix = PathBuf::from(&session.cwd);
    std::fs::write(fix.join("NEW"), "two\n").expect("write a file");
    git(&fix, &["add", "NEW"]);
    git(&fix, &["commit", "--quiet", "--message", "second"]);
    let head = head_of(&fix);
    let ready = desktop.client.mark_ready(&session.cwd, "It is new", None);
    ready.expect("it is ready");
    std::fs::write(theirs.join("notes"), "docs\n").expect("write a file");
    git(&theirs, &["add", "notes"]);
    git(&theirs, &["commit", "--quiet", "--message", "docs"]);
    let place = Place::new("desktop/app", "fix");
    let other = harness.act_for(|window| window.computer_of("desktop/app"));
    harness.act(move |window, w, cx| window.list_worktrees_of(other, w, cx));
    harness.wait_for_window("it is late", |window| {
        window
            .worktrees
            .iter()
            .filter(|known| known.repository == "desktop/app" && known.name == "fix")
            .filter_map(|known| known.readiness.as_ref())
            .any(|readiness| readiness.behind == 1)
    });

    harness.click_on(&super::place("desktop/app", "fix"));
    harness.wait_for_window("it is shown", |window| window.place == place);
    harness.click_on(&format!("end:{}", super::place("desktop/app", "fix")));
    harness.wait_for_window("it is asked", |window| {
        window.said.is_some() && window.can_agree()
    });
    harness.press("enter");

    // Its page is there, with the tests that run there.
    let step = |window: &Workspace| {
        window.worktrees.iter().find_map(|known| {
            let together = known.together.as_ref()?;
            (known.repository == "desktop/app").then(|| together.step.clone())
        })
    };
    harness.wait_for_window("the merge is shown", |window| {
        assert_eq!(window.said_title(), None);
        step(window) == Some(TogetherStep::Testing)
            && window.merge_at(&window.place).is_some()
            && window.drawn.at("give-up").is_some()
            && window.selected().is_some()
    });
    harness.picture("merge-on-another-computer");
    std::fs::write(out.join("go"), "").expect("let it go");
    harness.wait_for_window("it is merged", |window| {
        !window
            .worktrees
            .iter()
            .any(|known| known.repository == "desktop/app" && !known.name.is_empty())
    });
    assert!(git_succeeds(
        &theirs,
        &["merge-base", "--is-ancestor", &head, "main"]
    ));
    assert!(theirs.join("notes").exists());
    assert!(!git_succeeds(&mine, &["cat-file", "-e", &head]));
    harness.wait_for_window("it is told", |window| !window.notices.is_empty());
    let told = harness.act_for(|window| {
        let notices = window.notices.iter();
        notices
            .map(|notice| notice.title.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(told, ["fix merged into main on desktop"]);
    // What is shown then is in the list: main there has a line of its own.
    assert_eq!(
        harness.act_for(|window| window.place.clone()),
        Place::new("desktop/app", "")
    );
    drop(desktop);
}

/// A computer whose Gypaete this window cannot read in full, as between two
/// builds that do not give a number the same meaning, hangs up when it is
/// asked for its worktrees. What it told first is shown with its tabs, and
/// the window says what is wrong.
#[test]
#[ignore = "needs a graphics adapter and system fonts; run with `cargo test -- --ignored`"]
fn a_computer_that_hangs_up_over_its_worktrees_still_has_its_sessions() {
    let mut harness = Harness::start("cat");
    harness.resize(1160., 720.);
    serve(&harness, "tower", "gypaete 0.0.0", true);
    let link = serve_link(&harness.connector.runtime_dir.path().join("link.sock"));
    let status = serde_json::json!({
        "accepting": true,
        "computers": [{"name": "tower", "in": 0, "out": 1, "nearby": true}],
    });
    link.send(status.to_string()).expect("the link is there");
    harness.wait_for_window("it was reached, and is lost", |window| {
        let other = window.others.computers.first();
        other.is_some_and(|other| other.reached && !other.answers())
    });
    let fix = Place::new("tower/tower-tools", "fix");
    harness.click_on(&super::place("tower/tower-tools", "fix"));
    harness.wait_for_window("it is shown", |window| window.place == fix);
    harness.picture("a-computer-that-hangs-up");
    let trouble = harness.act_for(|window| window.others.computers[0].trouble.clone());
    assert_eq!(
        trouble.as_deref(),
        Some("tower hung up when it was asked what it has")
    );
    harness.part("tab:tower/1");
    harness.part("tab:tower/2");
}
