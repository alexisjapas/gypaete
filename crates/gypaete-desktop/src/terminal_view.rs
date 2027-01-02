//! The terminal view: shows the terminal of one session and turns window
//! input into bytes for its program.
//!
//! The terminal itself is elsewhere, in the host of the session. The view
//! has a copy of its screen, kept up to date by the client library, and
//! never waits for the daemon on the UI thread.

mod selecting;

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Div, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Font, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Subscription, Task,
    UTF16Selection, Window, div, font, prelude::*,
};
use gypaete_client::{
    ClientError, CreateSession, ErrorCode, Holding, RemoteEvent, RemoteTerminal, SessionId,
    SessionInfo, StartSession, SwitchSession,
};
use gypaete_term::input::{self, Key, Modifiers, MouseAction, Wheel};
use gypaete_term::{GridSize, Modes, Snapshot};

use self::selecting::{Selecting, Target};
use crate::computers::{Computer, Daemons};
use crate::dictated::Sign;
use crate::drawn::{Drawn, Named as _};
use crate::metrics::Metrics;
use crate::terminal_element::{GridLayout, TerminalElement, to_hsla};
use crate::text_box::TextBox;
use crate::theme::{self, Words as _};
use crate::workspace::talk::{TalkEvent, TalkView};
use crate::zoom::{Px, px};

/// Monospace fonts tried in order when `GYPAETE_FONT` is not set. A bundled
/// font will replace this guesswork once there is a settings file.
const FONT_CANDIDATES: &[&str] = &[
    "JetBrains Mono",
    "Fira Code",
    "Fira Mono",
    "Iosevka",
    "Cascadia Code",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Menlo",
    "Consolas",
];

const FONT_SIZE: Pixels = gpui::px(14.);
/// Space between the edge of the view and the grid.
pub(crate) const PADDING: Px = Px(12.);
/// The height of the line that says, at the bottom of the view, that its
/// session is used from another window.
pub(crate) const AWAY_LINE: Px = Px(26.);
/// What is at stake when the files of a project are trusted.
const TRUST: &str = "An agent runs what the settings of a project say, such as its hooks. In its \
                     terminal it asks this by itself the first time; as a conversation it does \
                     not, so Gypaete asks it, once for each project.";
const AWAY: &str = "Has the size of another window. Click or type to use it here.";

/// Delay between two characters typed by `--bench-typing`: long enough for
/// each one to get its own frame, even on a 30 Hz display.
const BENCH_KEYSTROKE_INTERVAL: Duration = Duration::from_millis(40);
/// Time left to the window and the program to settle before and after.
const BENCH_SETTLE: Duration = Duration::from_millis(500);
/// A new line is typed after this many characters, so the screen scrolls.
const BENCH_LINE_LENGTH: u32 = 60;

/// The measurements of the application, taken by whichever view is shown.
pub(crate) type SharedMetrics = Rc<RefCell<Metrics>>;

/// What a view is asked to show.
#[derive(Clone, Debug)]
pub(crate) enum Open {
    /// A session that does not exist yet, on a computer.
    Create(Box<CreateSession>, Computer),
    /// A session that runs already.
    Attach(SessionId),
    /// A session that is stopped: it is started again, in a terminal of
    /// the size of the view, which then shows it.
    Start(SessionId),
    /// A session whose agent is to go on in its terminal, or without it
    /// (ADR 0072): `conversation` is which, and `trusted` whether the user
    /// said that the files of the project can be trusted.
    Switch {
        session: SessionId,
        conversation: bool,
        trusted: bool,
    },
}

/// What a view tells whoever holds it.
#[derive(Clone, Debug)]
pub(crate) enum ViewEvent {
    /// The session the view was asked to create exists.
    Created(Box<SessionInfo>),
    /// The stopped session the view was asked to start runs again.
    Started(Box<SessionInfo>),
    /// The view cannot show its session; it shows why instead.
    Failed(String),
    /// The session goes on as it was: why it could not be switched.
    NotSwitched(String),
    /// The session goes on as it was, as the user chose: they do not trust
    /// the files it would run on without its terminal.
    LeftInTerminal,
    /// The user wants to see what changed where the session works.
    ShowChanges,
    /// The agent of a conversation did something to the topics of its project,
    /// at this time.
    TopicsTouched(u64),
    /// The user wants to dictate in a box, or is done.
    Dictate(Entity<TextBox>),
    /// What was heard was not what the user sent: they corrected it.
    Corrected { heard: String, sent: String },
    /// `--bench-typing` has typed its last character.
    BenchDone,
}

enum State {
    /// The session is created, or started again, at the first layout, when
    /// the size of its grid is known: any earlier, its program would draw
    /// a first screen for a size that is only a guess.
    Unstarted(Open),
    /// The daemon was asked for the session and has not answered yet.
    Opening,
    Attached(Rc<RemoteTerminal>),
    Failed(String),
    /// An agent without its terminal does not ask whether the files of a
    /// project can be trusted, and runs what they say: it is asked here,
    /// once for each project, before this is done.
    Untrusted(Open),
}

pub(crate) struct TerminalView {
    /// What the session is asked of: the daemon of its computer.
    daemons: Daemons,
    state: State,
    /// What is drawn in the place of a terminal, for a session whose agent
    /// runs without one.
    talk: Option<(Entity<TalkView>, Subscription)>,
    /// The session, as the window names it, once the view opened it.
    session: Option<SessionId>,
    /// Asks the daemon for the session, then hands over what the session
    /// reports for as long as the view exists.
    session_task: Option<Task<()>>,
    bench_typing: Option<u32>,
    bench_task: Option<Task<()>>,
    /// What was typed while the session was being opened, sent once it is.
    typed_ahead: Vec<u8>,
    /// The user acted in this view since it was last without its terminal:
    /// the session takes the size of the view once it is there.
    takes: bool,
    /// What the view had of the size of its session when its connection was
    /// lost.
    held: Holding,
    /// The session has the size of another window, as of the last frame: it
    /// is shown whole, and a click only takes it back (ADR 0068).
    pub(crate) away: bool,
    /// The session is drawn whole, whatever its size: while it is that of
    /// another window, and until the first screen in the size of this one.
    whole: bool,
    /// What is being said, to be typed here.
    dictation: Option<Sign>,
    /// The button that took the session back and was not released yet.
    /// Nobody else hears of it.
    taking: Option<MouseButton>,
    /// The size of the grid that fits in the view, once it was laid out.
    grid: Option<(GridSize, (u16, u16))>,
    /// Reused from frame to frame: refilled in place by the terminal.
    pub(crate) snapshot: Snapshot,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) font: Font,
    pub(crate) font_size: Pixels,
    /// Where the cursor was last drawn, for input-method popups.
    pub(crate) cursor_bounds: Option<Bounds<Pixels>>,
    /// Where the grid was drawn in the last frame; `None` before the first.
    pub(crate) layout: Option<GridLayout>,
    /// The cell the pointer was last seen on: programs are told about
    /// movement from cell to cell, not from pixel to pixel.
    pointer_cell: Option<(u16, u16)>,
    selecting: Selecting,
    /// Keys typed in the window go to this terminal: it has the focus in
    /// the window, and the window has that of the desktop.
    pub(crate) focused: bool,
    /// The program was told where the focus is since the view attached to
    /// its session, if it asked to be.
    told_focus: bool,
    /// What tells the view that the focus moved.
    _focus: [Subscription; 3],
    pub(crate) metrics: SharedMetrics,
    /// Where the parts of the window were drawn.
    drawn: Drawn,
    /// Wheel movement not yet turned into whole lines.
    scroll_remainder: Pixels,
}

impl EventEmitter<ViewEvent> for TerminalView {}

impl TerminalView {
    /// A view on the session `open` describes. `bench_typing` makes it type
    /// that many characters into the session once it is attached.
    pub(crate) fn new(
        daemons: Daemons,
        open: Open,
        bench_typing: Option<u32>,
        (metrics, drawn): (SharedMetrics, Drawn),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let focus = [
            cx.on_focus(&focus_handle, window, Self::focus_moved),
            cx.on_blur(&focus_handle, window, Self::focus_moved),
            cx.observe_window_activation(window, Self::focus_moved),
        ];
        let mut view = Self {
            daemons,
            state: State::Opening,
            talk: None,
            session: None,
            session_task: None,
            bench_typing,
            bench_task: None,
            typed_ahead: Vec::new(),
            // What the view starts is for whoever asked for it here. A
            // session that runs is only taken if the user opens it.
            takes: !matches!(open, Open::Attach(_)),
            held: Holding::default(),
            away: false,
            whole: false,
            dictation: None,
            taking: None,
            grid: None,
            snapshot: Snapshot {
                // Until the first frame, so the window does not flash black.
                background: theme::current(cx).palette().background,
                ..Snapshot::default()
            },
            focus_handle,
            font: pick_font(cx),
            font_size: FONT_SIZE,
            cursor_bounds: None,
            layout: None,
            pointer_cell: None,
            selecting: Selecting::default(),
            focused: false,
            told_focus: false,
            _focus: focus,
            metrics,
            drawn,
            scroll_remainder: px(0.),
        };
        match open {
            Open::Attach(session) => view.open(Open::Attach(session), window, cx),
            open => view.state = State::Unstarted(open),
        }
        view
    }

    /// The session shown, as the window names it, once the view is
    /// attached to it.
    pub(crate) fn session(&self) -> Option<&SessionId> {
        self.terminal().and(self.session.as_ref())
    }

    /// Why the view shows no session, if it cannot.
    pub(crate) fn failure(&self) -> Option<&str> {
        match &self.state {
            State::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// The conversation it shows, if it is not a terminal.
    pub(crate) fn talk(&self) -> Option<&Entity<TalkView>> {
        self.talk.as_ref().map(|(talk, _)| talk)
    }

    /// How wide and how high a cell of its grid is, in pixels, once it was
    /// drawn.
    pub(crate) fn cell_pixels(&self) -> Option<(u16, u16)> {
        self.grid.map(|(_, cell)| cell)
    }

    /// Follows the session through another connection, after the previous
    /// one was lost: the session went on without us.
    pub(crate) fn reconnect(
        &mut self,
        daemons: Daemons,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.daemons = daemons;
        self.held = self
            .terminal()
            .map(|terminal| terminal.holding())
            .unwrap_or_default();
        if let Some(session) = self.session().cloned() {
            self.open(Open::Attach(session), window, cx);
        }
    }

    /// Gives the session the size of the grid that fits in the view, and
    /// creates the session the first time that size is known.
    pub(crate) fn layout(
        &mut self,
        grid: GridSize,
        cell_pixels: (u16, u16),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.grid = Some((grid, cell_pixels));
        match &self.state {
            State::Attached(terminal) => terminal.resize(grid, cell_pixels),
            State::Unstarted(Open::Create(create, computer)) => {
                let create = CreateSession {
                    size: grid,
                    cell_pixels,
                    ..CreateSession::clone(create)
                };
                let computer = computer.clone();
                self.open(Open::Create(Box::new(create), computer), window, cx);
            }
            // The size it is started with is the one just noted.
            State::Unstarted(open) => {
                let open = open.clone();
                self.open(open, window, cx);
            }
            State::Opening | State::Failed(_) | State::Untrusted(_) => {}
        }
    }

    /// Refills the view's snapshot with the current screen and lends it to
    /// the caller, who gives it back by assigning `snapshot`: its allocations
    /// are reused from frame to frame.
    pub(crate) fn take_snapshot(&mut self) -> Snapshot {
        let mut snapshot = std::mem::take(&mut self.snapshot);
        if let State::Attached(terminal) = &self.state {
            // Also asks for the next frame: a view that is drawn follows
            // its session, a view that is hidden costs nothing.
            terminal.snapshot(&mut snapshot);
        }
        snapshot
    }

    /// Whether the mouse is for the terminal itself, to select and paste:
    /// the program did not ask for it, or Shift is held, which by
    /// convention keeps it from a program that did.
    fn keeps_mouse(&self, held: gpui::Modifiers) -> bool {
        let modes = self
            .terminal()
            .map_or_else(Modes::default, |terminal| terminal.modes());
        held.shift || !modes.intersects(Modes::MOUSE)
    }

    /// Pastes the primary selection, where there is one.
    fn paste_primary(&mut self, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
            self.paste(&text);
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let _ = cx;
    }

    /// Asks the daemon for the session, away from the UI thread, and comes
    /// back with a terminal or with the reason there is none.
    fn open(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        // The session reports on a thread of the client library; the view
        // listens on the UI thread.
        let (sender, events) = async_channel::unbounded();
        let daemons = self.daemons.clone();
        let opened = open.clone();
        // What a session that is started again is started with: the size
        // of this view, and the environment a new session would have, which
        // another computer is not given.
        let starts = matches!(open, Open::Start(_) | Open::Switch { .. });
        let start = starts.then(|| {
            let (size, cell_pixels) = self.grid.unwrap_or_default();
            StartSession {
                env: crate::environment::for_a_session(),
                size,
                cell_pixels,
                ..StartSession::default()
            }
        });
        let opening = cx.background_spawn(async move {
            let start = start.unwrap_or_default();
            let (began, session) = match opened {
                Open::Create(create, computer) => {
                    let info = daemons.create_session(&computer, *create)?;
                    let session = info.id.clone();
                    (Some(ViewEvent::Created(Box::new(info))), session)
                }
                Open::Start(session) => {
                    let info = daemons.start_session(&session, start)?;
                    (Some(ViewEvent::Started(Box::new(info))), session)
                }
                Open::Switch {
                    session,
                    conversation,
                    trusted,
                } => {
                    let switch = SwitchSession {
                        conversation,
                        start,
                        trusted,
                    };
                    let info = daemons.switch_session(&session, switch)?;
                    (Some(ViewEvent::Started(Box::new(info))), session)
                }
                Open::Attach(session) => (None, session),
            };
            let terminal = daemons.attach(&session, move |event| {
                // Fails only when the view is gone.
                let _ = sender.try_send(event);
            })?;
            Ok::<_, ClientError>((began, session, terminal))
        });

        self.state = State::Opening;
        self.session_task = Some(cx.spawn_in(window, async move |this, cx| {
            match opening.await {
                Ok((began, session, terminal)) => {
                    let opened = this.update_in(cx, |this, window, cx| {
                        this.session = Some(session);
                        this.opened(began, terminal, window, cx);
                    });
                    if opened.is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.not_opened(open, &error, window, cx);
                    });
                    return;
                }
            }
            while let Ok(event) = events.recv().await {
                let alive = this.update(cx, |this, cx| this.handle_event(event, cx));
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// The view has its terminal. `began` is what to tell whoever holds
    /// the view of a session it created, or started again, for that.
    fn opened(
        &mut self,
        began: Option<ViewEvent>,
        terminal: RemoteTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let terminal = Rc::new(terminal);
        if terminal.is_conversation() {
            self.show_talk(&terminal, window, cx);
        } else {
            self.talk = None;
        }
        let held = std::mem::take(&mut self.held);
        if !std::mem::take(&mut self.takes) {
            terminal.resume(held);
        }
        if let Some((grid, cell_pixels)) = self.grid {
            terminal.resize(grid, cell_pixels);
        }
        let typed_ahead = std::mem::take(&mut self.typed_ahead);
        terminal.send_input(typed_ahead);
        self.state = State::Attached(terminal);
        self.told_focus = false;
        if let Some(began) = began {
            cx.emit(began);
        }
        if let Some(keystrokes) = self.bench_typing.take() {
            self.bench_task = Some(Self::bench(keystrokes, window, cx));
        }
        cx.notify();
    }

    /// Shows the conversation of a session that has one. It is the same page
    /// over another connection: what is being written stays.
    fn show_talk(
        &mut self,
        terminal: &Rc<RemoteTerminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((talk, _)) = &self.talk {
            talk.update(cx, |talk, cx| talk.reconnect(Rc::clone(terminal), cx));
            return;
        }
        let typed = std::mem::take(&mut self.typed_ahead);
        let typed = String::from_utf8_lossy(&typed).into_owned();
        let id = self.session.as_ref().map_or("", |session| session.as_str());
        let elsewhere = crate::computers::computer_of(id).is_some();
        let family = self.font.family.clone();
        let (terminal, drawn) = (Rc::clone(terminal), self.drawn.clone());
        let talk =
            cx.new(|cx| TalkView::new((terminal, elsewhere), &typed, family, drawn, window, cx));
        let heard = cx.subscribe(&talk, |_, _, event, cx| match event {
            TalkEvent::ShowChanges => cx.emit(ViewEvent::ShowChanges),
            TalkEvent::TopicsTouched(at) => cx.emit(ViewEvent::TopicsTouched(*at)),
            TalkEvent::Dictate(text) => cx.emit(ViewEvent::Dictate(text.clone())),
            TalkEvent::Corrected { heard, sent } => cx.emit(ViewEvent::Corrected {
                heard: heard.clone(),
                sent: sent.clone(),
            }),
        });
        if self.focus_handle.is_focused(window) {
            window.focus(&talk.focus_handle(cx), cx);
        }
        self.talk = Some((talk, heard));
    }

    /// The session could not be had: says why, or asks what is missing.
    fn not_opened(
        &mut self,
        open: Open,
        error: &ClientError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_untrusted = matches!(error, ClientError::Refused(refusal)
            if refusal.code == ErrorCode::NotTrusted);
        if is_untrusted {
            self.state = State::Untrusted(open);
            cx.notify();
            return;
        }
        // It runs as it did.
        if let Open::Switch { session, .. } = open {
            cx.emit(ViewEvent::NotSwitched(crate::describe(error)));
            self.open(Open::Attach(session), window, cx);
            return;
        }
        self.failed(error, cx);
    }

    /// What the user answered when asked whether the files of a project can
    /// be trusted: if not, the agent runs in its terminal, which asks by
    /// itself.
    fn trust(&mut self, trusts: bool, window: &mut Window, cx: &mut Context<Self>) {
        let State::Untrusted(open) = &self.state else {
            return;
        };
        let open = match open.clone() {
            Open::Create(mut create, computer) => {
                create.conversation = trusts;
                create.trusted = trusts;
                Open::Create(create, computer)
            }
            Open::Switch { session, .. } if !trusts => {
                cx.emit(ViewEvent::LeftInTerminal);
                Open::Attach(session)
            }
            Open::Switch {
                session,
                conversation,
                ..
            } => Open::Switch {
                session,
                conversation,
                trusted: true,
            },
            open => open,
        };
        self.open(open, window, cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn failed(&mut self, error: &ClientError, cx: &mut Context<Self>) {
        let reason = crate::describe(error);
        self.state = State::Failed(reason.clone());
        cx.emit(ViewEvent::Failed(reason));
        cx.notify();
    }

    /// Types `keystrokes` characters into the session, one at a time.
    fn bench(keystrokes: u32, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let executor = cx.background_executor().clone();
            let timer = |duration| executor.timer(duration);
            timer(BENCH_SETTLE).await;
            for index in 0..keystrokes {
                let byte = if (index + 1) % BENCH_LINE_LENGTH == 0 {
                    b'\r'
                } else {
                    b'a' + (index % 26) as u8
                };
                if this
                    .update(cx, |this, _| this.send_input(vec![byte]))
                    .is_err()
                {
                    return;
                }
                timer(BENCH_KEYSTROKE_INTERVAL).await;
            }
            timer(BENCH_SETTLE).await;
            let _ = this.update(cx, |_, cx| cx.emit(ViewEvent::BenchDone));
        })
    }

    /// The user acts in this view: from here on its session has the size of
    /// the view, if it had that of another window. Returns whether it had.
    pub(crate) fn take(&mut self) -> bool {
        match &self.state {
            State::Attached(terminal) => terminal.take(),
            State::Unstarted(_) | State::Opening => {
                self.takes = true;
                false
            }
            State::Failed(_) | State::Untrusted(_) => false,
        }
    }

    /// The size its session has when it is used from here.
    #[cfg(test)]
    pub(crate) fn room(&self) -> Option<GridSize> {
        self.grid.map(|(grid, _)| grid.at_least_min())
    }

    /// Whether to draw all of a screen of this size, where `room` fits.
    pub(crate) fn draws_whole(&mut self, screen: GridSize, room: GridSize) -> bool {
        self.whole = self.away || (self.whole && screen != room.at_least_min());
        self.whole
    }

    fn terminal(&self) -> Option<&RemoteTerminal> {
        match &self.state {
            State::Attached(terminal) => Some(terminal),
            _ => None,
        }
    }

    fn handle_event(&mut self, event: RemoteEvent, cx: &mut Context<Self>) {
        match event {
            RemoteEvent::Screen => {
                self.metrics.borrow_mut().output_received();
                // The first screen since the view attached: what the
                // program asked for is known. One that listens for the
                // focus may have last heard that it lost it, from a window
                // that was closed since; it is told that it has it. A view
                // without the focus says nothing: that is what a program
                // that was told nothing assumes.
                if !std::mem::replace(&mut self.told_focus, true) && self.focused {
                    self.report_focus();
                }
                cx.notify();
            }
            RemoteEvent::Conversation => {
                if let Some((talk, _)) = &self.talk {
                    talk.update(cx, TalkView::heard);
                }
            }
            RemoteEvent::ClipboardStore(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            // The list of sessions says the same, and whoever shows it is
            // told by the daemon: nothing to add here.
            RemoteEvent::Title(_)
            | RemoteEvent::Bell
            | RemoteEvent::Exited(_)
            | RemoteEvent::Stopped
            | RemoteEvent::Closed
            | RemoteEvent::Disconnected => {}
        }
    }

    fn send_input(&mut self, bytes: Vec<u8>) {
        // The size first: what is typed is for a program that has it.
        self.take();
        match &self.state {
            State::Attached(terminal) => {
                terminal.send_input(bytes);
                self.metrics.borrow_mut().input_sent(Instant::now());
            }
            // Opening a session takes a moment, and nobody waits for it
            // before typing.
            State::Unstarted(_) | State::Opening => self.typed_ahead.extend(bytes),
            State::Failed(_) | State::Untrusted(_) => {}
        }
    }

    /// Puts what was said in the program, apart from what is said next.
    pub(crate) fn dictate(&mut self, words: &str) {
        self.paste(&format!("{words} "));
    }

    /// Shows over the terminal that the microphone is open for it, or no
    /// longer does.
    pub(crate) fn show_dictation(&mut self, sign: Option<Sign>, cx: &mut Context<Self>) {
        self.dictation = sign;
        cx.notify();
    }

    fn paste(&mut self, text: &str) {
        let modes = self
            .terminal()
            .map_or_else(Modes::default, |terminal| terminal.modes());
        self.send_input(input::encode_paste(text, modes));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let held = keystroke.modifiers;

        // The platform key (Super, Command) belongs to the desktop.
        if held.platform {
            return;
        }

        if held.control && held.shift && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste(&text);
            }
            cx.stop_propagation();
            return;
        }
        if held.control && held.shift && keystroke.key == "c" {
            // Never passed on as Control-C, selection or not: the key that
            // copies must not be one that interrupts the program.
            self.copy(Target::Clipboard, cx);
            cx.stop_propagation();
            return;
        }

        // While the session is being opened its modes are not known yet.
        // Keys typed then are kept like text is, encoded as for a program
        // that asked for nothing, which is what one that just started is.
        let modes = self
            .terminal()
            .map_or_else(Modes::default, |terminal| terminal.modes());
        if let Some(terminal) = self.terminal()
            && held.shift
            && !modes.contains(Modes::ALT_SCREEN)
        {
            let page = i32::from(terminal.size().rows.saturating_sub(1).max(1));
            let lines = match keystroke.key.as_str() {
                "pageup" => Some(page),
                "pagedown" => Some(-page),
                _ => None,
            };
            if let Some(lines) = lines {
                terminal.scroll(lines);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        let modifiers = translate_modifiers(held);
        let Some(key) = translate_key(keystroke, event.prefer_character_input) else {
            // Plain text: left to the input handler below, which also
            // receives what dead keys and input methods compose.
            return;
        };
        if let Some(bytes) = input::encode_key(key, modifiers, modes) {
            self.send_input(bytes);
        }
        // A key we recognize must not also be inserted as text.
        cx.stop_propagation();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // No frame yet means nothing to scroll.
        let (Some(layout), Some(modes)) = (
            self.layout,
            self.terminal().map(|terminal| terminal.modes()),
        ) else {
            return;
        };
        let line_height = layout.cell.height;
        self.scroll_remainder += event.delta.pixel_delta(line_height).y;
        let lines = (self.scroll_remainder / line_height).trunc();
        if lines == 0. {
            return;
        }
        self.scroll_remainder -= line_height * lines;

        let (col, row) = layout.cell_at(event.position);
        let modifiers = translate_modifiers(event.modifiers);
        match input::wheel(lines as i32, col, row, modifiers, modes) {
            Wheel::Input(bytes) => self.send_report(bytes),
            Wheel::History(lines) => {
                if let Some(terminal) = self.terminal() {
                    terminal.scroll(lines);
                    cx.notify();
                }
            }
            Wheel::Ignored => {}
        }
    }

    /// Sends the program something it asked to be told about. Not counted
    /// as input for the latency statistics: nothing says the program will
    /// react to it.
    fn send_report(&mut self, bytes: Vec<u8>) {
        if let Some(terminal) = self.terminal() {
            terminal.send_report(bytes);
        }
    }

    /// The focus moved, in the window or to and from the window.
    fn focus_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((talk, _)) = &self.talk {
            // What has the keys is the box that is written in.
            if self.focus_handle.is_focused(window) {
                window.focus(&talk.focus_handle(cx), cx);
            }
            return;
        }
        let focused = self.focus_handle.is_focused(window) && window.is_window_active();
        if std::mem::replace(&mut self.focused, focused) == focused {
            return;
        }
        self.report_focus();
        // The cursor is not drawn the same with and without the focus.
        cx.notify();
    }

    /// Tells the program whether its terminal has the focus, if it asked
    /// to be told.
    fn report_focus(&mut self) {
        let Some(modes) = self.terminal().map(|terminal| terminal.modes()) else {
            return;
        };
        if let Some(bytes) = input::encode_focus(self.focused, modes) {
            self.told_focus = true;
            self.send_report(bytes);
        }
    }

    /// Tells the program about a mouse event, if it asked for such events.
    fn report_mouse(
        &mut self,
        action: MouseAction,
        position: Point<Pixels>,
        held: gpui::Modifiers,
    ) {
        let (Some(layout), Some(modes)) = (
            self.layout,
            self.terminal().map(|terminal| terminal.modes()),
        ) else {
            return;
        };
        let (col, row) = layout.cell_at(position);
        if let Some(bytes) = input::encode_mouse(action, col, row, translate_modifiers(held), modes)
        {
            self.send_report(bytes);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        // The click that takes the session back only does that: what was
        // under the pointer is about to move.
        if self.take() || self.away {
            self.taking = Some(event.button);
            cx.notify();
            return;
        }
        if self.keeps_mouse(event.modifiers) {
            match event.button {
                MouseButton::Left => {
                    let shift = event.modifiers.shift;
                    self.start_selection(event.position, event.click_count, shift, cx);
                }
                MouseButton::Middle => self.paste_primary(cx),
                _ => {}
            }
            return;
        }
        if let Some(button) = translate_button(event.button) {
            self.report_mouse(MouseAction::Press(button), event.position, event.modifiers);
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self
            .taking
            .take_if(|button| *button == event.button)
            .is_some()
        {
            return;
        }
        if self.is_selecting() && event.button == MouseButton::Left {
            // The press was not for the program: neither is the release,
            // even if the program asked for the mouse in between.
            self.end_selection(cx);
            return;
        }
        if let Some(button) = translate_button(event.button) {
            self.report_mouse(
                MouseAction::Release(button),
                event.position,
                event.modifiers,
            );
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        // A pointer that passes over a session used elsewhere is not news for
        // its program.
        if self.away || self.taking.is_some() {
            return;
        }
        // A drag that selects goes on outside of the view: the element that
        // draws the terminal passes it on, wherever the pointer is.
        let Some(layout) = self.layout.filter(|_| !self.is_selecting()) else {
            return;
        };
        let cell = layout.cell_at(event.position);
        if self.pointer_cell.replace(cell) == Some(cell) {
            return;
        }
        let button = event.pressed_button.and_then(translate_button);
        self.report_mouse(MouseAction::Move(button), event.position, event.modifiers);
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.away = self.terminal().is_some_and(|terminal| terminal.is_taken());
        if let State::Failed(reason) = &self.state {
            // In place of the session, the reason there is none to show.
            let colors = theme::current(cx).colors();
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .p(px(16.))
                .text_center()
                .bg(colors.background)
                .text_color(colors.text)
                .track_focus(&self.focus_handle)
                .child(
                    div()
                        .font_family(theme::TITLE_FONT)
                        .text_size(theme::PAGE_TITLE_SIZE)
                        .child("This tab could not be opened"),
                )
                .child(
                    div()
                        .max_w(px(560.))
                        .text_color(colors.dim)
                        .child(SharedString::from(format!("{reason}."))),
                );
        }

        if matches!(self.state, State::Untrusted(_)) {
            return self.trust_question(cx);
        }
        if let Some((talk, _)) = &self.talk {
            talk.update(cx, |talk, _| talk.draw_in_a_line(false));
            return div()
                .size_full()
                .track_focus(&self.focus_handle)
                .child(talk.clone());
        }

        let mut root = div()
            .relative()
            .size_full()
            .p(PADDING)
            .bg(to_hsla(self.snapshot.background))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_any_mouse_down(cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move));
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            root = root
                .on_mouse_up(button, cx.listener(Self::on_mouse_up))
                // A button pressed on the terminal and released elsewhere is
                // released all the same: the program must hear about it.
                .on_mouse_up_out(button, cx.listener(Self::on_mouse_up));
        }
        let colors = theme::current(cx).colors();
        let dictation = self.dictation.as_ref().map(|sign| {
            sign.draw(colors)
                .named(&self.drawn, || "dictation".to_owned())
                .absolute()
                .right(PADDING)
                .bottom(PADDING)
                .max_w_full()
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.raised)
        });
        root.child(TerminalElement::new(cx.entity()))
            .children(self.away.then(|| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(AWAY_LINE)
                    .px(PADDING)
                    .flex()
                    .items_center()
                    .bg(colors.raised)
                    .border_t_1()
                    .border_color(colors.line)
                    .text_color(colors.text)
                    .text_size(px(13.))
                    .cursor_pointer()
                    .child(div().min_w_0().truncate().child(AWAY))
            }))
            .children(dictation)
    }
}

impl TerminalView {
    /// Asked in the place of the session, before its agent runs without its
    /// terminal where nobody said that the files can be trusted.
    fn trust_question(&self, cx: &mut Context<Self>) -> Div {
        let colors = theme::current(cx).colors();
        let directory = match &self.state {
            State::Untrusted(Open::Create(create, _)) => create.cwd.clone(),
            _ => String::new(),
        };
        let button = |id: &'static str, words: &'static str, main: bool| {
            let (ground, text, border) = if main {
                (colors.accent, colors.on_accent, colors.accent)
            } else {
                (colors.raised, colors.text, colors.line)
            };
            div()
                .id(id)
                .named(&self.drawn, || id.to_owned())
                .relative()
                .px(px(14.))
                .py(px(5.))
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .bg(ground)
                .text_color(text)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.accent))
                .ours()
                .child(words)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .p(px(16.))
            .text_center()
            .bg(colors.background)
            .text_color(colors.text)
            .track_focus(&self.focus_handle)
            .child(
                div()
                    .font_family(theme::TITLE_FONT)
                    .text_size(theme::PAGE_TITLE_SIZE)
                    .child("Do you trust the files of this project?"),
            )
            .children((!directory.is_empty()).then(|| {
                div()
                    .font_family(self.font.family.clone())
                    .text_size(px(13.))
                    .child(SharedString::from(directory))
            }))
            .child(div().max_w(px(560.)).text_color(colors.dim).child(TRUST))
            .child(
                div()
                    .pt(px(6.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(10.))
                    .child(button("trust", "Trust them", true).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.trust(true, window, cx)
                        }),
                    ))
                    .child(
                        button("in-its-terminal", "Use its terminal", false).on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.trust(false, window, cx);
                            },
                        )),
                    ),
            )
    }
}

impl Focusable for TerminalView {
    /// What has the keys while the session is shown: its terminal, or the box
    /// of its conversation.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.talk {
            Some((talk, _)) => talk.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

/// Text input from the platform: typed characters, composed characters (dead
/// keys) and what an input method commits. A terminal has no editable text of
/// its own, so everything about ranges and marked text is declined: text in
/// the middle of composition is not shown yet, only its result is sent.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // An empty selection, rather than none, is what tells the platform
        // that text can be typed here.
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.send_input(text.as_bytes().to_vec());
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, _: &mut Context<Self>) {
        if let Some(text) = item.text() {
            TerminalView::paste(self, &text);
        }
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn translate_modifiers(held: gpui::Modifiers) -> Modifiers {
    Modifiers {
        shift: held.shift,
        alt: held.alt,
        control: held.control,
    }
}

/// Maps a button to one a terminal can report; the navigation buttons of a
/// mouse have no terminal equivalent.
fn translate_button(button: MouseButton) -> Option<input::MouseButton> {
    match button {
        MouseButton::Left => Some(input::MouseButton::Left),
        MouseButton::Middle => Some(input::MouseButton::Middle),
        MouseButton::Right => Some(input::MouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

/// Maps a keystroke to a terminal key, or `None` when it is plain text.
fn translate_key(keystroke: &Keystroke, prefer_character_input: bool) -> Option<Key> {
    let held = keystroke.modifiers;
    let key = match keystroke.key.as_str() {
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        name => {
            if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                return Some(Key::Function(number));
            }
            // Characters matter as keys only with Control or Alt, and not
            // when the platform says the modifiers are part of typing a
            // character (AltGr on Windows).
            if !(held.control || held.alt) || prefer_character_input {
                return None;
            }
            if name == "space" {
                return Some(Key::Char(' '));
            }
            let mut characters = name.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) => Key::Char(character),
                _ => return None,
            }
        }
    };
    Some(key)
}

/// Picks the terminal font: `GYPAETE_FONT` if set, else the first installed
/// candidate, else the platform's generic monospace font.
pub(crate) fn pick_font(cx: &App) -> Font {
    if let Some(family) = std::env::var("GYPAETE_FONT")
        .ok()
        .filter(|family| !family.is_empty())
    {
        return font(SharedString::from(family));
    }
    let installed = cx.text_system().all_font_names();
    let family = FONT_CANDIDATES
        .iter()
        .find(|candidate| installed.iter().any(|name| name == *candidate))
        .copied()
        .unwrap_or("monospace");
    font(family)
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers as Held;

    use super::*;

    fn keystroke(key: &str, modifiers: Held) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: None,
        }
    }

    #[test]
    fn named_keys_are_keys_whatever_the_modifiers() {
        assert_eq!(
            translate_key(&keystroke("enter", Held::default()), false),
            Some(Key::Enter)
        );
        assert_eq!(
            translate_key(&keystroke("pageup", Held::default()), false),
            Some(Key::PageUp)
        );
        assert_eq!(
            translate_key(&keystroke("f5", Held::default()), false),
            Some(Key::Function(5))
        );
    }

    #[test]
    fn characters_are_keys_only_with_control_or_alt() {
        let control = Held {
            control: true,
            ..Held::default()
        };
        let alt = Held {
            alt: true,
            ..Held::default()
        };

        assert_eq!(translate_key(&keystroke("c", Held::default()), false), None);
        // The letter F is text, not a function key.
        assert_eq!(translate_key(&keystroke("f", Held::default()), false), None);
        assert_eq!(
            translate_key(&keystroke("c", control), false),
            Some(Key::Char('c'))
        );
        assert_eq!(
            translate_key(&keystroke("space", control), false),
            Some(Key::Char(' '))
        );
        assert_eq!(
            translate_key(&keystroke("b", alt), false),
            Some(Key::Char('b'))
        );
        assert_eq!(
            translate_key(&keystroke("q", alt), true),
            None,
            "the platform asked for character input"
        );
    }
}
