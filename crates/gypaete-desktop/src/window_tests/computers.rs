//! The window on the daemons of two computers: this one, and another that
//! the link pairs with it (ADR 0052). The other one is a second daemon in
//! the test process, where the link would give its socket, and the link a
//! stand-in that says what a link says when it is watched.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::mpsc;

use gypaete_client::{Ask, Client, Query, RuntimeDir};
use gypaete_daemon::{Daemon, DaemonConfig};

use super::{Harness, git, repository};
use crate::menu::{Action, Runs};
use crate::places::{Place, Row};
use crate::workspace::{Workspace, session_to_create};

/// What the computer the tests pair with this one is called.
const DESKTOP: &str = "desktop";

/// The other computer: its daemon, a client of it, and the stand-in for
/// the link, to which what it says next is sent.
struct Desktop {
    daemon: Option<Daemon>,
    client: Client,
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
    fn stop(&mut self) {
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
        agents_path: None,
        daemon_program: None,
        starts_daemon: false,
        reopen: None,
    };
    Daemon::start(DaemonConfig {
        data_dir: data_dir.to_path_buf(),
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
    // Its main working tree is the one of this computer.
    assert!(
        !rows.iter().any(|row| matches!(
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
/// computer.
struct RealLink {
    root: std::path::PathBuf,
    runtime: std::path::PathBuf,
    program: std::path::PathBuf,
}

impl RealLink {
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
                r#"{{"accepting": true, "port": {port}, "bind": ["127.0.0.1"], "local_network": false, "computers": []}}"#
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
        let link = Self {
            root: root.to_path_buf(),
            runtime: runtime.to_path_buf(),
            program,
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
        std::thread::spawn(move || running.wait());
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

    fn book(&self) -> String {
        std::fs::read_to_string(self.root.join("data/computers.json")).unwrap_or_default()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join("link.err")).unwrap_or_default()
    }
}

impl Drop for RealLink {
    fn drop(&mut self) {
        let _ = self
            .command(&["stop"])
            .stdin(std::process::Stdio::null())
            .output();
    }
}

/// Two ports of the loopback interface for the links of a test.
fn ports() -> (u16, u16) {
    let base = 46_000 + (std::process::id() % 1000) as u16 * 2;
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
    harness.picture("computers-paired");
    harness.click_on("pairing-cancel");
    let name = harness.act_for(|window| {
        window.others.computers[0]
            .computer
            .name()
            .unwrap_or_default()
            .to_owned()
    });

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
