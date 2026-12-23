//! A real program, in a real pseudo-terminal, served by a host that runs on
//! a thread; the test plays the daemon on the other end of the socket.

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gypaete_host::{Asked, HostConfig, HostError, serve};
use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::{
    AgentEvent, AgentEventKind, Exit, HostMessage, HostRequest, Input, ProtocolError, Receiver,
    Resize, Sender, SessionId, SessionInfo, Status,
};
use gypaete_term::pty::Command;
use gypaete_term::{EmulatorConfig, GridSize, Modes, Snapshot};

/// How long a test waits for something before it is declared missing.
const PATIENCE: Duration = Duration::from_secs(20);

/// A directory that goes away with the test.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "gypaete-host-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("create the test directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A host running `script` with `sh`, on a thread.
struct TestHost {
    _directory: TempDir,
    socket: PathBuf,
    thread: Option<JoinHandle<Result<(), HostError>>>,
}

impl TestHost {
    fn start(script: &str) -> Self {
        Self::start_command(Command::new("sh").args(["-c", script])).expect("the host starts")
    }

    fn start_command(command: Command) -> Result<Self, HostError> {
        Self::start_with(command, |_| {})
    }

    /// Starts a host on a configuration that `edit` has changed.
    fn start_with(command: Command, edit: impl FnOnce(&mut HostConfig)) -> Result<Self, HostError> {
        let directory = TempDir::new();
        let socket = directory.0.join("s1.sock");
        let mut config = HostConfig {
            socket: socket.clone(),
            id: SessionId::new("s1"),
            name: "test".to_owned(),
            agent: "claude".to_owned(),
            command,
            asked: None,
            repository: String::new(),
            worktree: String::new(),
            size: GridSize::new(40, 6),
            cell_pixels: (8, 16),
            emulator: EmulatorConfig::default(),
        };
        edit(&mut config);
        let (ready, is_ready) = mpsc::channel();
        let thread = thread::spawn(move || {
            serve(config, move || {
                let _ = ready.send(());
            })
        });
        // The sender is dropped without a message when the host fails first.
        if is_ready.recv_timeout(PATIENCE).is_err() {
            return Err(thread
                .join()
                .expect("the host thread does not panic")
                .expect_err("a host that is not ready has failed"));
        }
        Ok(Self {
            _directory: directory,
            socket,
            thread: Some(thread),
        })
    }

    fn socket(&self) -> &Path {
        &self.socket
    }

    /// Waits for the host to end, which it does once told to close.
    fn join(&mut self) {
        let thread = self.thread.take().expect("joined once");
        thread
            .join()
            .expect("the host thread does not panic")
            .expect("the host ends without an error");
    }
}

/// The daemon's end of a connection to a host.
struct TestDaemon {
    requests: Sender<UnixStream, HostRequest>,
    messages: Receiver<BufReader<UnixStream>, HostMessage>,
    /// The session as the host last described it.
    info: Option<SessionInfo>,
    bells: usize,
    clipboard: Vec<String>,
}

impl TestDaemon {
    fn connect(socket: &Path) -> Self {
        let mut stream = UnixStream::connect(socket).expect("connect to the host");
        stream
            .set_read_timeout(Some(PATIENCE))
            .expect("set a read timeout");
        handshake::connect(&mut stream, Protocol::Host, "test daemon").expect("handshake");
        let reading = stream.try_clone().expect("clone the socket");
        let mut daemon = Self {
            requests: Sender::new(stream),
            messages: Receiver::new(BufReader::new(reading)),
            info: None,
            bells: 0,
            clipboard: Vec::new(),
        };
        // The host introduces the session before anything else.
        match daemon.messages.receive().expect("the first message") {
            HostMessage::Info(info) => daemon.info = Some(info),
            other => panic!("expected the session first, got {other:?}"),
        }
        daemon
    }

    fn send(&mut self, request: HostRequest) {
        self.requests.send(&request).expect("send to the host");
    }

    fn type_text(&mut self, text: &str) {
        self.send(HostRequest::Input(Input {
            bytes: text.as_bytes().to_vec(),
            report: false,
        }));
    }

    fn info(&self) -> &SessionInfo {
        self.info.as_ref().expect("the host described the session")
    }

    /// Passes on an event of the agent and waits for the status it leads to.
    fn report(&mut self, event: AgentEvent, status: Status) {
        self.send(HostRequest::AgentEvent(event));
        self.messages_until(|daemon| daemon.info().status == status);
    }

    /// Reads one message. A frame is applied to `screen` and returned as
    /// `Some(is_full)`.
    fn read(&mut self, subscription: u64, screen: &mut Snapshot) -> Option<bool> {
        match self.messages.receive() {
            Ok(HostMessage::Frame {
                subscription: for_subscription,
                frame,
            }) => {
                assert_eq!(for_subscription, subscription);
                frame.apply(screen).expect("the frame applies");
                Some(frame.is_full())
            }
            Ok(HostMessage::Info(info)) => {
                self.info = Some(info);
                None
            }
            Ok(HostMessage::Bell) => {
                self.bells += 1;
                None
            }
            Ok(HostMessage::ClipboardStore(text)) => {
                self.clipboard.push(text);
                None
            }
            Ok(HostMessage::Unknown) => None,
            Err(error) => panic!(
                "no message from the host ({error}); the screen shows:\n{}",
                screen.text()
            ),
        }
    }

    /// Asks for the next frame of `subscription` and waits for it.
    fn frame(&mut self, subscription: u64, screen: &mut Snapshot) -> bool {
        self.send(HostRequest::NextFrame { subscription });
        loop {
            if let Some(full) = self.read(subscription, screen) {
                return full;
            }
        }
    }

    /// Keeps asking for frames until `done` holds for the screen.
    fn frames_until(
        &mut self,
        subscription: u64,
        screen: &mut Snapshot,
        done: impl Fn(&Snapshot) -> bool,
    ) {
        while !done(screen) {
            self.frame(subscription, screen);
        }
    }

    /// Reads messages until `done` holds for what the host reported.
    fn messages_until(&mut self, done: impl Fn(&TestDaemon) -> bool) {
        let mut unused = Snapshot::default();
        while !done(self) {
            assert_eq!(self.read(0, &mut unused), None, "no frame was asked for");
        }
    }
}

#[test]
fn a_daemon_gets_the_session_then_its_screen() {
    let host = TestHost::start(r"printf 'hello\r\n'; read -r _");
    let mut daemon = TestDaemon::connect(host.socket());

    let info = daemon.info().clone();
    assert_eq!(info.id, SessionId::new("s1"));
    assert_eq!(info.name, "test");
    assert_eq!(info.program, "sh");
    assert_eq!(info.args[0], "-c");
    assert_eq!(info.size, GridSize::new(40, 6));
    assert_eq!(info.exit, None);
    assert_ne!(info.pid, 0);
    assert_eq!((info.repository.as_str(), info.worktree.as_str()), ("", ""));

    let mut screen = Snapshot::default();
    assert!(daemon.frame(1, &mut screen), "the first frame is full");
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "hello");
    assert_eq!(screen.size, GridSize::new(40, 6));
}

#[test]
fn a_session_is_described_by_what_was_asked_and_where() {
    // What runs is not what was asked: something else starts it.
    let command = Command::new("sh").args(["-c", "exec cat"]);
    let host = TestHost::start_with(command.clone(), |config| {
        config.asked = Some(Asked {
            program: Some("claude".into()),
            args: vec!["--continue".into()],
        });
        config.repository = "gypaete".to_owned();
        config.worktree = "fix-scroll".to_owned();
    })
    .expect("the host starts");
    let daemon = TestDaemon::connect(host.socket());
    let info = daemon.info();
    assert_eq!(info.program, "claude");
    assert_eq!(info.args, ["--continue"]);
    assert_eq!(info.repository, "gypaete");
    assert_eq!(info.worktree, "fix-scroll");

    // The shell of the user can be what was asked.
    let host = TestHost::start_with(command, |config| config.asked = Some(Asked::default()))
        .expect("the host starts");
    let daemon = TestDaemon::connect(host.socket());
    let info = daemon.info();
    assert_ne!(info.program, "sh");
    assert!(!info.program.is_empty());
    assert!(info.args.is_empty());
}

#[test]
fn input_reaches_the_program_and_comes_back_as_changed_rows() {
    let host = TestHost::start("cat");
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    assert!(daemon.frame(1, &mut screen));

    // Nothing has changed: this request waits. Typing is what answers it,
    // with the row the terminal echoed the text on.
    daemon.send(HostRequest::NextFrame { subscription: 1 });
    daemon.type_text("abc");
    let full = loop {
        if let Some(full) = daemon.read(1, &mut screen) {
            break full;
        }
    };
    assert!(!full, "only what changed is sent");
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "abc");
}

#[test]
fn the_terminal_survives_the_daemon() {
    // What a full-screen agent does: set its modes once, when it starts, then
    // print far more than a screen.
    let host = TestHost::start(concat!(
        r"printf '\033[?1049h\033[?1000h\033[?1006h\033[?2004h'; ",
        r"i=0; while [ $i -lt 3000 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"printf '\033[1;32mdone\033[0m'; read -r _; printf '\r\nbye'; read -r _",
    ));

    let mut before = Snapshot::default();
    {
        let mut daemon = TestDaemon::connect(host.socket());
        daemon.frames_until(1, &mut before, |screen| screen.row_text(5) == "done");
        // The daemon goes away here.
    }

    // The program keeps running without a daemon, and the next one finds
    // the terminal exactly as it was, modes included.
    let mut daemon = TestDaemon::connect(host.socket());
    assert_eq!(daemon.info().exit, None);
    let mut after = Snapshot::default();
    assert!(daemon.frame(1, &mut after));
    assert_eq!(after, before);
    assert!(after.modes.contains(
        Modes::ALT_SCREEN | Modes::MOUSE_CLICK | Modes::MOUSE_SGR | Modes::BRACKETED_PASTE
    ));

    daemon.type_text("\r");
    daemon.frames_until(1, &mut after, |screen| screen.row_text(5) == "bye");
}

#[test]
fn a_second_daemon_takes_over_from_the_first() {
    let host = TestHost::start("cat");
    let mut first = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    first.frame(1, &mut screen);

    let mut second = TestDaemon::connect(host.socket());
    second.type_text("hi");
    let mut screen = Snapshot::default();
    second.frames_until(7, &mut screen, |screen| screen.row_text(0) == "hi");

    // The first connection was closed by the host.
    assert!(matches!(
        first.messages.receive(),
        Err(ProtocolError::Closed | ProtocolError::Io(_))
    ));
}

#[test]
fn each_subscription_gets_its_own_frames() {
    let host = TestHost::start("cat");
    let mut daemon = TestDaemon::connect(host.socket());

    let mut first = Snapshot::default();
    assert!(daemon.frame(1, &mut first));
    daemon.type_text("abc");
    daemon.frames_until(1, &mut first, |screen| screen.row_text(0) == "abc");

    // A client that attaches later starts with a whole screen, whatever the
    // first one already received.
    let mut second = Snapshot::default();
    assert!(daemon.frame(2, &mut second));
    assert_eq!(second, first);

    // Forgetting a subscription makes the next request start over.
    daemon.send(HostRequest::Unsubscribe { subscription: 1 });
    assert!(daemon.frame(1, &mut first));
}

#[test]
fn a_resize_reaches_the_program_and_the_daemon() {
    let host = TestHost::start("read -r _; stty size; read -r _");
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frame(1, &mut screen);

    daemon.send(HostRequest::Resize(Resize {
        size: GridSize::new(50, 10),
        cell_pixels: (8, 16),
    }));
    daemon.frames_until(1, &mut screen, |screen| {
        screen.size == GridSize::new(50, 10)
    });
    // The program, asked after the fact, reports the new size.
    daemon.type_text("\r");
    daemon.frames_until(1, &mut screen, |screen| screen.text().contains("10 50"));
    assert_eq!(daemon.info().size, GridSize::new(50, 10));
}

#[test]
fn scrolling_moves_the_view_for_everyone() {
    let host = TestHost::start(concat!(
        r"i=1; while [ $i -le 30 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"cat",
    ));
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(4) == "line 30");

    daemon.send(HostRequest::Scroll { lines: 3 });
    daemon.frames_until(1, &mut screen, |screen| screen.display_offset == 3);
    assert_eq!(screen.row_text(4), "line 27");

    // Another client sees the same lines.
    let mut other = Snapshot::default();
    daemon.frame(2, &mut other);
    assert_eq!(other.display_offset, 3);

    // Typing brings the view back to the bottom.
    daemon.type_text("x");
    daemon.frames_until(1, &mut screen, |screen| {
        screen.display_offset == 0 && screen.row_text(5) == "x"
    });
}

#[test]
fn title_bell_and_clipboard_are_passed_on() {
    // The program waits for a key: a bell that rings while no daemon is
    // connected is heard by nobody, and that is not what is tested here.
    let host = TestHost::start(
        r"read -r _; printf '\033]2;my title\007\007\033]52;c;Y29waWVk\007'; read -r _",
    );
    let mut daemon = TestDaemon::connect(host.socket());
    daemon.type_text("\r");
    daemon.messages_until(|daemon| {
        daemon.info().title == "my title" && daemon.bells > 0 && !daemon.clipboard.is_empty()
    });
    assert_eq!(daemon.clipboard, ["copied"]);
}

#[test]
fn an_exit_is_reported_and_the_last_screen_stays() {
    let mut host = TestHost::start(r"printf 'last words'; exit 3");
    let mut daemon = TestDaemon::connect(host.socket());
    daemon.messages_until(|daemon| daemon.info().exit.is_some());
    assert_eq!(daemon.info().exit, Some(Exit { code: Some(3) }));

    // The host is still there, with what the program left on the screen.
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "last words");

    // A daemon that connects after the exit learns about it too.
    let late = TestDaemon::connect(host.socket());
    assert_eq!(late.info().exit, Some(Exit { code: Some(3) }));

    let mut daemon = late;
    daemon.send(HostRequest::Close);
    host.join();
    assert!(!host.socket().exists(), "the socket is removed");
}

#[test]
fn the_status_follows_what_the_agent_reports() {
    let host = TestHost::start("cat");
    let mut daemon = TestDaemon::connect(host.socket());
    assert_eq!(daemon.info().agent, "claude");
    assert_eq!(daemon.info().status, Status::None);
    assert_eq!(daemon.info().status_unix_ms, 0);

    daemon.report(AgentEvent::new(AgentEventKind::Started), Status::Idle);
    let since = daemon.info().status_unix_ms;
    assert!(since >= daemon.info().created_unix_ms);

    daemon.report(
        AgentEvent::new(AgentEventKind::TurnStarted),
        Status::Working,
    );
    daemon.report(
        AgentEvent::new(AgentEventKind::Blocked).detail("Bash:\n  run the tests"),
        Status::Waiting,
    );
    assert_eq!(daemon.info().status_detail, "Bash: run the tests");
    daemon.report(AgentEvent::new(AgentEventKind::Unblocked), Status::Working);
    assert_eq!(daemon.info().status_detail, "");
    daemon.report(
        AgentEvent::new(AgentEventKind::TurnEnded).detail("All tests pass."),
        Status::Done,
    );
    assert_eq!(daemon.info().status_detail, "All tests pass.");
    assert!(daemon.info().status_unix_ms >= since);
}

#[test]
fn the_status_survives_the_daemon() {
    let host = TestHost::start("cat");
    {
        let mut daemon = TestDaemon::connect(host.socket());
        daemon.report(
            AgentEvent::new(AgentEventKind::TurnStarted),
            Status::Working,
        );
        daemon.report(
            AgentEvent::new(AgentEventKind::Blocked).detail("Which color do you prefer?"),
            Status::Waiting,
        );
        // The daemon goes away here.
    }

    let daemon = TestDaemon::connect(host.socket());
    assert_eq!(daemon.info().status, Status::Waiting);
    assert_eq!(daemon.info().status_detail, "Which color do you prefer?");
}

#[test]
fn the_status_ends_with_the_program() {
    let host = TestHost::start("read -r _");
    let mut daemon = TestDaemon::connect(host.socket());
    daemon.report(
        AgentEvent::new(AgentEventKind::TurnStarted),
        Status::Working,
    );

    // The program ends without a word, as a killed agent would.
    daemon.type_text("\r");
    daemon.messages_until(|daemon| daemon.info().exit.is_some());
    assert_eq!(daemon.info().status, Status::None);

    // What arrives late changes nothing.
    daemon.send(HostRequest::AgentEvent(AgentEvent::new(
        AgentEventKind::TurnStarted,
    )));
    let late = TestDaemon::connect(host.socket());
    assert_eq!(late.info().status, Status::None);
}

#[test]
fn closing_hangs_up_on_a_running_program() {
    let directory = TempDir::new();
    let marker = directory.0.join("hung-up");
    let mut host = TestHost::start(&format!(
        "trap 'touch {}; exit' HUP; printf ready; while :; do sleep 1; done",
        marker.display()
    ));
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "ready");

    daemon.send(HostRequest::Close);
    host.join();
    // The program is told asynchronously: give it the time to notice.
    let mut waited = Duration::ZERO;
    while !marker.exists() && waited < PATIENCE {
        thread::sleep(Duration::from_millis(10));
        waited += Duration::from_millis(10);
    }
    assert!(marker.exists(), "the program received a hang-up");
}

#[test]
fn a_program_that_cannot_start_is_an_error_before_ready() {
    let result = TestHost::start_command(Command::new("gypaete-no-such-program"));
    let Err(error) = result else {
        panic!("the host started");
    };
    assert_eq!(
        error.to_string(),
        "program not found: \"gypaete-no-such-program\""
    );
}

#[test]
fn a_client_of_the_other_protocol_is_refused() {
    let host = TestHost::start("cat");
    let mut stream = UnixStream::connect(host.socket()).expect("connect");
    let result = handshake::connect(&mut stream, Protocol::Client, "a lost client");
    assert!(matches!(result, Err(ProtocolError::Refused(_))));

    // The host is unharmed.
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    assert!(daemon.frame(1, &mut screen));
}

#[test]
fn a_host_ends_even_if_its_socket_was_removed() {
    let mut host = TestHost::start("cat");
    let mut daemon = TestDaemon::connect(host.socket());
    // Runtime directories get cleaned, when their user logs out for one. The
    // host cannot reach its own socket any more, and must end all the same.
    std::fs::remove_file(host.socket()).expect("remove the socket");
    daemon.send(HostRequest::Close);
    host.join();
}
