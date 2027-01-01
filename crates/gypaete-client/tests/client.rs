//! The client library against a daemon running in the test process, with
//! real programs in the sessions.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use gypaete_client::{
    Client, ClientError, ClientEvent, CreateSession, ErrorCode, Exit, RemoteEvent, RemoteTerminal,
    RuntimeDir, SessionId, StartSession,
};
use gypaete_daemon::{Daemon, DaemonConfig, GhCli, GitCli, LeakTools, ThreadLauncher};
use gypaete_term::{GridSize, Modes, Pointed, Selection, Snapshot, Unit};

/// How long a test waits for something before it is declared missing.
const PATIENCE: Duration = Duration::from_secs(20);

/// A runtime directory that goes away with the test.
struct TestDir(RuntimeDir);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        // Short on purpose: the path of a socket is limited to about a
        // hundred bytes.
        let path = std::env::temp_dir().join(format!(
            "gyp-c-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self(RuntimeDir::new(path))
    }

    fn start(&self) -> Daemon {
        self.start_as("gypaete".into())
    }

    /// Starts a daemon whose `gypaete` program is `program`.
    fn start_as(&self, program: PathBuf) -> Daemon {
        Daemon::start(DaemonConfig {
            runtime_dir: self.0.clone(),
            launcher: Arc::new(ThreadLauncher),
            program,
            git: Arc::new(GitCli::default()),
            // Nothing here goes to GitHub.
            forge: Arc::new(GhCli::new("/nowhere/gh")),
            data_dir: self.0.path().join("data"),
            programs: None,
            leaks: LeakTools::default(),
            others: None,
        })
        .expect("the daemon starts")
    }

    /// Writes a `gypaete` program that runs a program again without
    /// asking: what `gypaete run-again` does once the user has pressed
    /// Enter. Returns its path.
    fn program_that_runs_again(&self) -> PathBuf {
        std::fs::create_dir_all(self.0.path()).expect("create the directory");
        let program = self.0.path().join("gypaete");
        // Copied by another process: a file this one wrote could still be
        // open in a child that another test is starting, and a program that
        // is open for writing cannot be run.
        let text = program.with_extension("text");
        std::fs::write(&text, "#!/bin/sh\nshift 2\nexec \"$@\"\n").expect("write the program");
        let installed = Command::new("install")
            .args(["-m", "755"])
            .args([&text, &program])
            .status()
            .expect("install runs");
        assert!(installed.success(), "the program could not be written");
        program
    }

    /// Connects a client, and returns it with the events it receives.
    fn client(&self) -> (Client, Receiver<ClientEvent>) {
        let (sender, events) = mpsc::channel();
        let client = Client::connect(&self.0.daemon_socket(), "test client", move |event| {
            let _ = sender.send(event);
        })
        .expect("connect to the daemon");
        (client, events)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.path());
    }
}

/// A session running `script` with `sh`, on a grid of 40 by 6.
fn script(script: &str) -> CreateSession {
    CreateSession {
        program: "sh".to_owned(),
        args: vec!["-c".to_owned(), script.to_owned()],
        cwd: "/".to_owned(),
        size: GridSize::new(40, 6),
        ..CreateSession::default()
    }
}

/// A terminal with the events it emitted and the last screen read from it.
struct Watched {
    terminal: RemoteTerminal,
    events: Receiver<RemoteEvent>,
    /// Events received while waiting for another one.
    backlog: Vec<RemoteEvent>,
    screen: Snapshot,
}

impl Watched {
    fn attach(client: &Client, session: &SessionId) -> Self {
        let (sender, events) = mpsc::channel();
        let terminal = client
            .attach(session, move |event| {
                let _ = sender.send(event);
            })
            .expect("attach to the session");
        Self {
            terminal,
            events,
            backlog: Vec::new(),
            screen: Snapshot::default(),
        }
    }

    /// Waits for an event that satisfies `wanted`. Changes of the screen
    /// that arrive meanwhile are forgotten.
    fn event(&mut self, wanted: impl Fn(&RemoteEvent) -> bool) -> RemoteEvent {
        loop {
            if let Some(found) = self.backlog.iter().position(&wanted) {
                return self.backlog.remove(found);
            }
            let event = self
                .events
                .recv_timeout(PATIENCE)
                .expect("an event from the terminal");
            if event != RemoteEvent::Screen || wanted(&event) {
                self.backlog.push(event);
            }
        }
    }

    /// Reads the screen each time it changes, until `done` says so.
    fn screen_until(&mut self, done: impl Fn(&Snapshot) -> bool) {
        loop {
            self.terminal.snapshot(&mut self.screen);
            if done(&self.screen) {
                return;
            }
            loop {
                let event = self.events.recv_timeout(PATIENCE).unwrap_or_else(|_| {
                    panic!(
                        "the screen never showed what was expected:\n{}",
                        self.screen.text()
                    )
                });
                if event == RemoteEvent::Screen {
                    break;
                }
                self.backlog.push(event);
            }
        }
    }
}

fn next(events: &Receiver<ClientEvent>) -> ClientEvent {
    events
        .recv_timeout(PATIENCE)
        .expect("an event from the daemon")
}

#[test]
fn a_session_is_created_and_its_terminal_follows_the_screen() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();
    assert!(client.daemon().starts_with("gypaete "));
    assert_eq!(client.list_sessions().expect("list"), []);

    let session = client
        .create_session(script("printf 'hello\\r\\n'; cat"))
        .expect("create");
    assert_eq!(
        client.list_sessions().expect("list"),
        std::slice::from_ref(&session)
    );

    let mut watched = Watched::attach(&client, &session.id);
    assert_eq!(watched.terminal.session(), &session.id);
    assert_eq!(watched.terminal.info(), session);
    assert_eq!(watched.terminal.size(), GridSize::new(40, 6));
    watched.screen_until(|screen| screen.row_text(0) == "hello");
    assert_eq!(watched.screen.size, GridSize::new(40, 6));

    watched.terminal.send_input(b"typed".to_vec());
    watched.screen_until(|screen| screen.row_text(1) == "typed");
}

#[test]
fn the_screen_is_the_same_after_the_daemon_restarts() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let (client, events) = directory.client();

    let session = client
        .create_session(script(concat!(
            r"printf '\033[?1049h\033[?1002h\033[?1006h'; ",
            r"i=0; while [ $i -lt 2000 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
            r"printf '\033[7mdone\033[0m'; read -r _; printf '\r\nback'; read -r _",
        )))
        .expect("create");
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| screen.row_text(5) == "done");
    let before = watched.screen.clone();

    // The daemon goes away: the client and its terminal are told, and
    // requests fail instead of waiting.
    drop(daemon);
    assert_eq!(next(&events), ClientEvent::Disconnected);
    watched.event(|event| *event == RemoteEvent::Disconnected);
    assert!(matches!(
        client.list_sessions(),
        Err(ClientError::Disconnected)
    ));
    assert!(matches!(
        client.attach(&session.id, |_| {}),
        Err(ClientError::Disconnected)
    ));
    // The screen it had is still there to look at.
    watched.terminal.snapshot(&mut watched.screen);
    assert_eq!(watched.screen, before);

    let _daemon = directory.start();
    let (client, _events) = directory.client();
    assert_eq!(
        client.list_sessions().expect("list"),
        std::slice::from_ref(&session)
    );
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| !screen.cells.is_empty());
    assert_eq!(watched.screen, before, "the screen is exactly what it was");
    assert!(
        watched
            .terminal
            .modes()
            .contains(Modes::ALT_SCREEN | Modes::MOUSE_DRAG | Modes::MOUSE_SGR)
    );

    watched.terminal.send_input(b"\r".to_vec());
    watched.screen_until(|screen| screen.row_text(5) == "back");
}

#[test]
fn a_subscriber_and_a_terminal_hear_what_happens_to_a_session() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, events) = directory.client();
    client.subscribe().expect("subscribe");

    let session = client
        .create_session(script(concat!(
            r"read -r _; printf '\033]2;busy\007\007\033]52;c;Y29waWVk\007'; ",
            r"read -r _; exit 3",
        )))
        .expect("create");
    assert_eq!(next(&events), ClientEvent::SessionAdded(session.clone()));

    let mut watched = Watched::attach(&client, &session.id);
    watched.terminal.send_input(b"\r".to_vec());
    assert_eq!(
        watched.event(|event| matches!(event, RemoteEvent::Title(_))),
        RemoteEvent::Title("busy".to_owned())
    );
    watched.event(|event| *event == RemoteEvent::Bell);
    watched.event(|event| *event == RemoteEvent::ClipboardStore("copied".to_owned()));
    assert_eq!(watched.terminal.info().title, "busy");
    assert!(matches!(
        next(&events),
        ClientEvent::SessionChanged(info) if info.title == "busy"
    ));

    // The program exits: the session stays, with its last screen.
    watched.terminal.send_input(b"\r".to_vec());
    let exit = Exit { code: Some(3) };
    assert_eq!(
        watched.event(|event| matches!(event, RemoteEvent::Exited(_))),
        RemoteEvent::Exited(exit)
    );
    assert!(matches!(
        next(&events),
        ClientEvent::SessionChanged(info) if info.exit == Some(exit)
    ));
    assert_eq!(watched.terminal.info().exit, Some(exit));

    client.close_session(&session.id).expect("close");
    watched.event(|event| *event == RemoteEvent::Closed);
    assert_eq!(next(&events), ClientEvent::SessionRemoved(session.id));
    assert_eq!(client.list_sessions().expect("list"), []);
}

#[test]
fn a_session_that_stops_is_said_stopped_and_is_started_again() {
    let directory = TestDir::new();
    let program = directory.program_that_runs_again();
    let daemon = directory.start_as(program.clone());
    let (client, events) = directory.client();
    client.subscribe().expect("subscribe");
    let session = client
        .create_session(script(r"printf 'one\r\n'; cat"))
        .expect("create");
    assert_eq!(next(&events), ClientEvent::SessionAdded(session.clone()));
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| screen.row_text(0) == "one");

    // Everything stops: the terminal and the subscriber hear that the
    // session is stopped, not that it is gone.
    let serving = std::thread::spawn(move || daemon.wait());
    let (other, _) = directory.client();
    other.quit().expect("everything stops");
    watched.event(|event| *event == RemoteEvent::Stopped);
    assert!(watched.terminal.info().stopped);
    loop {
        match next(&events) {
            ClientEvent::SessionChanged(info) if info.stopped => {
                assert_eq!(info.id, session.id);
                break;
            }
            ClientEvent::SessionRemoved(id) => panic!("session {id} was said removed"),
            ClientEvent::Disconnected => panic!("the session was never said stopped"),
            _ => {}
        }
    }
    serving.join().expect("the daemon stopped");
    drop((watched, client, other));

    // The next daemon lists it, stopped. There is nothing to attach to
    // before it is started again.
    let _daemon = directory.start_as(program);
    let (client, events) = directory.client();
    client.subscribe().expect("subscribe");
    let listed = client.list_sessions().expect("list");
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].id, session.id);
    assert!(listed[0].stopped);
    assert_eq!(listed[0].created_unix_ms, session.created_unix_ms);
    let error = client
        .attach(&session.id, |_| {})
        .map(drop)
        .expect_err("nothing runs in it");
    assert!(matches!(
        &error,
        ClientError::Refused(error) if error.code == ErrorCode::Failed
    ));
    assert_eq!(
        error.to_string(),
        "session 1 is stopped: it is to be started again first"
    );

    // Started again, it is a session like another, whose terminal shows
    // what it showed.
    let start = StartSession {
        size: GridSize::new(40, 6),
        ..StartSession::default()
    };
    let started = client
        .start_session(&session.id, start.clone())
        .expect("start again");
    assert!(!started.stopped);
    assert_eq!(started.created_unix_ms, session.created_unix_ms);
    assert!(matches!(
        next(&events),
        ClientEvent::SessionChanged(info) if info.id == session.id && !info.stopped
    ));
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| screen.row_text(0) == "one" && screen.row_text(1) == "one");
    watched.terminal.send_input(b"two\r".to_vec());
    watched.screen_until(|screen| screen.row_text(3) == "two");

    // Asked for again, it is the session that runs, and nothing starts.
    let again = client
        .start_session(&session.id, start)
        .expect("it runs already");
    assert_eq!(again.id, session.id);
    assert!(!again.stopped);
    assert_eq!(client.list_sessions().expect("list").len(), 1);

    client.close_session(&session.id).expect("close");
    watched.event(|event| *event == RemoteEvent::Closed);
    assert_eq!(client.list_sessions().expect("list"), []);
}

#[test]
fn a_resize_reaches_the_program_and_every_client() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();
    let (other, _other_events) = directory.client();

    let session = client
        .create_session(script("read -r _; stty size; read -r _"))
        .expect("create");
    let mut watched = Watched::attach(&client, &session.id);
    let mut seen_by_other = Watched::attach(&other, &session.id);
    watched.screen_until(|screen| !screen.cells.is_empty());

    let size = GridSize::new(50, 8);
    watched.terminal.resize(size, (9, 18));
    // Asking twice for the same size sends one request.
    watched.terminal.resize(size, (9, 18));
    watched.screen_until(|screen| screen.size == size);
    seen_by_other.screen_until(|screen| screen.size == size);
    assert_eq!(seen_by_other.terminal.size(), size);

    watched.terminal.send_input(b"\r".to_vec());
    watched.screen_until(|screen| screen.row_text(1) == "8 50");
}

#[test]
fn a_session_has_the_size_of_the_client_the_user_acts_in() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();
    let (other, _other_events) = directory.client();
    let (large, small) = (GridSize::new(60, 12), GridSize::new(30, 6));

    let session = client
        .create_session(script("while read -r _; do stty size; done"))
        .expect("create");
    let mut desktop = Watched::attach(&client, &session.id);
    desktop.terminal.resize(large, (9, 18));
    desktop.screen_until(|screen| screen.size == large);

    // Opened on another computer, it has the size of that one.
    let mut laptop = Watched::attach(&other, &session.id);
    laptop.terminal.resize(small, (9, 18));
    laptop.screen_until(|screen| screen.size == small);
    desktop.screen_until(|screen| screen.size == small);
    assert!(desktop.terminal.is_taken());
    assert!(!laptop.terminal.is_taken());

    // More room here changes nothing by itself. Typing does, and the
    // program has the new size when it reads what was typed.
    let larger = GridSize::new(62, 12);
    desktop.terminal.resize(larger, (9, 18));
    assert!(desktop.terminal.is_taken());
    assert!(desktop.terminal.take());
    desktop.terminal.send_input(b"\r".to_vec());
    desktop.screen_until(|screen| {
        screen.size == larger && (0..12).any(|row| screen.row_text(row) == "12 62")
    });
    assert!(!desktop.terminal.take(), "it has the size already");
    laptop.screen_until(|screen| screen.size == larger);
    assert!(laptop.terminal.is_taken());

    // A client that is connected again goes on as it was: the laptop takes
    // nothing back until its user acts.
    let before = laptop.terminal.holding();
    drop(laptop);
    let mut laptop = Watched::attach(&other, &session.id);
    laptop.terminal.resume(before);
    laptop.terminal.resize(small, (9, 18));
    laptop.screen_until(|screen| screen.size == larger);
    assert!(laptop.terminal.is_taken());
    assert!(laptop.terminal.take());
    laptop.screen_until(|screen| screen.size == small);
}

#[test]
fn scrolling_moves_the_view_and_typing_brings_it_back() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();

    let session = client
        .create_session(script(
            r"i=0; while [ $i -lt 30 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; cat",
        ))
        .expect("create");
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| screen.row_text(4) == "line 29");
    assert_eq!(watched.screen.display_offset, 0);

    watched.terminal.scroll(10);
    watched.screen_until(|screen| screen.display_offset == 10);
    assert_eq!(watched.screen.row_text(4), "line 19");

    // A report leaves the view where it is; typing does not.
    watched.terminal.send_report(b"report ".to_vec());
    watched.terminal.send_input(b"x".to_vec());
    watched.screen_until(|screen| screen.display_offset == 0);
    watched.screen_until(|screen| screen.row_text(5) == "report x");
}

#[test]
fn a_selection_that_no_screen_showed_whole_is_copied() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();
    let session = client
        .create_session(script(
            r"i=0; while [ $i -lt 3000 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; cat",
        ))
        .expect("create");
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| screen.row_text(4) == "line 2999");
    let at = |col, row, right_half| Pointed {
        col,
        row,
        right_half,
    };
    let mut selection =
        Selection::new(&watched.screen, at(8, 4, true), Unit::Cell).expect("a screen");

    watched.terminal.scroll(2980);
    watched.screen_until(|screen| screen.display_offset == 2980);
    assert_eq!(watched.screen.row_text(0), "line 15");
    selection.follow(&watched.screen).expect("still there");
    selection.extend(&watched.screen, at(0, 0, false));

    let reader = watched.terminal.line_reader();
    while let Some(wanted) = selection.wants() {
        let lines = reader
            .read(selection.numbering(), wanted.clone())
            .expect("the daemon answers");
        selection.fill(&wanted, lines).expect("still there");
    }
    let expected: Vec<String> = (15..3000).map(|line| format!("line {line}")).collect();
    assert_eq!(selection.text(), Some(expected.join("\n")));
}

#[test]
fn a_dropped_terminal_detaches_and_a_second_one_replaces_the_first() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();
    let session = client.create_session(script("cat")).expect("create");

    let mut first = Watched::attach(&client, &session.id);
    first.screen_until(|screen| !screen.cells.is_empty());

    // The second terminal takes over; dropping the first one afterwards
    // must not detach the second.
    let mut second = Watched::attach(&client, &session.id);
    second.screen_until(|screen| !screen.cells.is_empty());
    drop(first);
    second.terminal.send_input(b"still here".to_vec());
    second.screen_until(|screen| screen.row_text(0) == "still here");

    // After the last one is dropped, a new terminal starts from a whole
    // screen and works.
    drop(second);
    let mut third = Watched::attach(&client, &session.id);
    third.screen_until(|screen| screen.row_text(0) == "still here");
}

#[test]
fn what_the_daemon_refuses_comes_back_as_an_error() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, _events) = directory.client();
    let nobody = SessionId::new("9");

    for result in [
        client.close_session(&nobody),
        client.attach(&nobody, |_| {}).map(drop),
    ] {
        match result {
            Err(ClientError::Refused(error)) => {
                assert_eq!(error.code, ErrorCode::NotFound);
                assert_eq!(error.to_string(), "there is no session 9");
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    let error = client
        .create_session(CreateSession {
            program: "gypaete-no-such-program".to_owned(),
            cwd: "/".to_owned(),
            ..CreateSession::default()
        })
        .expect_err("the program does not exist");
    assert!(matches!(
        &error,
        ClientError::Refused(error) if error.code == ErrorCode::Failed
    ));
    assert_eq!(
        error.to_string(),
        "program not found: \"gypaete-no-such-program\""
    );
}

#[test]
fn closing_the_connection_leaves_the_sessions_running() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let (client, events) = directory.client();
    let session = client.create_session(script("cat")).expect("create");
    let mut watched = Watched::attach(&client, &session.id);
    watched.screen_until(|screen| !screen.cells.is_empty());

    client.close();
    assert_eq!(next(&events), ClientEvent::Disconnected);
    watched.event(|event| *event == RemoteEvent::Disconnected);
    assert!(matches!(
        client.list_sessions(),
        Err(ClientError::Disconnected)
    ));

    let (client, _events) = directory.client();
    assert_eq!(client.list_sessions().expect("list"), [session]);
}

#[test]
fn without_a_daemon_the_error_says_so() {
    let directory = TestDir::new();
    let error = Client::connect(&directory.0.daemon_socket(), "test client", |_| {})
        .expect_err("nothing listens");
    assert!(error.is_not_running());

    // And a program that is not a daemon cannot be started as one.
    let error = Client::connect_or_start(
        &directory.0,
        Path::new("/gypaete-no-such-program"),
        "test client",
        |_| {},
    )
    .expect_err("the program does not exist");
    assert!(matches!(error, ClientError::Start { .. }));
    let error = Client::connect_or_start(&directory.0, Path::new("true"), "test client", |_| {})
        .expect_err("the program does not behave as a daemon");
    assert!(matches!(error, ClientError::Start { .. }));
    assert!(error.to_string().contains("stopped before it was ready"));
}

#[test]
fn a_client_is_told_which_of_its_program_and_the_daemon_replaced_the_other() {
    let directory = TestDir::new();
    // Two builds of the program: the same file in two places.
    let program = |place: &str| {
        let path = directory.0.path().join(place).join("gypaete");
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("create");
        std::fs::write(&path, "a program").expect("write the program");
        path
    };
    let (old, new) = (program("old"), program("new"));
    let config = |program: &Path| DaemonConfig {
        runtime_dir: directory.0.clone(),
        launcher: Arc::new(ThreadLauncher),
        program: program.to_owned(),
        git: Arc::new(GitCli::default()),
        // Nothing here goes to GitHub.
        forge: Arc::new(GhCli::new("/nowhere/gh")),
        data_dir: directory.0.path().join("data"),
        programs: None,
        leaks: LeakTools::default(),
        others: None,
    };

    let daemon = Daemon::start(config(&old)).expect("the daemon starts");
    let serving = std::thread::spawn(move || daemon.wait());
    let (client, events) = directory.client();
    assert_eq!(client.daemon_is_build_of(&old), Some(true));
    assert_eq!(client.daemon_is_build_of(&new), Some(false));
    // Another build is neither older nor newer, until one took the place
    // of the other.
    assert_eq!(client.daemon_replaced_build_of(&old), Some(false));
    assert_eq!(client.daemon_replaced_build_of(&new), Some(false));

    let _daemon = Daemon::replace(config(&new)).expect("the daemon is replaced");
    serving.join().expect("the first daemon stopped");
    assert_eq!(next(&events), ClientEvent::Disconnected);
    let (client, _events) = directory.client();
    assert_eq!(client.daemon_is_build_of(&new), Some(true));
    assert_eq!(client.daemon_replaced_build_of(&new), Some(false));
    assert_eq!(client.daemon_is_build_of(&old), Some(false));
    assert_eq!(client.daemon_replaced_build_of(&old), Some(true));
    // A program that is only a name to look for has no build to compare.
    assert_eq!(client.daemon_replaced_build_of(Path::new("gypaete")), None);
}
