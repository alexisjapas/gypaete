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
use crate::workspace::session_to_create;

/// What the computer the tests pair with this one is called.
const DESKTOP: &str = "desktop";

/// The other computer: its daemon, a client of it, and the stand-in for
/// the link, to which what it says next is sent.
struct Desktop {
    daemon: Option<Daemon>,
    client: Client,
    runtime_dir: RuntimeDir,
    link: mpsc::Sender<String>,
}

impl Desktop {
    /// Starts the daemon of the other computer, where the link gives its
    /// socket, and a link that says it is connected.
    fn start(harness: &Harness) -> Self {
        let here = harness.connector.runtime_dir.path().to_path_buf();
        let runtime_dir = RuntimeDir::new(here.join("computers").join(DESKTOP));
        std::fs::create_dir_all(runtime_dir.path()).expect("create its directory");
        let daemon = start_daemon(&runtime_dir, &here.join("desktop-data"));
        let client = Client::connect(&runtime_dir.daemon_socket(), "test", |_| {})
            .expect("connect to the other daemon");
        let link = serve_link(&here.join("link.sock"));
        let desktop = Self {
            daemon: Some(daemon),
            client,
            runtime_dir,
            link,
        };
        desktop.say(true, 1);
        desktop
    }

    /// Has the link say whether this computer is open, and how many
    /// connections it has to the other one.
    fn say(&self, accepting: bool, out: u64) {
        let status = serde_json::json!({
            "accepting": accepting,
            "computers": [{
                "name": DESKTOP, "in": 0, "out": out, "paired": 1,
                "connected": out, "nearby": true,
            }],
        });
        self.link
            .send(status.to_string())
            .expect("the link is there");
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
                && !crate::computers::is_of_this_computer(question.id)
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
    harness.agree_to_the_name();
    harness.wait_for_window("a session starts there", |window| {
        window.sessions.iter().any(|session| {
            session.repository == "desktop/app" && session.id.as_str() != started.id.as_str()
        })
    });
    let there = desktop.client.list_sessions().expect("its sessions");
    assert_eq!(there.len(), 2, "{there:?}");
    assert!(here.list_sessions().expect("those here").len() == 1);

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
    desktop.say(false, 0);
    harness.wait_for_window("the indicator says it", |window| {
        window
            .others
            .indicator()
            .is_some_and(|indicator| indicator.in_words() == "Closed · 0 of 1 connected")
    });
}
