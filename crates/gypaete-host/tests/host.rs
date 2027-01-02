//! A real program, in a real pseudo-terminal, served by a host that runs on
//! a thread; the test plays the daemon on the other end of the socket.

use std::io::BufReader;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gypaete_host::{Asked, Conversing, Ender, HostConfig, HostError, serve};
use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::{
    AgentChoice, AgentEvent, AgentEventKind, ConversationReply, ConversationRequest,
    ConversationState, Entry, EntryKind, Exit, HostMessage, HostRequest, Input, NoticeKind,
    ProtocolError, ReadLines, Receiver, Resize, Say, Sender, SessionId, SessionInfo, Status,
};
use gypaete_term::pty::Command;
use gypaete_term::{EmulatorConfig, GridSize, Modes, Palette, Snapshot};

/// How long a test waits for something before it is declared missing.
const PATIENCE: Duration = Duration::from_secs(20);

/// Held while a host starts its program. A terminal is open for a moment
/// before it is kept from the programs that are started: that of another host
/// of this process would hold it, and its end never be seen. Outside of the
/// tests each host is a process of its own, which starts one program.
static STARTING: Mutex<()> = Mutex::new(());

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
    /// What ends the host as a signal to its process does.
    ender: Ender,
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
            build: String::new(),
            terminal_file: None,
            conversation: None,
        };
        edit(&mut config);
        let (ready, is_ready) = mpsc::channel();
        let _one_at_a_time = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let thread = thread::spawn(move || {
            serve(config, move |ender| {
                let _ = ready.send(ender);
            })
        });
        // The sender is dropped without a message when the host fails first.
        let Ok(ender) = is_ready.recv_timeout(PATIENCE) else {
            return Err(thread
                .join()
                .expect("the host thread does not panic")
                .expect_err("a host that is not ready has failed"));
        };
        Ok(Self {
            _directory: directory,
            socket,
            ender,
            thread: Some(thread),
        })
    }

    /// Starts a host that keeps what its terminal shows in `file`, and
    /// starts from what is there.
    fn start_keeping(script: &str, file: &Path) -> Self {
        let file = file.to_owned();
        Self::start_with(Command::new("sh").args(["-c", script]), move |config| {
            config.terminal_file = Some(file);
        })
        .expect("the host starts")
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
            HostMessage::Info(info) => daemon.info = Some(*info),
            other => panic!("expected the session first, got {other:?}"),
        }
        daemon
    }

    fn send(&mut self, request: HostRequest) {
        self.requests.send(&request).expect("send to the host");
    }

    /// Types as the first client does.
    fn type_text(&mut self, text: &str) {
        self.type_as(1, text);
    }

    /// Types as the client of `subscription` does.
    fn type_as(&mut self, subscription: u64, text: &str) {
        self.send(HostRequest::Input {
            subscription,
            input: Input {
                bytes: text.as_bytes().to_vec(),
                report: false,
            },
        });
    }

    fn scroll(&mut self, subscription: u64, lines: i32) {
        self.send(HostRequest::Scroll {
            subscription,
            lines,
        });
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
                self.info = Some(*info);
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
            Ok(HostMessage::Lines { .. }) => panic!("no lines were asked for"),
            Ok(HostMessage::Conversation { .. }) => panic!("nothing was asked of it"),
            Ok(HostMessage::Usage(_) | HostMessage::Unknown) => None,
            Err(error) => panic!(
                "no message from the host ({error}); the screen shows:\n{}",
                screen.text()
            ),
        }
    }

    /// Asks for the text of lines, and waits for it.
    fn lines(&mut self, subscription: u64, read: ReadLines) -> Vec<String> {
        self.send(HostRequest::ReadLines { subscription, read });
        loop {
            match self.messages.receive().expect("a message from the host") {
                HostMessage::Lines {
                    subscription: for_subscription,
                    lines,
                } => {
                    assert_eq!(for_subscription, subscription);
                    return lines
                        .iter()
                        .map(|line| line.cells.iter().collect())
                        .collect();
                }
                HostMessage::Info(info) => self.info = Some(*info),
                other => panic!("expected lines, got {other:?}"),
            }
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
fn each_client_has_its_own_colors() {
    let host = TestHost::start(
        r#"printf '\033[31mred'; read -r _; stty -echo -icanon min 24 time 10; \
           printf '\033]11;?\007'; answer=$(dd bs=24 count=1 2>/dev/null | tr -d '\033\007'); \
           printf '\r\n%s' "$answer"; read -r _"#,
    );
    let mut daemon = TestDaemon::connect(host.socket());
    let of = |palette: &Palette| (palette.background, palette.ansi[1]);
    let shown = |screen: &Snapshot| (screen.background, screen.row(0)[0].fg);

    // One says nothing of its colors and gets those of the host.
    let mut plain = Snapshot::default();
    daemon.frames_until(1, &mut plain, |screen| screen.row_text(0) == "red");
    assert_eq!(shown(&plain), of(&Palette::default()));

    // Two others say theirs before their first frame, and share nothing.
    let (mut light, mut dark) = (Snapshot::default(), Snapshot::default());
    for (subscription, palette, screen) in [
        (2, Palette::porphyry(), &mut dark),
        (3, Palette::marble(), &mut light),
    ] {
        daemon.send(HostRequest::SetPalette {
            subscription,
            palette: palette.clone(),
        });
        assert!(daemon.frame(subscription, screen));
        assert_eq!(shown(screen), of(&palette));
    }

    // Another palette is a new frame, with nothing new from the program,
    // and only for whoever asked for it.
    daemon.send(HostRequest::SetPalette {
        subscription: 2,
        palette: Palette::marble(),
    });
    daemon.frame(2, &mut dark);
    assert_eq!(shown(&dark), of(&Palette::marble()));

    // The program is told the colors that were given last.
    daemon.type_as(2, "\n");
    daemon.frames_until(2, &mut dark, |screen| {
        screen.text().contains("fafa/f7f7/f4f4")
    });
}

#[test]
fn a_program_that_asked_to_be_is_told_when_the_colors_change() {
    let host = TestHost::start(
        r#"stty -echo -icanon min 9 time 0; printf '\033[?2031hready'; \
           while answer=$(dd bs=9 count=1 2>/dev/null | tr -d '\033'); do \
           printf '\r\n%s' "$answer"; done"#,
    );
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "ready");
    // The host starts dark: another dark palette is another palette too.
    for (row, palette, told) in [
        (1, Palette::marble(), "[?997;2n"),
        (2, Palette::porphyry(), "[?997;1n"),
    ] {
        daemon.send(HostRequest::SetPalette {
            subscription: 1,
            palette,
        });
        daemon.frames_until(1, &mut screen, |screen| screen.row_text(row) == told);
    }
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
fn a_host_tells_the_daemon_which_build_it_is() {
    let command = Command::new("sh").args(["-c", "exec cat"]);
    let host = TestHost::start_with(command.clone(), |config| {
        config.build = "build 7".to_owned();
    })
    .expect("the host starts");
    let mut stream = UnixStream::connect(host.socket()).expect("connect");
    let told = handshake::connect(&mut stream, Protocol::Host, "test daemon").expect("handshake");
    assert_eq!(told.build, "build 7");
    assert!(told.replaced.is_empty());
    // Whether that is another build than the daemon is for the daemon to
    // say: the host leaves it unsaid.
    let daemon = TestDaemon::connect(host.socket());
    assert!(!daemon.info().host_is_another_build);

    // A host that was not told which build it is tells none.
    let host = TestHost::start_with(command, |_| {}).expect("the host starts");
    let mut stream = UnixStream::connect(host.socket()).expect("connect");
    let told = handshake::connect(&mut stream, Protocol::Host, "test daemon").expect("handshake");
    assert_eq!(told.build, "");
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
fn a_daemon_that_is_slow_to_introduce_itself_does_not_replace_a_later_one() {
    let host = TestHost::start("cat");
    let mut slow = UnixStream::connect(host.socket()).expect("connect");
    let mut daemon = TestDaemon::connect(host.socket());

    handshake::connect(&mut slow, Protocol::Host, "slow daemon").expect("handshake");
    slow.set_read_timeout(Some(PATIENCE))
        .expect("set a read timeout");
    let mut messages = Receiver::<_, HostMessage>::new(BufReader::new(slow));
    assert!(matches!(
        messages.receive(),
        Err(ProtocolError::Closed | ProtocolError::Io(_))
    ));

    // The one that came last is still served.
    let mut screen = Snapshot::default();
    assert!(daemon.frame(1, &mut screen));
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

/// Prints thirty lines, then repeats what it is given: a line that is typed
/// adds two, the one the terminal echoes and the one that comes back.
const THIRTY_LINES: &str = concat!(
    r"i=1; while [ $i -le 30 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
    r"cat",
);

/// The lines of a screen that has six rows, the one of the cursor left out.
fn shown(screen: &Snapshot) -> Vec<String> {
    (0..5).map(|row| screen.row_text(row)).collect()
}

#[test]
fn each_client_scrolls_its_own_view() {
    let host = TestHost::start(THIRTY_LINES);
    let mut daemon = TestDaemon::connect(host.socket());
    let (mut first, mut second) = (Snapshot::default(), Snapshot::default());
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "line 30");
    daemon.frames_until(2, &mut second, |screen| screen.row_text(4) == "line 30");

    daemon.scroll(1, 3);
    daemon.frames_until(1, &mut first, |screen| screen.display_offset == 3);
    assert_eq!(first.row_text(4), "line 27");

    // The other client stays where it was, and what it types does not
    // bring the first one back.
    daemon.type_as(2, "a\r");
    daemon.frames_until(2, &mut second, |screen| {
        screen.row_text(3) == "a" && screen.row_text(4) == "a"
    });
    assert_eq!(second.display_offset, 0);
    assert_eq!(second.row_text(2), "line 30");

    // The first one is still on the lines it showed, two lines further
    // from the bottom.
    let before = shown(&first);
    daemon.frames_until(1, &mut first, |screen| screen.display_offset == 5);
    assert_eq!(shown(&first), before);

    // Both scrolled back, each at its own place.
    daemon.scroll(2, 2);
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 2);
    assert_eq!(second.row_text(4), "line 30");

    // What a client types brings its own view back, and no other.
    daemon.type_text("b\r");
    daemon.frames_until(1, &mut first, |screen| {
        screen.display_offset == 0 && screen.row_text(3) == "b" && screen.row_text(4) == "b"
    });
    let before = shown(&second);
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 4);
    assert_eq!(shown(&second), before);

    // A client that comes later starts at the bottom.
    let mut third = Snapshot::default();
    assert!(daemon.frame(3, &mut third));
    assert_eq!(third.display_offset, 0);
    assert_eq!(third.row_text(4), "b");
}

#[test]
fn a_client_reads_lines_its_screen_does_not_show() {
    let host = TestHost::start(THIRTY_LINES);
    let mut daemon = TestDaemon::connect(host.socket());
    let (mut first, mut second) = (Snapshot::default(), Snapshot::default());
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "line 30");
    daemon.scroll(2, 10);
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 10);

    // Each is told which lines it is shown, in the same numbers.
    let bottom = first.lines.expect("lines have numbers");
    let back = second.lines.expect("lines have numbers");
    assert_eq!(bottom.numbering, back.numbering);
    assert_eq!(bottom.first, back.first + 10);
    assert_eq!(bottom.oldest, 0);

    let read = |first, count| ReadLines {
        numbering: bottom.numbering,
        first,
        count,
    };
    // From the history to the screen of the program, whoever asks.
    let all = daemon.lines(2, read(0, 1000));
    let expected: Vec<String> = (1..=30).map(|line| format!("line {line}")).collect();
    assert_eq!(all[..30], expected);
    assert_eq!(all.len(), bottom.first as usize + 6);
    assert_eq!(daemon.lines(1, read(3, 2)), ["line 4", "line 5"]);
    // Neither view moved.
    daemon.type_text("a\r");
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "a");
    assert_eq!(first.display_offset, 0);

    // What is not there, or no longer is.
    assert_eq!(daemon.lines(1, read(500, 1)), Vec::<String>::new());
    let mut over = read(0, 1);
    over.numbering += 1;
    assert_eq!(daemon.lines(1, over), Vec::<String>::new());
}

#[test]
fn a_view_goes_no_further_than_the_history() {
    let host = TestHost::start_with(Command::new("sh").args(["-c", THIRTY_LINES]), |config| {
        config.emulator.scrollback_lines = 8;
    })
    .expect("the host starts");
    let mut daemon = TestDaemon::connect(host.socket());
    let (mut first, mut second) = (Snapshot::default(), Snapshot::default());
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "line 30");
    daemon.frames_until(2, &mut second, |screen| screen.row_text(4) == "line 30");

    // As far back as it goes: the oldest of the eight lines that are kept.
    daemon.scroll(1, 100);
    daemon.frames_until(1, &mut first, |screen| screen.display_offset == 8);
    assert_eq!(first.row_text(0), "line 18");
    daemon.scroll(2, 3);
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 3);
    assert_eq!(second.row_text(0), "line 23");

    // Two more lines, typed by a client that looks at neither view. The
    // first view cannot follow its lines, which are forgotten; the second
    // one does.
    daemon.type_as(3, "a\r");
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 5);
    assert_eq!(second.row_text(0), "line 23");
    daemon.frames_until(1, &mut first, |screen| screen.row_text(0) == "line 20");
    assert_eq!(first.display_offset, 8);

    // Enough lines for the second one to reach the start of the history
    // too: both show the same lines.
    daemon.type_as(3, "b\rc\r");
    daemon.frames_until(2, &mut second, |screen| screen.row_text(0) == "line 24");
    daemon.frames_until(1, &mut first, |screen| screen.row_text(0) == "line 24");
    assert_eq!(second.display_offset, 8);
    assert_eq!(first, second);

    // Forward again, and no further than the bottom. The other view stays
    // at the start of the history.
    daemon.scroll(1, -100);
    daemon.frames_until(1, &mut first, |screen| screen.display_offset == 0);
    assert_eq!(first.row_text(4), "c");
    daemon.type_as(3, "d\r");
    daemon.frames_until(2, &mut second, |screen| screen.row_text(0) == "line 26");
    assert_eq!(second.display_offset, 8);
}

#[test]
fn views_keep_their_lines_when_the_screen_gets_shorter() {
    let host = TestHost::start(THIRTY_LINES);
    let mut daemon = TestDaemon::connect(host.socket());
    let (mut first, mut second) = (Snapshot::default(), Snapshot::default());
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "line 30");
    daemon.frames_until(2, &mut second, |screen| screen.row_text(4) == "line 30");
    daemon.scroll(1, 3);
    daemon.frames_until(1, &mut first, |screen| screen.display_offset == 3);
    daemon.scroll(2, 1);
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 1);
    assert_eq!(first.row_text(0), "line 23");
    assert_eq!(second.row_text(0), "line 25");

    // Two rows less: two more lines are below each view, which starts on
    // the line it started on.
    let shorter = GridSize::new(40, 4);
    daemon.send(HostRequest::Resize(Resize {
        size: shorter,
        cell_pixels: (8, 16),
    }));
    daemon.frames_until(1, &mut first, |screen| screen.size == shorter);
    daemon.frames_until(2, &mut second, |screen| screen.size == shorter);
    assert_eq!(
        (first.display_offset, first.row_text(0).as_str()),
        (5, "line 23")
    );
    assert_eq!(
        (second.display_offset, second.row_text(0).as_str()),
        (3, "line 25")
    );
}

#[test]
fn a_screen_without_history_is_shown_as_it_is() {
    let host = TestHost::start(concat!(
        r"i=1; while [ $i -le 30 ]; do printf 'line %s\r\n' $i; i=$((i + 1)); done; ",
        r"read -r _; printf '\033[?1049hfull screen'; read -r _; printf '\033[?1049l'; cat",
    ));
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(4) == "line 30");
    daemon.scroll(1, 3);
    daemon.frames_until(1, &mut screen, |screen| screen.display_offset == 3);

    // The program takes the whole screen, as an editor does: there is no
    // history to look at there, and the view shows what the program draws.
    // The line is typed by a client that looks at no view.
    daemon.type_as(2, "\r");
    daemon.frames_until(1, &mut screen, |screen| {
        screen.text().contains("full screen")
    });
    assert_eq!(screen.display_offset, 0);
    assert!(!screen.text().contains("line"), "{}", screen.text());

    // It gives the screen back: the view is at the bottom, and scrolls.
    daemon.type_as(2, "\r");
    daemon.frames_until(1, &mut screen, |screen| screen.text().contains("line 30"));
    assert_eq!(screen.display_offset, 0);
    daemon.scroll(1, 2);
    daemon.frames_until(1, &mut screen, |screen| screen.display_offset == 2);
}

#[test]
fn the_views_go_with_the_daemon_that_made_them() {
    let host = TestHost::start(THIRTY_LINES);
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(4) == "line 30");
    daemon.scroll(1, 3);
    daemon.frames_until(1, &mut screen, |screen| screen.display_offset == 3);

    // The next daemon numbers its clients as it likes: the one it calls
    // the first starts at the bottom, and scrolls from there.
    let mut next = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    assert!(next.frame(1, &mut screen));
    assert_eq!(screen.display_offset, 0);
    assert_eq!(screen.row_text(4), "line 30");
    next.scroll(1, 2);
    next.frames_until(1, &mut screen, |screen| screen.display_offset == 2);
    assert_eq!(screen.row_text(4), "line 28");
}

#[test]
fn a_daemon_that_does_not_say_who_scrolls_moves_every_view() {
    let host = TestHost::start(THIRTY_LINES);
    let mut daemon = TestDaemon::connect(host.socket());
    let (mut first, mut second) = (Snapshot::default(), Snapshot::default());
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "line 30");
    daemon.frames_until(2, &mut second, |screen| screen.row_text(4) == "line 30");

    // What a daemon sends that was built when the clients shared one view.
    daemon.scroll(0, 3);
    daemon.frames_until(1, &mut first, |screen| screen.display_offset == 3);
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 3);
    assert_eq!(first, second);

    daemon.type_as(0, "x");
    daemon.frames_until(1, &mut first, |screen| {
        screen.display_offset == 0 && screen.row_text(5) == "x"
    });
    daemon.frames_until(2, &mut second, |screen| screen.display_offset == 0);
    assert_eq!(first, second);
}

#[test]
fn a_client_scrolls_before_its_first_frame() {
    let host = TestHost::start(THIRTY_LINES);
    let mut daemon = TestDaemon::connect(host.socket());
    let mut first = Snapshot::default();
    daemon.frames_until(1, &mut first, |screen| screen.row_text(4) == "line 30");

    daemon.scroll(2, 4);
    let mut second = Snapshot::default();
    assert!(daemon.frame(2, &mut second), "its first frame is whole");
    assert_eq!(second.display_offset, 4);
    assert_eq!(second.row_text(4), "line 26");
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
fn what_the_terminal_shows_is_kept_for_the_next_host_of_the_session() {
    use std::os::unix::fs::PermissionsExt as _;

    let kept = TempDir::new();
    // In a directory that is not there yet, as that of a first session.
    let file = kept.0.join("sessions").join("s1.terminal");
    let mut host = TestHost::start_keeping(
        r"printf '\033[32mgreen\033[0m\r\nsecond line\r\n'; read -r _",
        &file,
    );
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(1) == "second line");
    let green = screen.row(0)[0].fg;
    assert_ne!(green, screen.row(1)[0].fg, "the first line has a color");
    assert!(!file.exists(), "nothing is kept of a session that runs");

    daemon.send(HostRequest::Close);
    host.join();
    let contents = std::fs::read_to_string(&file).expect("the terminal was kept");
    assert!(contents.contains("green"), "{contents:?}");
    assert!(contents.ends_with("second line\r\n"), "{contents:?}");
    let mode = std::fs::metadata(&file)
        .expect("the file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "what a terminal shows is private");
    let beside: Vec<_> = std::fs::read_dir(file.parent().expect("a directory"))
        .expect("the directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(beside, ["s1.terminal"], "nothing is left beside the file");

    // The next host shows it before what its own program writes.
    let host = TestHost::start_keeping(r"printf 'again\r\n'; read -r _", &file);
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(2) == "again");
    assert_eq!(screen.row_text(0), "green");
    assert_eq!(screen.row(0)[0].fg, green);
    assert_eq!(screen.row_text(1), "second line");
}

#[test]
fn a_host_that_is_told_to_end_keeps_its_terminal() {
    let kept = TempDir::new();
    let file = kept.0.join("s1.terminal");
    let mut host = TestHost::start_keeping(r"printf 'before the end\r\n'; read -r _", &file);
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| {
        screen.row_text(0) == "before the end"
    });

    // As the process of a host does when it is told to terminate.
    host.ender.end();
    host.join();
    assert_eq!(
        std::fs::read_to_string(&file).expect("the terminal was kept"),
        "before the end\r\n"
    );
    // Ending a host that has ended is nothing.
    host.ender.end();
}

#[test]
fn a_host_without_a_file_keeps_nothing_and_one_starts_whatever_the_file_is() {
    let mut host = TestHost::start(r"printf 'shown\r\n'; read -r _");
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "shown");
    host.ender.end();
    host.join();

    // A file that cannot be read, here a directory, starts a session with
    // nothing; that it cannot be written either does not keep it running.
    let kept = TempDir::new();
    let mut host = TestHost::start_keeping(r"printf 'shown\r\n'; read -r _", &kept.0);
    let mut daemon = TestDaemon::connect(host.socket());
    let mut screen = Snapshot::default();
    daemon.frames_until(1, &mut screen, |screen| screen.row_text(0) == "shown");
    daemon.send(HostRequest::Close);
    host.join();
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

/// An agent without its terminal: it answers what it can do, then says again
/// each message it is given, and ends when it is given none any more. It
/// knows nothing of JSON, which it takes apart as it comes.
const AGENT: &str = r#"
echo "[set up]"
while read -r line; do
  case $line in
    *'"initialize"'*)
      echo '{"type":"control_response","response":{"request_id":"gypaete-1","response":{}}}';;
    *'"type":"user"'*)
      uuid=${line##*'"uuid":"'}; uuid=${uuid%%'"'*}
      echo '{"type":"command_lifecycle","command_uuid":"'$uuid'","state":"started"}'
      echo '{"type":"stream_event","event":{"type":"message_start"}}'
      for word in One two three; do
        echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"text":"'$word' "}}}'
      done
      echo '{"type":"assistant","message":{"content":[{"type":"text","text":"One two three."}]}}'
      echo '{"type":"result","num_turns":1,"is_error":false}';;
    *'"interrupt"'*) echo "it is broken" >&2; exit 3;;
  esac
done
"#;

impl TestDaemon {
    /// Asks something of the conversation, and waits for the answer.
    fn converse(&mut self, ticket: u64, request: ConversationRequest) -> ConversationReply {
        self.send(HostRequest::Conversation {
            subscription: 1,
            ticket,
            request,
        });
        loop {
            match self.messages.receive().expect("a message from the host") {
                HostMessage::Conversation {
                    subscription,
                    ticket: answered,
                    reply,
                } => {
                    assert_eq!((subscription, answered), (1, ticket));
                    return reply;
                }
                HostMessage::Info(info) => self.info = Some(*info),
                HostMessage::Usage(_) => {}
                other => panic!("expected an answer, got {other:?}"),
            }
        }
    }

    /// Asks for what is new until `done` holds for the state, and returns
    /// the entries as they then are.
    fn entries_until(&mut self, done: impl Fn(&ConversationState, &[Entry]) -> bool) -> Vec<Entry> {
        let (mut run, mut seen) = (0, 0);
        let mut entries: Vec<Entry> = Vec::new();
        let mut state = ConversationState::default();
        for ticket in 1.. {
            let request = ConversationRequest::Next { run, seen };
            let ConversationReply::Update(update) = self.converse(ticket, request) else {
                panic!("expected an update");
            };
            (run, seen) = (update.run, update.number);
            if update.whole {
                entries.clear();
            }
            for entry in update.entries {
                match entries.iter_mut().find(|known| known.id == entry.id) {
                    Some(known) => *known = entry,
                    None => entries.push(entry),
                }
            }
            for added in update.added {
                let known = entries.iter_mut().find(|known| known.id == added.entry);
                let Some(EntryKind::Words { text, .. }) = known.map(|known| &mut known.what) else {
                    panic!("added to what is not there");
                };
                assert_eq!(text.len() as u64, added.at, "nothing is missing before it");
                text.push_str(&added.text);
            }
            state = update.state.unwrap_or(state);
            if done(&state, &entries) {
                break;
            }
        }
        entries
    }
}

fn start_talking(script: &str, conversing: Conversing) -> TestHost {
    TestHost::start_with(Command::new("sh").args(["-c", script]), move |config| {
        config.conversation = Some(conversing);
    })
    .expect("the host starts")
}

#[test]
fn a_conversation_goes_through_the_host_and_is_there_the_next_time() {
    let directory = TempDir::new();
    let file = directory.0.join("s1.conversation");
    let mut host = start_talking(
        AGENT,
        Conversing {
            first: "Hello".to_owned(),
            file: Some(file.clone()),
            from_terminal: false,
        },
    );
    let mut daemon = TestDaemon::connect(host.socket());
    assert!(daemon.info().conversation);
    assert_ne!(daemon.info().pid, 0);
    let ended = |entry: &Entry| matches!(entry.what, EntryKind::Ended { .. });
    let entries = daemon.entries_until(|_, entries| entries.iter().any(ended));
    assert!(matches!(&entries[0].what, EntryKind::Said(said) if said.text == "Hello"));
    assert!(
        matches!(&entries[1].what, EntryKind::Words { text, open: false }
        if text == "One two three.")
    );
    assert_eq!(entries.len(), 3);

    // Whoever knows nothing of it sees where it is, and what was printed.
    let mut screen = Snapshot::default();
    daemon.frames_until(2, &mut screen, |screen| screen.text().contains("[set up]"));
    let shown = screen.text().replace(char::is_whitespace, "");
    assert!(shown.contains("showsitsconversation"), "{shown}");

    daemon.send(HostRequest::Close);
    host.join();
    let mode = std::fs::metadata(&file)
        .expect("it is kept")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    let again = start_talking(
        AGENT,
        Conversing {
            first: String::new(),
            file: Some(file),
            from_terminal: true,
        },
    );
    let mut daemon = TestDaemon::connect(again.socket());
    let entries = daemon.entries_until(|state, _| state.ready);
    assert_eq!(entries.len(), 4);
    assert!(matches!(
        entries[3].what,
        EntryKind::Notice {
            kind: NoticeKind::InTerminal,
            ..
        }
    ));
}

#[test]
fn what_is_cleared_is_gone_from_the_disk_too() {
    let directory = TempDir::new();
    let file = directory.0.join("s1.conversation");
    let script = AGENT.replace(
        r#"    *'"interrupt"'*)"#,
        r#"    *'"set_model"'*) echo '{"type":"conversation_reset"}';;
    *'"interrupt"'*)"#,
    );
    let mut host = start_talking(
        &script,
        Conversing {
            first: "Hello".to_owned(),
            file: Some(file.clone()),
            from_terminal: false,
        },
    );
    let mut daemon = TestDaemon::connect(host.socket());
    let ended = |entry: &Entry| matches!(entry.what, EntryKind::Ended { .. });
    daemon.entries_until(|_, entries| entries.iter().any(ended));
    assert_ne!(std::fs::read(&file).expect("it is kept"), b"");
    // The agent of this test takes it for a clear.
    let choice = AgentChoice {
        model: "haiku".to_owned(),
        ..AgentChoice::default()
    };
    let reply = daemon.converse(77, ConversationRequest::SetChoice(choice));
    assert_eq!(reply, ConversationReply::Ok);
    daemon.entries_until(|_, entries| entries.is_empty());
    assert_eq!(std::fs::read(&file).expect("it is still there"), b"");
    daemon.send(HostRequest::Close);
    host.join();
}

#[test]
fn an_agent_that_ends_says_why_and_its_conversation_stays() {
    // One whose turn does not end: it can be stopped, and does not bear it.
    let script = AGENT.replace(r#""type":"result""#, r#""type":"nothing""#);
    let host = start_talking(
        &script,
        Conversing {
            first: "Hello".to_owned(),
            ..Conversing::default()
        },
    );
    let mut daemon = TestDaemon::connect(host.socket());
    let is_written = |entry: &Entry| matches!(entry.what, EntryKind::Words { open: false, .. });
    daemon.entries_until(|_, entries| entries.iter().any(is_written));
    let reply = daemon.converse(77, ConversationRequest::Interrupt);
    assert_eq!(reply, ConversationReply::Ok);
    daemon.entries_until(|state, _| {
        state.over == "The agent has ended, with the code 3.\n[set up]\nit is broken"
    });
    daemon.messages_until(|daemon| daemon.info().exit.is_some());
    assert_eq!(daemon.info().exit, Some(Exit { code: Some(3) }));
    let reply = daemon.converse(
        78,
        ConversationRequest::Say(Say {
            text: "Hello?".to_owned(),
            ..Say::default()
        }),
    );
    assert!(matches!(reply, ConversationReply::Error(_)));
}

#[test]
fn a_program_in_a_terminal_has_no_conversation() {
    let host = TestHost::start("read -r _");
    let mut daemon = TestDaemon::connect(host.socket());
    assert!(!daemon.info().conversation);
    let reply = daemon.converse(1, ConversationRequest::Next { run: 0, seen: 0 });
    assert!(matches!(reply, ConversationReply::Error(_)));
}
