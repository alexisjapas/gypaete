//! The session host: one process per session, which keeps the program, its
//! pseudo-terminal and its terminal state alive while daemons and clients
//! come and go (ADR 0016).
//!
//! A host listens on a socket of its own. The daemon connects, and the host
//! then serves it: frames of the screen on request (ADR 0015), the session's
//! details whenever they change, and what the daemon sends in the other
//! direction goes to the program. When the daemon goes away the host keeps
//! running, and the next daemon that connects finds the terminal as it is.
//!
//! The host also keeps the status of the agent the program is, from the
//! events the agent reports through the daemon: like the terminal, it is
//! still there when a daemon comes back.
//!
//! [`serve`] is the whole host. The `gypaete` binary calls it in its `host`
//! mode; tests call it on a thread.

mod args;
mod status;

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, BufReader};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver as Inbox, SyncSender, TrySendError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::{
    Exit, Frame, HostMessage, HostRequest, Receiver, Sender, SessionId, SessionInfo, Status,
};
use gypaete_term::pty::Command;
use gypaete_term::{
    EmulatorConfig, GridSize, Snapshot, Terminal, TerminalConfig, TerminalError, TerminalEvent,
};
use parking_lot::Mutex;

/// How this program names itself in a handshake.
pub const SOFTWARE: &str = concat!("gypaete-host ", env!("CARGO_PKG_VERSION"));

/// Events waiting for the host's main loop. Requests from the daemon wait
/// here; a daemon that sends faster than the host handles is slowed down.
const INBOX_EVENTS: usize = 256;

/// Messages waiting to be written to the daemon. The host never blocks on a
/// daemon that has stopped reading: when this fills up, the connection is
/// dropped and the session goes on without it.
const OUTBOX_MESSAGES: usize = 256;

/// A daemon has one subscription per client attached to the session. Each
/// costs a copy of the screen, so their number is bounded.
const MAX_SUBSCRIPTIONS: usize = 64;

/// What a host needs to run one session.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// Where to listen for the daemon. The file must not exist yet.
    pub socket: PathBuf,
    pub id: SessionId,
    /// Label of the session; may be empty.
    pub name: String,
    /// The agent the program is, such as `claude`; empty for a plain
    /// program.
    pub agent: String,
    pub command: Command,
    /// What the session was asked to run, when it is not what `command`
    /// runs: an agent is started with more than what the user typed, and a
    /// program that waits for a worktree to be set up is started by
    /// another. The session is described by what was asked.
    pub asked: Option<Asked>,
    /// The repository the session is started in, by the name the daemon
    /// knows it under; empty outside those.
    pub repository: String,
    /// The worktree of that repository, by its name; empty in the main
    /// working tree.
    pub worktree: String,
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
    pub emulator: EmulatorConfig,
}

/// What a session was asked to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// `None` for the shell of the user.
    pub program: Option<OsString>,
    pub args: Vec<OsString>,
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    #[error("failed to listen on {path}")]
    Listen {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to start a host thread")]
    Thread(#[source] io::Error),
}

/// Runs one session: starts the program, then serves the daemon until it
/// asks the host to close.
///
/// `ready` is called once the program runs and the socket accepts
/// connections. An error before that means the session never existed.
pub fn serve(config: HostConfig, ready: impl FnOnce()) -> Result<(), HostError> {
    let (events, inbox) = mpsc::sync_channel(INBOX_EVENTS);
    let news = Arc::new(Mutex::new(News::default()));

    // The program first: if it cannot start, there is nothing to serve.
    let terminal = {
        let news = Arc::clone(&news);
        let events = events.clone();
        Terminal::spawn(
            TerminalConfig {
                command: config.command.clone(),
                size: config.size,
                cell_pixels: config.cell_pixels,
                emulator: config.emulator.clone(),
            },
            move |event| {
                news.lock().record(event);
                // A full inbox means the loop has work left, and it looks at
                // the news after each event: nothing is lost.
                let _ = events.try_send(Event::News);
            },
        )?
    };

    let listener = UnixListener::bind(&config.socket).map_err(|source| HostError::Listen {
        path: config.socket.clone(),
        source,
    })?;
    let closing = Arc::new(AtomicBool::new(false));
    let acceptor = {
        let closing = Arc::clone(&closing);
        spawn_thread("gypaete-host-accept", move || {
            accept_loop(&listener, &events, &closing);
        })
        .map_err(HostError::Thread)?
    };

    let mut host = Host {
        info: session_info(&config, &terminal),
        terminal,
        news,
        connection: None,
        subscriptions: HashMap::new(),
        agent: status::Tracker::default(),
        screen: Snapshot::default(),
        generation: 1,
        scrolled: false,
    };
    ready();
    host.run(&inbox);

    // Stop listening first. The accept loop only looks at the flag when a
    // connection arrives, so one is made; if the socket is no longer where
    // it was put, nothing can reach that loop and it is left behind.
    closing.store(true, Ordering::Release);
    if UnixStream::connect(&config.socket).is_ok() {
        let _ = acceptor.join();
    }
    let _ = std::fs::remove_file(&config.socket);
    // Then hang up on the program and let go of the daemon, which takes the
    // session as gone when the connection closes: by then no trace of it is
    // left.
    drop(host);
    Ok(())
}

fn session_info(config: &HostConfig, terminal: &Terminal) -> SessionInfo {
    let (program, args) = match &config.asked {
        Some(asked) => (&asked.program, &asked.args),
        None => (&config.command.program, &config.command.args),
    };
    let program = match program {
        Some(program) => program.to_string_lossy().into_owned(),
        // What `portable-pty` runs when no program is given.
        None => std::env::var("SHELL").unwrap_or_else(|_| "sh".to_owned()),
    };
    let cwd = match &config.command.cwd {
        Some(cwd) => cwd.clone(),
        None => std::env::current_dir().unwrap_or_default(),
    };
    SessionInfo {
        id: config.id.clone(),
        name: config.name.clone(),
        program,
        args: args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        cwd: cwd.to_string_lossy().into_owned(),
        created_unix_ms: now_unix_ms(),
        size: terminal.size(),
        title: String::new(),
        exit: None,
        pid: terminal.process_id().unwrap_or(0),
        agent: config.agent.clone(),
        status: Status::None,
        status_detail: String::new(),
        status_unix_ms: 0,
        repository: config.repository.clone(),
        worktree: config.worktree.clone(),
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// What reaches the host's main loop.
enum Event {
    /// The terminal has news (see [`News`]).
    News,
    /// A daemon connected and passed the handshake.
    Connected(Connection),
    Request {
        connection: u64,
        request: HostRequest,
    },
    Disconnected {
        connection: u64,
    },
}

/// What the terminal reported since the main loop last looked.
///
/// The terminal's threads record here instead of queueing one event each:
/// however fast a program prints, rings the bell or renames its window, what
/// waits for the main loop stays this small.
#[derive(Default)]
struct News {
    /// The screen may have changed.
    screen: bool,
    bell: bool,
    /// The latest title; `Some(None)` when the program reset it.
    title: Option<Option<String>>,
    /// The latest text the program asked to copy.
    clipboard: Option<String>,
    exit: Option<Exit>,
}

impl News {
    fn record(&mut self, event: TerminalEvent) {
        match event {
            TerminalEvent::Wakeup => self.screen = true,
            TerminalEvent::Bell => self.bell = true,
            TerminalEvent::Title(title) => self.title = Some(title),
            TerminalEvent::ClipboardStore(text) => self.clipboard = Some(text),
            TerminalEvent::Exited { code } => self.exit = Some(Exit { code }),
        }
    }
}

/// The daemon currently served. There is one at a time: a daemon that
/// connects replaces the previous one, which is how a restarted daemon takes
/// over from a connection its predecessor left half open.
struct Connection {
    id: u64,
    outbox: SyncSender<HostMessage>,
    /// A handle on the socket, to close it from the main loop.
    stream: UnixStream,
}

impl Connection {
    fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// One client of the daemon watching this session.
#[derive(Default)]
struct Subscription {
    /// The screen as that client last received it.
    last: Option<Snapshot>,
    /// The generation of the screen `last` was compared with.
    generation: u64,
    /// The client asked for its next frame and has not been answered.
    waiting: bool,
}

struct Host {
    terminal: Terminal,
    info: SessionInfo,
    news: Arc<Mutex<News>>,
    connection: Option<Connection>,
    subscriptions: HashMap<u64, Subscription>,
    /// What the agent reported of itself so far.
    agent: status::Tracker,
    /// Scratch space for the current screen.
    screen: Snapshot,
    /// Incremented whenever the screen may have changed, so that a request
    /// for a frame costs nothing when it has not.
    generation: u64,
    /// The view may be scrolled back into the history.
    scrolled: bool,
}

impl Host {
    fn run(&mut self, inbox: &Inbox<Event>) {
        while let Ok(event) = inbox.recv() {
            match event {
                Event::News => {}
                Event::Connected(connection) => self.connected(connection),
                Event::Request {
                    connection,
                    request,
                } => {
                    if self.is_current(connection) && !self.handle(request) {
                        return;
                    }
                }
                Event::Disconnected { connection } => {
                    if self.is_current(connection) {
                        self.disconnect();
                    }
                }
            }
            self.take_news();
        }
    }

    fn is_current(&self, connection: u64) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|current| current.id == connection)
    }

    fn connected(&mut self, connection: Connection) {
        self.disconnect();
        self.connection = Some(connection);
        self.send(HostMessage::Info(self.info.clone()));
    }

    fn disconnect(&mut self) {
        if let Some(connection) = self.connection.take() {
            connection.close();
        }
        // Subscriptions belong to the daemon that made them.
        self.subscriptions.clear();
    }

    /// Queues a message for the daemon. A daemon that does not read is
    /// dropped rather than waited for.
    fn send(&mut self, message: HostMessage) {
        let Some(connection) = &self.connection else {
            return;
        };
        match connection.outbox.try_send(message) {
            Ok(()) => {}
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => self.disconnect(),
        }
    }

    /// Handles a request of the daemon. Returns `false` when the host must
    /// stop.
    fn handle(&mut self, request: HostRequest) -> bool {
        match request {
            HostRequest::NextFrame { subscription } => {
                if !self.subscriptions.contains_key(&subscription)
                    && self.subscriptions.len() >= MAX_SUBSCRIPTIONS
                {
                    return true;
                }
                self.subscriptions.entry(subscription).or_default().waiting = true;
                self.send_frames();
            }
            HostRequest::Unsubscribe { subscription } => {
                self.subscriptions.remove(&subscription);
            }
            HostRequest::Input(input) => {
                if input.report {
                    self.terminal.send_report(input.bytes);
                } else {
                    self.terminal.send_input(input.bytes);
                    // Typing returns the view to the bottom of the history.
                    if self.scrolled {
                        self.screen_changed();
                    }
                }
            }
            HostRequest::Resize(resize) => {
                self.terminal.resize(resize.size, resize.cell_pixels);
                let size = self.terminal.size();
                if size != self.info.size {
                    self.info.size = size;
                    self.send(HostMessage::Info(self.info.clone()));
                }
                self.screen_changed();
            }
            HostRequest::Scroll { lines } => {
                self.terminal.scroll(lines);
                self.scrolled = true;
                self.screen_changed();
            }
            HostRequest::Close => return false,
            HostRequest::AgentEvent(event) => {
                // A program that has ended reports nothing any more.
                if self.info.exit.is_none() {
                    self.agent.apply(event);
                    if self.status_changed() {
                        self.send(HostMessage::Info(self.info.clone()));
                    }
                }
            }
            // From a newer daemon: nothing this version can do with it.
            HostRequest::Unknown => {}
        }
        true
    }

    /// Passes on what the terminal reported since the last call.
    fn take_news(&mut self) {
        let news = std::mem::take(&mut *self.news.lock());

        let mut info_changed = false;
        if let Some(title) = news.title {
            self.info.title = title.unwrap_or_default();
            info_changed = true;
        }
        if let Some(exit) = news.exit {
            self.info.exit = Some(exit);
            // Whatever the agent last said of itself, it is no longer true.
            self.agent = status::Tracker::default();
            self.status_changed();
            info_changed = true;
        }
        if info_changed {
            self.send(HostMessage::Info(self.info.clone()));
        }
        if news.bell {
            self.send(HostMessage::Bell);
        }
        if let Some(text) = news.clipboard {
            self.send(HostMessage::ClipboardStore(text));
        }
        if news.screen {
            self.screen_changed();
        }
    }

    /// Brings the session's details in line with what the agent reported.
    /// Returns `false` when nothing changed.
    fn status_changed(&mut self) -> bool {
        let (status, detail) = self.agent.status();
        if status == self.info.status && detail == self.info.status_detail {
            return false;
        }
        self.info.status = status;
        self.info.status_detail = detail.to_owned();
        self.info.status_unix_ms = now_unix_ms();
        true
    }

    fn screen_changed(&mut self) {
        self.generation += 1;
        self.send_frames();
    }

    /// Answers the subscriptions that wait for a frame and whose screen is
    /// out of date. The screen is read once for all of them.
    fn send_frames(&mut self) {
        let generation = self.generation;
        let is_due = |subscription: &Subscription| {
            subscription.waiting && subscription.generation != generation
        };
        if !self.subscriptions.values().any(is_due) {
            return;
        }
        self.terminal.snapshot(&mut self.screen);
        self.scrolled = self.screen.display_offset != 0;

        let mut frames = Vec::new();
        for (id, subscription) in &mut self.subscriptions {
            if !is_due(subscription) {
                continue;
            }
            subscription.generation = generation;
            // No frame when nothing visible changed: the subscription keeps
            // waiting.
            if let Some(frame) = Frame::diff(subscription.last.as_ref(), &self.screen) {
                subscription
                    .last
                    .get_or_insert_default()
                    .clone_from(&self.screen);
                subscription.waiting = false;
                frames.push(HostMessage::Frame {
                    subscription: *id,
                    frame,
                });
            }
        }
        for frame in frames {
            self.send(frame);
        }
    }
}

fn spawn_thread(
    name: &str,
    body: impl FnOnce() + Send + 'static,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().name(name.to_owned()).spawn(body)
}

/// Hands each connection to a thread of its own, so that a peer that connects
/// and says nothing cannot keep the next daemon out.
fn accept_loop(listener: &UnixListener, events: &SyncSender<Event>, closing: &AtomicBool) {
    let mut next_id = 1;
    for stream in listener.incoming() {
        if closing.load(Ordering::Acquire) {
            return;
        }
        let Ok(stream) = stream else {
            continue;
        };
        let id = next_id;
        next_id += 1;
        let events = events.clone();
        // Without a thread the connection is dropped, which the daemon sees.
        let _ = spawn_thread("gypaete-host-daemon", move || {
            serve_connection(stream, id, &events);
        });
    }
}

/// Reads the daemon's requests until the connection ends.
fn serve_connection(mut stream: UnixStream, id: u64, events: &SyncSender<Event>) {
    // A host tells no build: nothing asks which one runs a session.
    if handshake::accept(&mut stream, Protocol::Host, SOFTWARE, "").is_err() {
        return;
    }
    let (Ok(for_writer), Ok(for_host)) = (stream.try_clone(), stream.try_clone()) else {
        return;
    };

    let (outbox, messages) = mpsc::sync_channel(OUTBOX_MESSAGES);
    let writer = spawn_thread("gypaete-host-writer", move || {
        write_loop(for_writer, &messages);
    });
    if writer.is_err() {
        return;
    }
    let connection = Connection {
        id,
        outbox,
        stream: for_host,
    };
    if events.send(Event::Connected(connection)).is_err() {
        return;
    }

    let mut requests = Receiver::<_, HostRequest>::new(BufReader::new(stream));
    while let Ok(request) = requests.receive() {
        let event = Event::Request {
            connection: id,
            request,
        };
        if events.send(event).is_err() {
            return;
        }
    }
    let _ = events.send(Event::Disconnected { connection: id });
}

/// Writes queued messages until the host drops the connection or the daemon
/// stops reading.
fn write_loop(stream: UnixStream, messages: &Inbox<HostMessage>) {
    let mut sender = Sender::new(&stream);
    while let Ok(message) = messages.recv() {
        if sender.send(&message).is_err() {
            break;
        }
    }
    // Wakes the reading thread, which reports the disconnection.
    let _ = stream.shutdown(Shutdown::Both);
}
