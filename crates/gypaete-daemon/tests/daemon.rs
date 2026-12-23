//! A daemon serving real programs, with a test that speaks the client
//! protocol directly. Hosts run on threads of the test process, so they
//! outlive a daemon that is stopped, as host processes do.

use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use gypaete_daemon::{Daemon, DaemonConfig, DaemonError, ThreadLauncher};
use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::local::RuntimeDir;
use gypaete_proto::{
    ClientMessage, ClientRequest, CreateSession, ErrorCode, ErrorReply, Exit, Input, Receiver,
    Resize, Sender, ServerEvent, ServerMessage, ServerReply, SessionId, SessionInfo,
};
use gypaete_term::{GridSize, Modes, Snapshot};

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
            "gyp-d-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self(RuntimeDir::new(path))
    }

    fn start(&self) -> Daemon {
        self.try_start().expect("the daemon starts")
    }

    fn try_start(&self) -> Result<Daemon, DaemonError> {
        Daemon::start(DaemonConfig {
            runtime_dir: self.0.clone(),
            launcher: Arc::new(ThreadLauncher),
        })
    }

    fn client(&self) -> TestClient {
        TestClient::connect(&self.0.daemon_socket())
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.path());
    }
}

/// A client that speaks the protocol by hand.
struct TestClient {
    requests: Sender<UnixStream, ClientMessage>,
    messages: Receiver<BufReader<UnixStream>, ServerMessage>,
    next_id: u64,
    /// The events received so far.
    events: Vec<ServerEvent>,
}

impl TestClient {
    fn connect(socket: &Path) -> Self {
        let mut stream = UnixStream::connect(socket).expect("connect to the daemon");
        stream
            .set_read_timeout(Some(PATIENCE))
            .expect("set a read timeout");
        handshake::connect(&mut stream, Protocol::Client, "test client").expect("handshake");
        let reading = stream.try_clone().expect("clone the socket");
        Self {
            requests: Sender::new(stream),
            messages: Receiver::new(BufReader::new(reading)),
            next_id: 1,
            events: Vec::new(),
        }
    }

    /// Sends a request that expects no reply.
    fn send(&mut self, request: ClientRequest) {
        self.requests
            .send(&ClientMessage { id: 0, request })
            .expect("send to the daemon");
    }

    /// Sends a request and returns the identifier its reply will carry.
    fn ask(&mut self, request: ClientRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.requests
            .send(&ClientMessage { id, request })
            .expect("send to the daemon");
        id
    }

    /// Waits for the reply to request `id`, keeping the events that arrive
    /// before it.
    fn reply_to(&mut self, id: u64) -> ServerReply {
        loop {
            match self.messages.receive().expect("a message from the daemon") {
                ServerMessage::Reply { to, reply } => {
                    assert_eq!(to, id, "a reply to another request: {reply:?}");
                    return reply;
                }
                ServerMessage::Event(event) => self.events.push(event),
                ServerMessage::Unknown => {}
            }
        }
    }

    fn request(&mut self, request: ClientRequest) -> ServerReply {
        let id = self.ask(request);
        self.reply_to(id)
    }

    fn expect_ok(&mut self, request: ClientRequest) {
        let reply = self.request(request);
        assert_eq!(reply, ServerReply::Ok);
    }

    fn expect_error(&mut self, request: ClientRequest) -> ErrorReply {
        match self.request(request) {
            ServerReply::Error(error) => error,
            other => panic!("expected an error, got {other:?}"),
        }
    }

    fn list(&mut self) -> Vec<SessionInfo> {
        match self.request(ClientRequest::ListSessions) {
            ServerReply::Sessions(sessions) => sessions,
            other => panic!("expected the sessions, got {other:?}"),
        }
    }

    /// Creates a session running `script` with `sh`.
    fn create(&mut self, script: &str) -> SessionInfo {
        self.try_create(CreateSession {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            cwd: "/".to_owned(),
            size: GridSize::new(40, 6),
            ..CreateSession::default()
        })
        .expect("the session starts")
    }

    fn try_create(&mut self, create: CreateSession) -> Result<SessionInfo, ErrorReply> {
        match self.request(ClientRequest::CreateSession(create)) {
            ServerReply::Session(session) => Ok(session),
            ServerReply::Error(error) => Err(error),
            other => panic!("expected the session, got {other:?}"),
        }
    }

    fn attach(&mut self, session: &SessionId) -> SessionInfo {
        match self.request(ClientRequest::Attach(session.clone())) {
            ServerReply::Session(session) => session,
            other => panic!("expected the session, got {other:?}"),
        }
    }

    fn type_text(&mut self, session: &SessionId, text: &str) {
        self.send(ClientRequest::Input {
            session: session.clone(),
            input: Input {
                bytes: text.as_bytes().to_vec(),
                report: false,
            },
        });
    }

    /// Asks for the next frame of an attached session and applies it.
    /// Returns whether it was a whole screen.
    fn frame(&mut self, session: &SessionId, screen: &mut Snapshot) -> bool {
        match self.request(ClientRequest::NextFrame(session.clone())) {
            ServerReply::Frame(frame) => {
                frame.apply(screen).expect("the frame applies");
                frame.is_full()
            }
            other => panic!(
                "expected a frame, got {other:?}; the screen shows:\n{}",
                screen.text()
            ),
        }
    }

    fn frames_until(
        &mut self,
        session: &SessionId,
        screen: &mut Snapshot,
        done: impl Fn(&Snapshot) -> bool,
    ) {
        while !done(screen) {
            self.frame(session, screen);
        }
    }

    /// Reads until an event satisfies `wanted`, and returns it.
    fn event(&mut self, wanted: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
        loop {
            if let Some(found) = self.events.iter().position(&wanted) {
                return self.events.remove(found);
            }
            match self.messages.receive().expect("a message from the daemon") {
                ServerMessage::Event(event) => self.events.push(event),
                ServerMessage::Reply { to, reply } => {
                    panic!("an unexpected reply to request {to}: {reply:?}")
                }
                ServerMessage::Unknown => {}
            }
        }
    }
}

#[test]
fn a_session_is_created_listed_attached_and_typed_into() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.list(), []);

    let session = client.create("printf 'hello\\r\\n'; cat");
    assert_eq!(session.id, SessionId::new("1"));
    assert_eq!(session.program, "sh");
    assert_eq!(session.cwd, "/");
    assert_eq!(session.size, GridSize::new(40, 6));
    assert_eq!(session.exit, None);
    assert_eq!(client.list(), std::slice::from_ref(&session));

    assert_eq!(client.attach(&session.id), session);
    let mut screen = Snapshot::default();
    assert!(
        client.frame(&session.id, &mut screen),
        "the first frame is full"
    );
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(0) == "hello"
    });

    client.type_text(&session.id, "abc");
    client.frames_until(&session.id, &mut screen, |screen| {
        screen.row_text(1) == "abc"
    });
}

#[test]
fn the_sessions_survive_the_daemon() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();

    // A full-screen program that sets its modes once, then prints far more
    // than a screen; and a second, plain session.
    let agent = client.create(concat!(
        r"printf '\033[?1049h\033[?1000h\033[?1006h\033]2;agent\007'; ",
        r"i=0; while [ $i -lt 3000 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"printf '\033[1;32mdone\033[0m'; read -r _; printf '\r\nbye'; read -r _",
    ));
    let shell = client.create("printf 'plain'; cat");

    client.attach(&agent.id);
    let mut before = Snapshot::default();
    client.frames_until(&agent.id, &mut before, |screen| {
        screen.row_text(5) == "done"
    });
    let listed = client.list();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].title, "agent");

    // The daemon goes away. Its clients are disconnected, its sessions are
    // not touched.
    drop(daemon);
    assert!(client.messages.receive().is_err());

    // A new daemon finds both sessions as they are.
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.list(), listed);

    client.attach(&agent.id);
    let mut after = Snapshot::default();
    assert!(client.frame(&agent.id, &mut after));
    assert_eq!(after, before, "the screen is exactly what it was");
    assert!(
        after
            .modes
            .contains(Modes::ALT_SCREEN | Modes::MOUSE_CLICK | Modes::MOUSE_SGR)
    );

    // And they still work.
    client.type_text(&agent.id, "\r");
    client.frames_until(&agent.id, &mut after, |screen| screen.row_text(5) == "bye");
    client.attach(&shell.id);
    let mut screen = Snapshot::default();
    client.frames_until(&shell.id, &mut screen, |screen| {
        screen.row_text(0) == "plain"
    });

    // A session created by the new daemon does not reuse an identifier.
    assert_eq!(client.create("cat").id, SessionId::new("3"));
}

#[test]
fn two_clients_watch_the_same_session() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut first = directory.client();
    let mut second = directory.client();

    let session = first.create("cat");
    first.attach(&session.id);
    second.attach(&session.id);
    let (mut first_screen, mut second_screen) = (Snapshot::default(), Snapshot::default());
    assert!(first.frame(&session.id, &mut first_screen));

    // What one types, both see; and each starts with a whole screen.
    first.type_text(&session.id, "shared");
    first.frames_until(&session.id, &mut first_screen, |screen| {
        screen.row_text(0) == "shared"
    });
    assert!(second.frame(&session.id, &mut second_screen));
    second.frames_until(&session.id, &mut second_screen, |screen| {
        screen.row_text(0) == "shared"
    });
    assert_eq!(first_screen, second_screen);
}

#[test]
fn subscribers_hear_about_sessions() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut watcher = directory.client();
    let mut actor = directory.client();
    watcher.expect_ok(ClientRequest::Subscribe);

    let session = actor.create(r"read -r _; printf '\033]2;working\007'; read -r _; exit 4");
    let added = watcher.event(|event| matches!(event, ServerEvent::SessionAdded(_)));
    assert_eq!(added, ServerEvent::SessionAdded(session.clone()));

    actor.type_text(&session.id, "\r");
    watcher.event(
        |event| matches!(event, ServerEvent::SessionChanged(info) if info.title == "working"),
    );

    actor.send(ClientRequest::Resize {
        session: session.id.clone(),
        resize: Resize {
            size: GridSize::new(60, 10),
            cell_pixels: (8, 16),
        },
    });
    watcher.event(|event| {
        matches!(event, ServerEvent::SessionChanged(info) if info.size == GridSize::new(60, 10))
    });

    // The program exits: the session stays, marked as exited.
    actor.type_text(&session.id, "\r");
    watcher.event(|event| {
        matches!(
            event,
            ServerEvent::SessionChanged(info) if info.exit == Some(Exit { code: Some(4) })
        )
    });
    assert_eq!(watcher.list()[0].exit, Some(Exit { code: Some(4) }));

    actor.expect_ok(ClientRequest::CloseSession(session.id.clone()));
    let removed = watcher.event(|event| matches!(event, ServerEvent::SessionRemoved(_)));
    assert_eq!(removed, ServerEvent::SessionRemoved(session.id));
    assert_eq!(watcher.list(), []);
}

#[test]
fn bell_and_clipboard_reach_the_attached_clients_only() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut attached = directory.client();
    let mut bystander = directory.client();
    bystander.expect_ok(ClientRequest::Subscribe);

    let session = attached.create(r"read -r _; printf '\007\033]52;c;Y29waWVk\007'; exit");
    attached.attach(&session.id);
    attached.type_text(&session.id, "\r");

    assert_eq!(
        attached.event(|event| matches!(event, ServerEvent::Bell(_))),
        ServerEvent::Bell(session.id.clone())
    );
    assert_eq!(
        attached.event(|event| matches!(event, ServerEvent::ClipboardStore { .. })),
        ServerEvent::ClipboardStore {
            session: session.id.clone(),
            text: "copied".to_owned(),
        }
    );

    // The bystander hears that the program exited, and nothing of the rest.
    bystander
        .event(|event| matches!(event, ServerEvent::SessionChanged(info) if info.exit.is_some()));
    assert!(bystander.events.iter().all(|event| !matches!(
        event,
        ServerEvent::Bell(_) | ServerEvent::ClipboardStore { .. }
    )));
}

#[test]
fn closing_a_session_ends_it_for_everyone() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let mut other = directory.client();

    let session = client.create("cat");
    other.attach(&session.id);
    let mut screen = Snapshot::default();
    other.frame(&session.id, &mut screen);
    // Nothing changes on the screen: this request waits.
    let waiting = other.ask(ClientRequest::NextFrame(session.id.clone()));

    client.expect_ok(ClientRequest::CloseSession(session.id.clone()));
    assert_eq!(client.list(), []);
    assert!(
        !directory
            .0
            .host_socket(&session.id)
            .expect("a plain identifier")
            .exists()
    );

    // The request that was waiting is answered with an error.
    match other.reply_to(waiting) {
        ServerReply::Error(error) => assert_eq!(error.code, ErrorCode::NotFound),
        other => panic!("expected an error, got {other:?}"),
    }
    let error = other.expect_error(ClientRequest::Attach(session.id));
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(error.message, "there is no session 1");
}

#[test]
fn identifiers_are_never_handed_out_twice() {
    let directory = TestDir::new();
    let daemon = directory.start();
    let mut client = directory.client();

    assert_eq!(client.create("cat").id, SessionId::new("1"));
    let second = client.create("cat");
    assert_eq!(second.id, SessionId::new("2"));
    client.expect_ok(ClientRequest::CloseSession(second.id));
    assert_eq!(client.create("cat").id, SessionId::new("3"));

    // Not after a restart either, even though session 3 is closed by then.
    client.expect_ok(ClientRequest::CloseSession(SessionId::new("3")));
    drop(daemon);
    let _daemon = directory.start();
    let mut client = directory.client();
    assert_eq!(client.create("cat").id, SessionId::new("4"));
}

#[test]
fn requests_that_cannot_be_served_say_why() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let nobody = SessionId::new("42");

    let error = client.expect_error(ClientRequest::Unknown);
    assert_eq!(error.code, ErrorCode::Unsupported);

    for request in [
        ClientRequest::Attach(nobody.clone()),
        ClientRequest::NextFrame(nobody.clone()),
        ClientRequest::CloseSession(nobody.clone()),
    ] {
        let error = client.expect_error(request);
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, "there is no session 42");
    }
    // Detaching from a session one is not attached to is not an error, and
    // input for a session that does not exist is dropped.
    client.expect_ok(ClientRequest::Detach(nobody.clone()));
    client.type_text(&nobody, "lost");

    let session = client.create("cat");
    let error = client.expect_error(ClientRequest::NextFrame(session.id.clone()));
    assert_eq!(error.code, ErrorCode::Invalid);
    assert_eq!(error.message, "not attached to session 1");

    let error = client
        .try_create(CreateSession {
            program: "gypaete-no-such-program".to_owned(),
            cwd: "/".to_owned(),
            ..CreateSession::default()
        })
        .expect_err("the program does not exist");
    assert_eq!(error.code, ErrorCode::Failed);
    assert_eq!(
        error.message,
        "program not found: \"gypaete-no-such-program\""
    );

    let error = client
        .try_create(CreateSession {
            program: "cat".to_owned(),
            cwd: "relative/path".to_owned(),
            ..CreateSession::default()
        })
        .expect_err("the directory is relative");
    assert_eq!(error.code, ErrorCode::Invalid);

    // None of this disturbed the daemon.
    assert_eq!(client.list().len(), 1);
}

#[test]
fn detaching_stops_the_frames_and_attaching_again_starts_over() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    let session = client.create("cat");

    client.attach(&session.id);
    let mut screen = Snapshot::default();
    assert!(client.frame(&session.id, &mut screen));
    let waiting = client.ask(ClientRequest::NextFrame(session.id.clone()));

    // Detaching answers the request that was waiting.
    let detach = client.ask(ClientRequest::Detach(session.id.clone()));
    match client.reply_to(waiting) {
        ServerReply::Error(error) => assert_eq!(error.code, ErrorCode::Invalid),
        other => panic!("expected an error, got {other:?}"),
    }
    assert_eq!(client.reply_to(detach), ServerReply::Ok);

    client.attach(&session.id);
    assert!(
        client.frame(&session.id, &mut screen),
        "a whole screen again"
    );
}

#[test]
fn there_is_one_daemon_per_directory() {
    let directory = TestDir::new();
    let daemon = directory.start();
    assert!(matches!(
        directory.try_start(),
        Err(DaemonError::AlreadyRunning)
    ));

    // The first one is unharmed, and once it is gone another can start.
    assert_eq!(directory.client().list(), []);
    drop(daemon);
    let _daemon = directory.start();
    assert_eq!(directory.client().list(), []);
}

#[test]
fn what_dead_hosts_left_behind_is_cleaned_up() {
    let directory = TestDir::new();
    directory.0.create().expect("create the directory");
    let hosts = directory.0.hosts();

    // A socket nobody listens on any more, and files that are not ours.
    let stale = hosts.join("7.sock");
    drop(UnixListener::bind(&stale).expect("bind"));
    let foreign: [PathBuf; 2] = [hosts.join("notes.txt"), hosts.join("not a session.sock")];
    for path in &foreign {
        std::fs::write(path, "").expect("write");
    }

    let _daemon = directory.start();
    assert_eq!(directory.client().list(), []);
    assert!(!stale.exists(), "the stale socket is removed");
    for path in &foreign {
        assert!(path.exists(), "{} is left alone", path.display());
    }
}

#[test]
fn a_client_of_the_other_protocol_is_refused() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut stream = UnixStream::connect(directory.0.daemon_socket()).expect("connect");
    let result = handshake::connect(&mut stream, Protocol::Host, "a lost daemon");
    assert!(matches!(
        result,
        Err(gypaete_proto::ProtocolError::Refused(_))
    ));
    assert_eq!(directory.client().list(), []);
}

#[test]
fn a_program_that_ends_at_once_is_known_to_have_exited() {
    let directory = TestDir::new();
    let _daemon = directory.start();
    let mut client = directory.client();
    client.expect_ok(ClientRequest::Subscribe);

    // Many times over: the exit comes before, while or after the daemon
    // takes the session in, and must be heard in all three cases.
    for _ in 0..30 {
        let session = client.create("exit 5");
        let exited = |sessions: &[SessionInfo]| {
            sessions
                .iter()
                .find(|listed| listed.id == session.id)
                .expect("the session is listed")
                .exit
                == Some(Exit { code: Some(5) })
        };
        while !exited(&client.list()) {
            client.event(
                |event| matches!(event, ServerEvent::SessionChanged(info) if info.id == session.id),
            );
        }
        client.expect_ok(ClientRequest::CloseSession(session.id));
    }
}
