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
//! What the terminal shows outlasts the host itself, when the host is given
//! a file for it (ADR 0023): the host writes it there when it is told to
//! end, and the host that runs the session next starts from it.
//!
//! An agent that runs without its terminal (ADR 0070) is talked with by
//! lines instead: the host keeps its conversation, sends each client what it
//! misses of it, and its terminal only shows what the program prints besides.
//!
//! [`serve`] is the whole host. The `gypaete` binary calls it in its `host`
//! mode; tests call it on a thread.

mod args;
mod status;
mod talk;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{DirBuilder, File};
use std::io::{self, BufReader, Write as _};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver as Inbox, SyncSender, TrySendError};
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use gypaete_proto::handshake::{self, Protocol, Told};
use gypaete_proto::software;
use gypaete_proto::{
    ConversationReply, ErrorCode, ErrorReply, Exit, Frame, HostMessage, HostRequest, Receiver,
    Sender, SessionId, SessionInfo, Status,
};
use gypaete_term::pty::Command;
use gypaete_term::{
    Emulator, EmulatorConfig, GridSize, Palette, Snapshot, Terminal, TerminalConfig, TerminalError,
    TerminalEvent, lines_at_once,
};
use parking_lot::Mutex;

use crate::talk::Talk;

/// How this program names itself in a handshake.
pub static SOFTWARE: LazyLock<String> = LazyLock::new(|| software::named("gypaete-host"));

/// Events waiting for the host's main loop. Requests from the daemon wait
/// here; a daemon that sends faster than the host handles is slowed down.
const INBOX_EVENTS: usize = 256;

/// Messages waiting to be written to the daemon. The host never blocks on a
/// daemon that has stopped reading: when this fills up, the connection is
/// dropped and the session goes on without it.
const OUTBOX_MESSAGES: usize = 256;

/// A daemon has one subscription per client attached to the session. Each
/// costs a copy of the screen, and one more while it looks at a place of
/// the history where no other does, so their number is bounded.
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
    /// Which build of its program the host is (see
    /// [`gypaete_proto::local::build_of`]), which it tells each daemon that
    /// connects; empty when that is not known. It is not among the
    /// arguments of a host: the daemon that starts it can be another build,
    /// so whoever runs the host looks at the program it runs.
    pub build: String,
    /// Where what the terminal shows is kept from one run of the session to
    /// the next. The host starts from what the file holds, when there is
    /// one, and writes it when it is told to end. `None`: nothing is kept.
    pub terminal_file: Option<PathBuf>,
    /// The program is an agent that runs without its terminal. `None`: it
    /// runs in one.
    pub conversation: Option<Conversing>,
}

/// An agent that runs without its terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conversing {
    /// What it is told once it runs; empty for nothing.
    pub first: String,
    /// Where the conversation is kept from one run of the session to the
    /// next, as [`HostConfig::terminal_file`].
    pub file: Option<PathBuf>,
    /// It went on in the terminal of the agent since.
    pub from_terminal: bool,
}

/// Ends a host from outside the daemon it serves: what the process of a
/// host does when it is told to terminate, as when the machine shuts down.
#[derive(Clone, Debug)]
pub struct Ender {
    events: SyncSender<Event>,
}

impl Ender {
    /// Has the host keep what its terminal shows, if it was given where,
    /// and end, as when the daemon asks it to close.
    pub fn end(&self) {
        // A host that is gone has ended already.
        let _ = self.events.send(Event::End);
    }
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
    #[error("cannot start {program}: {source}")]
    Program {
        program: String,
        #[source]
        source: io::Error,
    },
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
/// connections, with what ends the host from outside. An error before that
/// means the session never existed.
pub fn serve(config: HostConfig, ready: impl FnOnce(Ender)) -> Result<(), HostError> {
    let (events, inbox) = mpsc::sync_channel(INBOX_EVENTS);
    let ender = Ender {
        events: events.clone(),
    };
    let news = Arc::new(Mutex::new(News::default()));
    // What the terminal showed when the session was last stopped. A file
    // that is not there is a session that starts with nothing, and one that
    // cannot be read is no reason not to start.
    let contents = match &config.terminal_file {
        Some(file) => std::fs::read(file).unwrap_or_else(|error| {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("cannot read {}: {error}", file.display());
            }
            Vec::new()
        }),
        None => Vec::new(),
    };

    // The program first: if it cannot start, there is nothing to serve.
    let talk = match &config.conversation {
        Some(conversing) => Some(Talk::start(&config.command, conversing, &events)?),
        None => None,
    };
    let terminal = if talk.is_some() {
        let terminal =
            Terminal::without_program(config.size, config.cell_pixels, config.emulator.clone());
        terminal.show(talk::SHOWN_IN_TERMINAL.as_bytes());
        terminal
    } else {
        let news = Arc::clone(&news);
        let events = events.clone();
        Terminal::spawn(
            TerminalConfig {
                command: config.command.clone(),
                size: config.size,
                cell_pixels: config.cell_pixels,
                emulator: config.emulator.clone(),
                contents,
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
        let build: Arc<str> = config.build.as_str().into();
        spawn_thread("gypaete-host-accept", move || {
            accept_loop(&listener, &events, &closing, &build);
        })
        .map_err(HostError::Thread)?
    };

    let mut host = Host {
        info: session_info(&config, &terminal, talk.as_ref()),
        terminal,
        talk,
        news,
        connection: None,
        subscriptions: HashMap::new(),
        agent: status::Tracker::default(),
        screens: Vec::new(),
        looks: Vec::new(),
        generation: 1,
        anchor: 0,
        // What the terminal of a conversation shows is of no use later, and
        // what the one before it showed is for when it goes on there.
        terminal_file: match &config.conversation {
            Some(_) => None,
            None => config.terminal_file.clone(),
        },
    };
    ready(ender);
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

fn session_info(config: &HostConfig, terminal: &Terminal, talk: Option<&Talk>) -> SessionInfo {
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
        pid: talk
            .map(Talk::process_id)
            .or(terminal.process_id())
            .unwrap_or(0),
        agent: config.agent.clone(),
        status: Status::None,
        status_detail: String::new(),
        status_unix_ms: 0,
        background_tasks: 0,
        model: String::new(),
        repository: config.repository.clone(),
        worktree: config.worktree.clone(),
        // For the daemon to say: it knows which build it is itself.
        host_is_another_build: false,
        stopped: false,
        proposals: Vec::new(),
        handovers: Vec::new(),
        review: None,
        conversation: talk.is_some(),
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
    /// A line of the program of a conversation.
    Said(Vec<u8>),
    /// What that program prints besides.
    Printed(Vec<u8>),
    /// That program has ended.
    Left(Exit),
    /// The host is told to end by something else than its daemon.
    End,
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
    /// How many lines back into the history this client looks. Each client
    /// has its own place: what one scrolls to, another does not see.
    offset: usize,
    /// The colors this client draws with. `None` for one that did not say:
    /// it is sent those the terminal was last given.
    palette: Option<Palette>,
}

/// What a client sees of the terminal: how far back in the history, and in
/// which colors. The clients that see the same share one reading of it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Look {
    offset: usize,
    palette: Option<Palette>,
}

impl Look {
    fn of(subscription: &Subscription) -> Self {
        Self {
            offset: subscription.offset,
            palette: subscription.palette.clone(),
        }
    }
}

struct Host {
    terminal: Terminal,
    /// The conversation, with an agent that runs without its terminal.
    talk: Option<Talk>,
    info: SessionInfo,
    news: Arc<Mutex<News>>,
    connection: Option<Connection>,
    subscriptions: HashMap<u64, Subscription>,
    /// What the agent reported of itself so far.
    agent: status::Tracker,
    /// Scratch space: the screen as each client waiting for a frame sees
    /// it, once for those that see the same.
    screens: Vec<Snapshot>,
    /// Scratch space: what each of those is a reading of.
    looks: Vec<Look>,
    /// Incremented whenever the screen may have changed, so that a request
    /// for a frame costs nothing when it has not.
    generation: u64,
    /// Where the one view of the emulator was left: where the nearest of
    /// the clients that are scrolled back looks, or at the bottom. A view
    /// that is scrolled back moves further back with each line the program
    /// adds below it, so the view of the emulator tells how many were added
    /// since, and the views of the clients are moved alike: each stays on
    /// the lines it showed.
    anchor: usize,
    /// Where what the terminal shows is written when the host ends.
    terminal_file: Option<PathBuf>,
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
                Event::Said(line) => self.said(&line),
                Event::Printed(bytes) => {
                    if let Some(talk) = &mut self.talk {
                        talk.printed(&bytes);
                    }
                    self.terminal.show(&bytes);
                    self.screen_changed();
                }
                Event::Left(exit) => {
                    if let Some(talk) = &mut self.talk {
                        talk.left(exit);
                    }
                    self.answer_talk();
                    self.news.lock().exit = Some(exit);
                }
                Event::End => {
                    self.keep_terminal();
                    return;
                }
            }
            self.take_news();
        }
    }

    /// Writes what the terminal shows where the next host of the session
    /// finds it. Whatever prevents it is said and no more: the host ends
    /// all the same.
    fn keep_terminal(&self) {
        let Some(file) = &self.terminal_file else {
            return;
        };
        let contents = self.terminal.with_emulator(Emulator::contents);
        if let Err(error) = write_for_the_user(file, &contents) {
            log::warn!(
                "cannot keep the terminal of session {} in {}: {error}",
                self.info.id,
                file.display()
            );
        }
    }

    /// Takes a line of the program of a conversation.
    fn said(&mut self, line: &[u8]) {
        let Some(talk) = &mut self.talk else {
            return;
        };
        if let Some(printed) = talk.heard(line) {
            self.terminal.show(printed);
            self.terminal.show(b"\r\n");
            self.screen_changed();
            return;
        }
        let usage = talk.take_usage();
        let title = talk.take_title();
        if let Some(usage) = usage {
            self.send(HostMessage::Usage(usage));
        }
        if let Some(title) = title {
            self.news.lock().title = Some(Some(title));
        }
        self.answer_talk();
    }

    /// Answers the clients that wait for something new in the conversation.
    fn answer_talk(&mut self) {
        let Some(talk) = &mut self.talk else {
            return;
        };
        for answer in talk.answers() {
            self.send(answer);
        }
    }

    fn is_current(&self, connection: u64) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|current| current.id == connection)
    }

    /// The daemon that connected last is the one that is served. Each
    /// connection has a thread, and one can be done with its handshake after
    /// one that came later: it takes the place of nobody.
    fn connected(&mut self, connection: Connection) {
        let is_late = |current: &Connection| current.id > connection.id;
        if self.connection.as_ref().is_some_and(is_late) {
            connection.close();
            return;
        }
        self.disconnect();
        self.connection = Some(connection);
        self.send(HostMessage::Info(Box::new(self.info.clone())));
    }

    fn disconnect(&mut self) {
        if let Some(connection) = self.connection.take() {
            connection.close();
        }
        // Subscriptions belong to the daemon that made them.
        self.subscriptions.clear();
        if let Some(talk) = &mut self.talk {
            talk.forget_everybody();
        }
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
                if let Some(subscription) = self.subscription(subscription) {
                    subscription.waiting = true;
                    self.send_frames();
                }
            }
            HostRequest::Unsubscribe { subscription } => {
                self.subscriptions.remove(&subscription);
                if let Some(talk) = &mut self.talk {
                    talk.forget(subscription);
                }
            }
            HostRequest::Input {
                subscription,
                input,
            } => {
                self.terminal.send_input(input.bytes);
                // Typing returns the view of whoever types to the bottom of
                // the history. A report the program asked for is not
                // typing.
                if !input.report
                    && views(&mut self.subscriptions, subscription).any(|view| view.offset != 0)
                {
                    self.place(subscription, |_, _| 0);
                    self.screen_changed();
                }
            }
            HostRequest::Resize(resize) => {
                self.terminal.resize(resize.size, resize.cell_pixels);
                // Lines are cut elsewhere and the view of the emulator
                // moved with them: the views of the clients move alike, now
                // rather than when one of them next wants a frame.
                self.place(NOBODY, |offset, _| offset);
                let size = self.terminal.size();
                if size != self.info.size {
                    self.info.size = size;
                    self.send(HostMessage::Info(Box::new(self.info.clone())));
                }
                self.screen_changed();
            }
            HostRequest::Scroll {
                subscription,
                lines,
            } => {
                // A client may scroll before it asked for its first frame.
                if subscription != EVERYBODY {
                    self.subscription(subscription);
                }
                let lines = isize::try_from(lines).unwrap_or(0);
                self.place(subscription, |offset, _| {
                    offset.saturating_add_signed(lines)
                });
                self.screen_changed();
            }
            HostRequest::SetPalette {
                subscription,
                palette,
            } => {
                // What a program is told when it asks, or at once if it
                // wants to be: it is drawn for whoever spoke last, as it
                // has the size it was last given.
                self.terminal.change_palette(palette.clone());
                // A client says it before it asks for its first frame.
                if let Some(subscription) = self.subscription(subscription) {
                    subscription.palette = Some(palette);
                }
                self.screen_changed();
            }
            HostRequest::ReadLines { subscription, read } => {
                // The program is not read from meanwhile: only so many at
                // once, whatever is asked for.
                let most = lines_at_once(self.terminal.size().cols);
                let count = u64::from(read.count).min(most) as usize;
                let lines = self.terminal.with_emulator(|emulator| {
                    emulator.read_lines(read.numbering, read.first, count)
                });
                self.send(HostMessage::Lines {
                    subscription,
                    lines,
                });
            }
            HostRequest::Close => {
                // Whether the session is closed for good or only stopped
                // is for the daemon to know: it removes what is kept of a
                // session it forgets.
                self.keep_terminal();
                return false;
            }
            HostRequest::AgentEvent(event) => {
                // A program that has ended reports nothing any more.
                if self.info.exit.is_none() {
                    self.agent.apply(event);
                    if self.status_changed() {
                        self.send(HostMessage::Info(Box::new(self.info.clone())));
                    }
                }
            }
            HostRequest::Conversation {
                subscription,
                ticket,
                request,
            } => match &mut self.talk {
                Some(talk) => {
                    talk.asked(subscription, ticket, request);
                    self.answer_talk();
                }
                None => self.send(HostMessage::Conversation {
                    subscription,
                    ticket,
                    reply: ConversationReply::Error(ErrorReply::new(
                        ErrorCode::Invalid,
                        "the agent of this session runs in its terminal",
                    )),
                }),
            },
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
            self.send(HostMessage::Info(Box::new(self.info.clone())));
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
        let background_tasks = self.agent.background_tasks();
        let model = self.agent.model();
        let model_changed = model != self.info.model;
        if model_changed {
            model.clone_into(&mut self.info.model);
        }
        if status == self.info.status
            && detail == self.info.status_detail
            && background_tasks == self.info.background_tasks
        {
            return model_changed;
        }
        self.info.status = status;
        self.info.status_detail = detail.to_owned();
        self.info.background_tasks = background_tasks;
        self.info.status_unix_ms = now_unix_ms();
        true
    }

    fn screen_changed(&mut self) {
        self.generation += 1;
        self.send_frames();
    }

    /// The subscription a daemon names, created if it is a new one, unless
    /// there are too many.
    fn subscription(&mut self, id: u64) -> Option<&mut Subscription> {
        if !self.subscriptions.contains_key(&id) && self.subscriptions.len() >= MAX_SUBSCRIPTIONS {
            return None;
        }
        Some(self.subscriptions.entry(id).or_default())
    }

    /// Moves the views `subscription` names to where `to` says, given where
    /// each one is and how long the history is.
    fn place(&mut self, subscription: u64, to: impl Fn(usize, usize) -> usize) {
        let (subscriptions, anchor) = (&mut self.subscriptions, &mut self.anchor);
        self.terminal.with_emulator(|emulator| {
            let history = follow(subscriptions, *anchor, emulator);
            for view in views(subscriptions, subscription) {
                view.offset = to(view.offset, history).min(history);
            }
            *anchor = leave(subscriptions, emulator);
        });
    }

    /// Answers the subscriptions that wait for a frame and whose screen is
    /// out of date. The screen is read once for each place of the history
    /// they look at and each palette they draw with: once, at the bottom,
    /// unless one of them scrolled back or has colors of its own.
    fn send_frames(&mut self) {
        let generation = self.generation;
        let is_due = |subscription: &Subscription| {
            subscription.waiting && subscription.generation != generation
        };
        if !self.subscriptions.values().any(is_due) {
            return;
        }

        let (subscriptions, screens, looks) =
            (&mut self.subscriptions, &mut self.screens, &mut self.looks);
        let anchor = &mut self.anchor;
        self.terminal.with_emulator(|emulator| {
            follow(subscriptions, *anchor, emulator);
            looks.clear();
            for subscription in subscriptions.values().filter(|due| is_due(due)) {
                let look = Look::of(subscription);
                if !looks.contains(&look) {
                    looks.push(look);
                }
            }
            // A screen for each. Their allocations are kept from one time to
            // the next, for as long as a client is scrolled back: after that
            // those of this time are enough.
            if screens.len() < looks.len() {
                screens.resize_with(looks.len(), Default::default);
            }
            for (look, screen) in looks.iter().zip(screens.iter_mut()) {
                emulator.scroll_to(look.offset);
                match &look.palette {
                    Some(palette) => {
                        let last_given = emulator.set_palette(palette.clone());
                        emulator.snapshot(screen);
                        emulator.set_palette(last_given);
                    }
                    None => emulator.snapshot(screen),
                }
            }
            *anchor = leave(subscriptions, emulator);
            if *anchor == 0 {
                screens.truncate(looks.len());
            }
        });

        let mut frames = Vec::new();
        for (id, subscription) in &mut self.subscriptions {
            if !is_due(subscription) {
                continue;
            }
            // What is past the looks of this time was read another time:
            // there is no look for it to be found by.
            let look = Look::of(subscription);
            let Some((_, screen)) = self
                .looks
                .iter()
                .zip(&self.screens)
                .find(|(read, _)| **read == look)
            else {
                continue;
            };
            subscription.generation = generation;
            // No frame when nothing visible changed: the subscription keeps
            // waiting.
            if let Some(frame) = Frame::diff(subscription.last.as_ref(), screen) {
                subscription.last.get_or_insert_default().clone_from(screen);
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

/// Writes a file that only its owner reads: a terminal shows whatever was
/// typed and printed in it. The file appears whole or not at all, beside
/// the one it replaces until it is complete.
fn write_for_the_user(file: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(directory) = file.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
    }
    let mut beside = file.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    let mut written = File::options()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&beside)?;
    written.write_all(contents)?;
    written.sync_all()?;
    std::fs::rename(&beside, file)
}

/// Every subscription, where a request tells whose view it is about: what
/// a daemon sends that knows one view for all its clients.
const EVERYBODY: u64 = 0;

/// No subscription: the daemon numbers them from one, and never gets here.
const NOBODY: u64 = u64::MAX;

/// The views a request is about: that of one subscription, or all of them.
fn views(
    subscriptions: &mut HashMap<u64, Subscription>,
    subscription: u64,
) -> impl Iterator<Item = &mut Subscription> {
    subscriptions
        .iter_mut()
        .filter(move |(id, _)| subscription == EVERYBODY || **id == subscription)
        .map(|(_, view)| view)
}

/// Moves the views that are scrolled back as the view of the emulator moved
/// since it was left at `anchor`, so that each stays on the lines it
/// showed, and keeps them within the history. Returns the length of the
/// history.
///
/// The view of the emulator moves back when the program adds lines, which
/// is the case this is made for and where it is exact. It also moves when
/// the screen is resized, and comes back to the bottom when the history is
/// cleared: the other views move as far, which is right for the nearest
/// and near enough for the others.
fn follow(
    subscriptions: &mut HashMap<u64, Subscription>,
    anchor: usize,
    emulator: &Emulator,
) -> usize {
    let history = emulator.history_size();
    let now = emulator.display_offset();
    for view in subscriptions.values_mut() {
        // Left at the bottom, the view of the emulator tells nothing: but
        // then no client was scrolled back, and none is to move.
        if view.offset != 0 && anchor != 0 {
            view.offset = (view.offset + now).saturating_sub(anchor);
        }
        view.offset = view.offset.min(history);
    }
    history
}

/// Leaves the view of the emulator where the nearest of the clients that
/// are scrolled back looks, or at the bottom when none is, and returns
/// where that is.
///
/// The nearest, because a view stops moving back once at the start of the
/// history: the nearest is the last one to get there, and by then the
/// others are there too.
fn leave(subscriptions: &HashMap<u64, Subscription>, emulator: &mut Emulator) -> usize {
    let nearest = subscriptions
        .values()
        .map(|view| view.offset)
        .filter(|offset| *offset != 0)
        .min()
        .unwrap_or(0);
    emulator.scroll_to(nearest);
    emulator.display_offset()
}

fn spawn_thread(
    name: &str,
    body: impl FnOnce() + Send + 'static,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().name(name.to_owned()).spawn(body)
}

/// Hands each connection to a thread of its own, so that a peer that connects
/// and says nothing cannot keep the next daemon out.
fn accept_loop(
    listener: &UnixListener,
    events: &SyncSender<Event>,
    closing: &AtomicBool,
    build: &Arc<str>,
) {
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
        let build = Arc::clone(build);
        // Without a thread the connection is dropped, which the daemon sees.
        let _ = spawn_thread("gypaete-host-daemon", move || {
            serve_connection(stream, id, &events, &build);
        });
    }
}

/// Reads the daemon's requests until the connection ends.
fn serve_connection(mut stream: UnixStream, id: u64, events: &SyncSender<Event>, build: &str) {
    // The daemon is told which build this host is: it can be another one,
    // which then says so of the session.
    let told = Told {
        software: &SOFTWARE,
        build,
        replaced: &[],
    };
    if handshake::accept(&mut stream, Protocol::Host, told).is_err() {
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
