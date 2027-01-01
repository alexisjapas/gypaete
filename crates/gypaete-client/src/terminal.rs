//! The terminal of a session one is attached to.

use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gypaete_proto::{
    ClientRequest, ConversationReply, Exit, Input, ReadLines, Resize, ServerReply, SessionId,
    SessionInfo,
};
use gypaete_term::{GridSize, LineText, Modes, Snapshot};
use parking_lot::Mutex;

use crate::conversation::{Conversation, Talker};
use crate::sizing::{Holding, Sizing};
use crate::{ClientError, Inner, unexpected};

/// Something that happened to a session one is attached to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteEvent {
    /// The copy of the screen changed: take a new snapshot.
    Screen,
    /// There is something new in the conversation, for a session whose agent
    /// runs without its terminal.
    Conversation,
    /// The program set the window title; empty when it reset it.
    Title(String),
    Bell,
    /// The program asked to copy this text to the clipboard.
    ClipboardStore(String),
    /// The program exited. The session stays, with its last screen, until it
    /// is closed.
    Exited(Exit),
    /// The session was stopped: nothing runs in it any more, and it is
    /// still there, to be started again. The terminal keeps the last
    /// screen it was sent, and is sent no other: the session is attached
    /// to anew once it runs.
    Stopped,
    /// The session no longer exists.
    Closed,
    /// The connection to the daemon was lost. The session may well be
    /// running still.
    Disconnected,
}

type EventCallback = Box<dyn Fn(RemoteEvent) + Send + Sync>;

struct State {
    /// The screen as of the last frame received.
    screen: Snapshot,
    /// Whether a frame was received at all.
    has_screen: bool,
    info: SessionInfo,
    sizing: Sizing,
}

pub(crate) struct Shared {
    client: Arc<Inner>,
    session: SessionId,
    state: Mutex<State>,
    /// A frame was asked for and has not arrived. Stays set for good when no
    /// frame can come any more.
    in_flight: AtomicBool,
    pub(crate) conversation: Mutex<Conversation>,
    /// What is new in the conversation was asked for and has not arrived.
    asked_what_is_new: AtomicBool,
    on_event: EventCallback,
}

impl Shared {
    pub(crate) fn emit(&self, event: RemoteEvent) {
        (self.on_event)(event);
    }

    /// Asks for the next frame, unless one is already on its way.
    fn request_frame(self: &Arc<Self>) {
        if self.in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let request = ClientRequest::NextFrame(self.session.clone());
        // On failure the connection is lost, which is reported on its own.
        let _ = self
            .client
            .request_for_terminal(request, Arc::downgrade(self));
    }

    pub(crate) fn frame_arrived(&self, reply: ServerReply) {
        match reply {
            ServerReply::Frame(frame) => {
                let applied = {
                    let mut state = self.state.lock();
                    let applied = frame.apply(&mut state.screen);
                    state.has_screen |= applied.is_ok();
                    applied
                };
                match applied {
                    Ok(()) => {
                        self.in_flight.store(false, Ordering::Release);
                        self.emit(RemoteEvent::Screen);
                    }
                    // Asking again would bring the same nonsense: the screen
                    // stays as it is.
                    Err(error) => {
                        log::warn!("session {}: a frame was refused: {error}", self.session);
                    }
                }
            }
            // The session ended, or another terminal took this one's place:
            // no frame will come, and what happened is reported as an event.
            other => log::debug!("session {}: no frame: {other:?}", self.session),
        }
    }

    /// Asks for what is new in the conversation, unless it was already.
    fn request_what_is_new(self: &Arc<Self>) {
        if self.asked_what_is_new.swap(true, Ordering::AcqRel) {
            return;
        }
        let request = ClientRequest::Conversation {
            session: self.session.clone(),
            request: self.conversation.lock().next(),
        };
        // On failure the connection is lost, which is reported on its own.
        let _ = self
            .client
            .request_for_conversation(request, Arc::downgrade(self));
    }

    pub(crate) fn conversation_arrived(&self, reply: ServerReply) {
        match reply {
            ServerReply::Conversation(ConversationReply::Update(update)) => {
                self.conversation.lock().apply(*update);
                self.asked_what_is_new.store(false, Ordering::Release);
                self.emit(RemoteEvent::Conversation);
            }
            // As for a frame that does not come.
            other => log::debug!("session {}: nothing new: {other:?}", self.session),
        }
    }

    /// The daemon described the session again: reports what is new.
    pub(crate) fn session_changed(&self, info: &SessionInfo) {
        let (title, exit, stopped) = {
            let mut state = self.state.lock();
            let stopped = info.stopped && !state.info.stopped;
            // A stopped session has no title: the one its program set
            // stays with the last screen.
            let title =
                (!info.stopped && state.info.title != info.title).then(|| info.title.clone());
            let exit = info.exit.filter(|_| state.info.exit.is_none());
            // The size of a stopped session says nothing.
            if !info.stopped {
                state.sizing.told(info.size);
            }
            state.info = info.clone();
            (title, exit, stopped)
        };
        if stopped {
            self.emit(RemoteEvent::Stopped);
        }
        if let Some(title) = title {
            self.emit(RemoteEvent::Title(title));
        }
        if let Some(exit) = exit {
            self.emit(RemoteEvent::Exited(exit));
        }
    }
}

/// The terminal of a session one is attached to.
///
/// It holds a copy of the session's screen and brings it up to date one
/// frame at a time: each [`RemoteTerminal::snapshot`] asks for the frame
/// after the one just read. A terminal that nobody draws asks for nothing.
///
/// Dropping it detaches from the session, which keeps running.
pub struct RemoteTerminal {
    shared: Arc<Shared>,
}

impl fmt::Debug for RemoteTerminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteTerminal")
            .field("session", &self.shared.session)
            .finish_non_exhaustive()
    }
}

impl RemoteTerminal {
    /// A terminal for the session the daemon just said this client is
    /// attached to. From here on it is told what the daemon reports of the
    /// session.
    pub(crate) fn new(client: &Arc<Inner>, info: SessionInfo, on_event: EventCallback) -> Self {
        let shared = Arc::new(Shared {
            client: Arc::clone(client),
            session: info.id.clone(),
            state: Mutex::new(State {
                screen: Snapshot::default(),
                has_screen: false,
                sizing: Sizing::new(info.size),
                info,
            }),
            in_flight: AtomicBool::new(false),
            conversation: Mutex::new(Conversation::default()),
            asked_what_is_new: AtomicBool::new(false),
            on_event,
        });
        shared.client.register(shared.session.clone(), &shared);
        Self { shared }
    }

    /// Asks for what is to be shown first.
    pub(crate) fn request_first(&self) {
        if self.is_conversation() {
            self.shared.request_what_is_new();
        } else {
            self.shared.request_frame();
        }
    }

    /// Whether the agent of the session runs without its terminal: what is
    /// shown is then its [`Self::conversation`], and no screen.
    pub fn is_conversation(&self) -> bool {
        self.shared.state.lock().info.conversation
    }

    /// Calls `f` with the conversation as it is known here, then asks for
    /// what is new: as with a screen, a client that shows nothing asks for
    /// nothing.
    pub fn conversation<R>(&self, f: impl FnOnce(&Conversation) -> R) -> R {
        let result = f(&self.shared.conversation.lock());
        self.shared.request_what_is_new();
        result
    }

    /// What speaks to the agent of a conversation.
    pub fn talker(&self) -> Talker {
        Talker::new(&self.shared.client, &self.shared.session, &self.shared)
    }

    pub fn session(&self) -> &SessionId {
        &self.shared.session
    }

    /// The session as the daemon last described it.
    pub fn info(&self) -> SessionInfo {
        self.shared.state.lock().info.clone()
    }

    /// Fills `out` with the screen as of the last frame received, reusing its
    /// allocations, and asks the daemon for the next frame.
    ///
    /// Until the first frame arrives there is no screen to show, and `out`
    /// is left as it is: whatever the caller showed before stays.
    pub fn snapshot(&self, out: &mut Snapshot) {
        {
            let state = self.shared.state.lock();
            if state.has_screen {
                out.clone_from(&state.screen);
            }
        }
        self.shared.request_frame();
    }

    /// The input modes as of the last frame received.
    pub fn modes(&self) -> Modes {
        self.shared.state.lock().screen.modes
    }

    /// The size of the session's grid, which is the last size any client
    /// gave it.
    pub fn size(&self) -> GridSize {
        self.shared.state.lock().info.size
    }

    /// Sends user input to the program. The view returns to the bottom of
    /// the history, as terminals do when typing while scrolled back.
    pub fn send_input(&self, bytes: Vec<u8>) {
        self.input(bytes, false);
    }

    /// Sends the program a report it asked for, such as a mouse event.
    /// Unlike typing, it leaves the view where it is.
    pub fn send_report(&self, bytes: Vec<u8>) {
        self.input(bytes, true);
    }

    fn input(&self, bytes: Vec<u8>, report: bool) {
        if bytes.is_empty() {
            return;
        }
        self.shared.client.notify(ClientRequest::Input {
            session: self.shared.session.clone(),
            input: Input { bytes, report },
        });
    }

    /// Says how much room this client has for the session, which is given
    /// that size: at once when it opens the session, and each time the room
    /// changes. Not while the session has the size of another client, where
    /// the user acted since: it is then that of [`RemoteTerminal::take`].
    pub fn resize(&self, size: GridSize, cell_pixels: (u16, u16)) {
        let room = Resize {
            size: size.at_least_min(),
            cell_pixels,
        };
        let asked = self.shared.state.lock().sizing.has_room(room);
        self.ask_for_size(asked);
    }

    /// The user acts in this client: the session has its size from here on,
    /// if another one gave it its own (ADR 0068). To be called before what
    /// the user typed is sent. Returns whether the session had another size.
    pub fn take(&self) -> bool {
        let asked = self.shared.state.lock().sizing.take();
        self.ask_for_size(asked);
        asked.is_some()
    }

    fn ask_for_size(&self, asked: Option<Resize>) {
        if let Some(resize) = asked {
            self.shared.client.notify(ClientRequest::Resize {
                session: self.shared.session.clone(),
                resize,
            });
        }
    }

    /// Whether the session has the size another client gave it, which is
    /// not the one this client has room for.
    pub fn is_taken(&self) -> bool {
        self.shared.state.lock().sizing.is_taken()
    }

    /// What this client has of the size of the session, for a terminal that
    /// follows it over another connection ([`RemoteTerminal::resume`]).
    pub fn holding(&self) -> Holding {
        self.shared.state.lock().sizing.holding()
    }

    /// Goes on as the terminal that `before` is from, rather than as one the
    /// user has just opened: it takes the size of the session from nobody.
    /// To be called before the first [`RemoteTerminal::resize`].
    pub fn resume(&self, before: Holding) {
        self.shared.state.lock().sizing.resume(before);
    }

    /// Scrolls the view by `lines`: positive moves back into history. The
    /// view is that of this client: another one attached to the session
    /// keeps its own place.
    pub fn scroll(&self, lines: i32) {
        if lines == 0 {
            return;
        }
        self.shared.client.notify(ClientRequest::Scroll {
            session: self.shared.session.clone(),
            lines,
        });
    }

    /// What reads the lines of this terminal that its screen does not show.
    /// It waits for the daemon, so it can be taken to another thread.
    pub fn line_reader(&self) -> LineReader {
        LineReader {
            client: Arc::clone(&self.shared.client),
            session: self.shared.session.clone(),
        }
    }
}

/// Reads lines of a session one is attached to, by the numbers the
/// snapshots give them ([`Snapshot::lines`]).
#[derive(Clone)]
pub struct LineReader {
    client: Arc<Inner>,
    session: SessionId,
}

impl fmt::Debug for LineReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineReader")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl LineReader {
    /// The text of `lines`, from the first on: as many as the host gives at
    /// once, and none when the terminal does not hold the first one, or
    /// when `numbering` is over. Blocks until the daemon answers. Only for
    /// a numbering that a snapshot of the session gave.
    pub fn read(&self, numbering: u32, lines: Range<u64>) -> Result<Vec<LineText>, ClientError> {
        let count = lines.end.saturating_sub(lines.start);
        let request = ClientRequest::ReadLines {
            session: self.session.clone(),
            read: ReadLines {
                numbering,
                first: lines.start,
                count: u32::try_from(count).unwrap_or(u32::MAX),
            },
        };
        match self.client.request(request)? {
            ServerReply::Lines(lines) => Ok(lines),
            other => Err(unexpected(other)),
        }
    }
}

impl Drop for RemoteTerminal {
    fn drop(&mut self) {
        let shared = &self.shared;
        // Not when another terminal took this one's place: the daemon then
        // knows this client as attached through that one.
        if shared.client.unregister(&shared.session, shared) {
            shared
                .client
                .notify(ClientRequest::Detach(shared.session.clone()));
        }
    }
}
