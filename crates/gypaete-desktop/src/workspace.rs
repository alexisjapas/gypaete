//! The window: the sessions of the daemon on the left, the terminal of one
//! of them on the right.
//!
//! Sessions belong to the daemon. Closing the window ends none of them, and
//! opening it again finds them as they are. If the daemon itself goes away,
//! the window connects to the next one, which has found the same sessions.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Pixels,
    SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use gypaete_client::{
    Client, ClientError, ClientEvent, CreateSession, RuntimeDir, SessionId, SessionInfo,
};
use gypaete_term::Palette;

use crate::cli::Options;
use crate::terminal_element::to_hsla;
use crate::terminal_view::{Open, PADDING, SharedMetrics, TerminalView, ViewEvent, pick_font};
use crate::{Failure, describe};

pub(crate) const WINDOW_TITLE: &str = "Gypaete";

/// How this program names itself to a daemon.
const SOFTWARE: &str = concat!("gypaete-desktop ", env!("CARGO_PKG_VERSION"));

const SIDEBAR_WIDTH: Pixels = px(200.);
const TEXT_SIZE: Pixels = px(13.);

/// How to reach the daemon.
#[derive(Clone, Debug)]
pub(crate) struct Connector {
    pub(crate) runtime_dir: RuntimeDir,
    /// The program to start a daemon with when none is running; `None` to
    /// only ever connect to one that is.
    pub(crate) daemon_program: Option<PathBuf>,
}

/// A connection to the daemon, with what it knew when the connection was
/// made and what it reports since.
pub(crate) struct Connection {
    client: Client,
    events: async_channel::Receiver<ClientEvent>,
    sessions: Vec<SessionInfo>,
}

impl Connector {
    /// Connects to the daemon and asks for its sessions. This waits for the
    /// daemon: not to be called on the UI thread once the window is open.
    pub(crate) fn connect(&self) -> Result<Connection, ClientError> {
        // The daemon reports on a thread of the client library; the window
        // listens on the UI thread.
        let (sender, events) = async_channel::unbounded();
        let on_event = move |event| {
            // Fails only when the window is gone.
            let _ = sender.try_send(event);
        };
        let client = match &self.daemon_program {
            Some(program) => {
                Client::connect_or_start(&self.runtime_dir, program, SOFTWARE, on_event)
            }
            None => Client::connect(&self.runtime_dir.daemon_socket(), SOFTWARE, on_event),
        }?;
        // In this order: a session that appears in between is in both the
        // list and the events, which is harmless; the other way round it
        // would be in neither.
        client.subscribe()?;
        let sessions = client.list_sessions()?;
        Ok(Connection {
            client,
            events,
            sessions,
        })
    }
}

/// A view and what keeps the window listening to it.
struct Shown {
    view: Entity<TerminalView>,
    _subscription: Subscription,
}

enum Selection {
    Nothing,
    /// A session that is being created, or that could not be.
    Starting(Shown),
    Session(SessionId),
}

pub(crate) struct Workspace {
    connector: Connector,
    /// `None` while the connection to the daemon is lost.
    client: Option<Client>,
    /// Why the connection could not be made again, once that was tried.
    disconnected: Option<String>,
    reconnecting: bool,
    /// The sessions of the daemon, oldest first.
    pub(crate) sessions: Vec<SessionInfo>,
    /// The sessions looked at since the window opened. A session that is
    /// not shown asks the daemon for nothing.
    views: HashMap<SessionId, Shown>,
    selection: Selection,
    /// Has the focus when no terminal is shown.
    focus_handle: FocusHandle,
    font_family: SharedString,
    metrics: SharedMetrics,
    print_metrics: bool,
    /// `--bench-typing`: the window closes when the typing is done.
    bench: bool,
    failure: Failure,
    events_task: Option<Task<()>>,
    _quit: Subscription,
}

impl Workspace {
    pub(crate) fn new(
        connector: Connector,
        connection: Connection,
        options: &Options,
        metrics: SharedMetrics,
        failure: Failure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let quit = cx.on_app_quit(|this, _| {
            this.report_metrics();
            async {}
        });
        let mut workspace = Self {
            connector,
            client: None,
            disconnected: None,
            reconnecting: false,
            sessions: Vec::new(),
            views: HashMap::new(),
            selection: Selection::Nothing,
            focus_handle: cx.focus_handle(),
            font_family: pick_font(cx).family,
            metrics,
            print_metrics: options.metrics,
            bench: options.bench_typing.is_some(),
            failure,
            events_task: None,
            _quit: quit,
        };
        workspace.adopt(connection, window, cx);

        // What was asked for on the command line; failing that the most
        // recent session; failing that a shell, as a terminal would open.
        if options.bench_typing.is_some()
            || !options.program.is_empty()
            || workspace.sessions.is_empty()
        {
            let create = session_to_create(&options.program);
            workspace.start(create, options.bench_typing, window, cx);
        } else if let Some(latest) = workspace.sessions.last().map(|session| session.id.clone()) {
            workspace.select(latest, window, cx);
        }
        workspace
    }

    /// The view in the right part of the window, if there is one.
    pub(crate) fn shown_view(&self) -> Option<&Entity<TerminalView>> {
        match &self.selection {
            Selection::Nothing => None,
            Selection::Starting(shown) => Some(&shown.view),
            Selection::Session(session) => self.views.get(session).map(|shown| &shown.view),
        }
    }

    /// The session whose terminal is shown.
    pub(crate) fn selected(&self) -> Option<&SessionId> {
        match &self.selection {
            Selection::Session(session) => Some(session),
            Selection::Nothing | Selection::Starting(_) => None,
        }
    }

    /// Why there is no connection to the daemon, if one could not be made.
    #[cfg(test)]
    pub(crate) fn disconnected(&self) -> Option<&str> {
        self.disconnected.as_deref()
    }

    // ---------------------------------------------------------- Connection

    /// Takes a new connection as the one to work with, and brings what is
    /// shown in line with what its daemon knows.
    fn adopt(&mut self, connection: Connection, window: &mut Window, cx: &mut Context<Self>) {
        let Connection {
            client,
            events,
            sessions,
        } = connection;
        self.sessions = sessions;
        self.sessions.sort_by_key(|session| session.created_unix_ms);
        self.disconnected = None;

        // Sessions that ended while we were away are gone; the others are
        // followed through the new connection.
        let known = |session: &SessionId| self.sessions.iter().any(|known| known.id == *session);
        let gone: Vec<SessionId> = self.views.keys().filter(|id| !known(id)).cloned().collect();
        for session in gone {
            self.forget(&session);
        }
        if let Some(selected) = self.selected()
            && !self.sessions.iter().any(|known| known.id == *selected)
        {
            self.selection = self.latest();
        }
        for shown in self.views.values() {
            let client = client.clone();
            shown
                .view
                .update(cx, |view, cx| view.reconnect(client, window, cx));
        }
        self.client = Some(client);
        self.show_selection(window, cx);

        self.events_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.handle_event(event, window, cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    fn handle_event(&mut self, event: ClientEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                let selected = self.selected() == Some(&info.id);
                self.remember(info);
                if selected {
                    self.show_title(window);
                }
                cx.notify();
            }
            ClientEvent::SessionRemoved(session) => {
                let index = self.forget(&session);
                if self.selected() == Some(&session) {
                    // The session that took its place in the list, or the
                    // last one.
                    let next = index.min(self.sessions.len().saturating_sub(1));
                    self.selection = match self.sessions.get(next) {
                        Some(next) => Selection::Session(next.id.clone()),
                        None => Selection::Nothing,
                    };
                    self.show_selection(window, cx);
                }
                cx.notify();
            }
            ClientEvent::Disconnected => {
                self.client = None;
                self.reconnect(window, cx);
                cx.notify();
            }
        }
    }

    /// Connects again, away from the UI thread. The sessions did not wait
    /// for us: a daemon that is running, or the one this starts, has them.
    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reconnecting {
            return;
        }
        self.reconnecting = true;
        let connector = self.connector.clone();
        let connecting = cx.background_spawn(async move { connector.connect() });
        cx.spawn_in(window, async move |this, cx| {
            let connected = connecting.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.reconnecting = false;
                match connected {
                    Ok(connection) => this.adopt(connection, window, cx),
                    // Not tried again until the user asks: nothing here runs
                    // on a timer.
                    Err(error) => this.disconnected = Some(describe(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ Sessions

    /// Records what the daemon says of a session, new or known.
    fn remember(&mut self, info: SessionInfo) {
        match self.sessions.iter_mut().find(|known| known.id == info.id) {
            Some(known) => *known = info,
            None => {
                self.sessions.push(info);
                self.sessions.sort_by_key(|session| session.created_unix_ms);
            }
        }
    }

    /// Drops a session that no longer exists, and returns where it was in
    /// the list.
    fn forget(&mut self, session: &SessionId) -> usize {
        self.views.remove(session);
        let index = self.sessions.iter().position(|known| known.id == *session);
        if let Some(index) = index {
            self.sessions.remove(index);
        }
        index.unwrap_or(self.sessions.len())
    }

    /// Starts a program in a new session and shows it.
    pub(crate) fn start(
        &mut self,
        create: CreateSession,
        bench_typing: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let metrics = self.metrics.clone();
        let view = cx.new(|cx| {
            TerminalView::new(
                client,
                Open::Create(create),
                bench_typing,
                metrics,
                window,
                cx,
            )
        });
        let subscription = cx.subscribe_in(&view, window, Self::on_view_event);
        self.selection = Selection::Starting(Shown {
            view,
            _subscription: subscription,
        });
        self.show_selection(window, cx);
    }

    pub(crate) fn select(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sessions.iter().any(|known| known.id == session) {
            return;
        }
        self.selection = Selection::Session(session);
        self.show_selection(window, cx);
    }

    /// What to show when what was shown is gone: the most recent session.
    fn latest(&self) -> Selection {
        match self.sessions.last() {
            Some(latest) => Selection::Session(latest.id.clone()),
            None => Selection::Nothing,
        }
    }

    /// Moves the selection by `step` sessions, around the ends of the list.
    fn select_neighbour(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sessions.len() as isize;
        if count == 0 {
            return;
        }
        let current = self
            .selected()
            .and_then(|selected| self.sessions.iter().position(|known| known.id == *selected));
        let next = match current {
            Some(current) => (current as isize + step).rem_euclid(count),
            None if step < 0 => count - 1,
            None => 0,
        };
        let session = self.sessions[next as usize].id.clone();
        self.select(session, window, cx);
    }

    /// Ends a session. It leaves the list when the daemon says it is gone.
    fn close(&mut self, session: &SessionId, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let session = session.clone();
        cx.background_spawn(async move {
            if let Err(error) = client.close_session(&session) {
                log::warn!("cannot close session {session}: {}", describe(&error));
            }
        })
        .detach();
    }

    fn close_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.selection {
            Selection::Nothing => {}
            // A session that is still being created, or was not: only the
            // view goes. If the session comes to exist, it is in the list.
            Selection::Starting(_) => {
                self.selection = self.latest();
                self.show_selection(window, cx);
            }
            Selection::Session(session) => {
                let session = session.clone();
                self.close(&session, cx);
            }
        }
    }

    /// Makes the window show what is selected: its view, created if this is
    /// the first look at the session, with the focus and the title.
    fn show_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Selection::Session(session), Some(client)) = (&self.selection, &self.client)
            && !self.views.contains_key(session)
        {
            let (client, session, metrics) =
                (client.clone(), session.clone(), self.metrics.clone());
            let open = Open::Attach(session.clone());
            let view = cx.new(|cx| TerminalView::new(client, open, None, metrics, window, cx));
            let subscription = cx.subscribe_in(&view, window, Self::on_view_event);
            self.views.insert(
                session,
                Shown {
                    view,
                    _subscription: subscription,
                },
            );
        }
        let focus = match self.shown_view() {
            Some(view) => view.read(cx).focus_handle.clone(),
            None => self.focus_handle.clone(),
        };
        window.focus(&focus, cx);
        self.show_title(window);
        cx.notify();
    }

    fn show_title(&self, window: &mut Window) {
        let label = self
            .selected()
            .and_then(|selected| self.sessions.iter().find(|known| known.id == *selected))
            .map(SessionInfo::label)
            .filter(|label| !label.is_empty());
        match label {
            Some(label) => window.set_window_title(&format!("{label} — {WINDOW_TITLE}")),
            None => window.set_window_title(WINDOW_TITLE),
        }
    }

    fn on_view_event(
        &mut self,
        view: &Entity<TerminalView>,
        event: &ViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ViewEvent::Created(info) => {
                // Only if the daemon has not announced the session yet: what
                // it has said since is more recent than this description,
                // which dates from when the session was created.
                if !self.sessions.iter().any(|known| known.id == info.id) {
                    self.remember(info.clone());
                }
                // Unless the user has moved on to something else meanwhile.
                let starting = std::mem::replace(&mut self.selection, Selection::Nothing);
                self.selection = match starting {
                    Selection::Starting(shown) if shown.view == *view => {
                        self.views.insert(info.id.clone(), shown);
                        Selection::Session(info.id.clone())
                    }
                    other => other,
                };
                self.show_selection(window, cx);
            }
            ViewEvent::Failed(reason) => {
                if self.bench {
                    if let Ok(mut failure) = self.failure.lock() {
                        *failure = Some(reason.clone());
                    }
                    cx.quit();
                }
            }
            ViewEvent::BenchDone => {
                self.report_metrics();
                // The session was only there to be typed into.
                if let (Some(client), Some(session)) = (&self.client, self.selected())
                    && let Err(error) = client.close_session(session)
                {
                    log::warn!("cannot close session {session}: {}", describe(&error));
                }
                cx.quit();
            }
        }
    }

    /// Prints the measurements, once, if they were asked for.
    fn report_metrics(&mut self) {
        if self.print_metrics {
            eprint!("{}", self.metrics.borrow().report(Instant::now()));
            self.print_metrics = false;
        }
    }

    // --------------------------------------------------------------- Input

    /// The keys of the window itself, taken before the terminal sees them.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.client.is_none() {
            // Nothing can be typed into a session we cannot reach: any key
            // asks to try again.
            self.reconnect(window, cx);
            cx.stop_propagation();
            return;
        }
        let held = event.keystroke.modifiers;
        if !held.control || held.alt || held.platform {
            return;
        }
        match (event.keystroke.key.as_str(), held.shift) {
            ("t", true) => self.start(session_to_create(&[]), None, window, cx),
            ("w", true) => self.close_selected(window, cx),
            ("tab", false) => self.select_neighbour(1, window, cx),
            ("tab", true) => self.select_neighbour(-1, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// What to ask the daemon for: `program` with its arguments, or a shell,
/// started where this application was and with its environment. The size is
/// set by the view that will show the session.
pub(crate) fn session_to_create(program: &[String]) -> CreateSession {
    let mut words = program.iter().cloned();
    CreateSession {
        program: words.next().unwrap_or_default(),
        args: words.collect(),
        cwd: std::env::current_dir()
            .ok()
            .and_then(|cwd| cwd.into_os_string().into_string().ok())
            .unwrap_or_default(),
        env: std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect(),
        ..CreateSession::default()
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::default();
        let (background, foreground) = (palette.background, palette.foreground);
        let panel = to_hsla(background.mix(foreground, 0.05));
        let hovered = to_hsla(background.mix(foreground, 0.10));
        let chosen = to_hsla(background.mix(foreground, 0.17));
        let border = to_hsla(background.mix(foreground, 0.14));
        let dim = to_hsla(foreground.mix(background, 0.45));
        let text = to_hsla(foreground);

        let selected = self.selected().cloned();
        let mut list = div()
            .id("sessions")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (index, session) in self.sessions.iter().enumerate() {
            let state = session.exit.map(|exit| match exit.code {
                Some(code) => format!("exited {code}"),
                None => "exited".to_owned(),
            });
            let (to_select, to_close) = (session.id.clone(), session.id.clone());
            let mut row = div()
                .id(("session", index))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .cursor_pointer()
                .hover(move |style| style.bg(hovered))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(to_select.clone(), window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(session.label().to_owned())),
                );
            if selected.as_ref() == Some(&session.id) {
                row = row.bg(chosen);
            }
            if let Some(state) = state {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_color(dim)
                        .child(SharedString::from(state)),
                );
            }
            row = row.child(
                div()
                    .id(("close", index))
                    .flex_shrink_0()
                    .px_1()
                    .text_color(dim)
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close(&to_close, cx);
                        // Closing a session is not selecting it.
                        cx.stop_propagation();
                    }))
                    .child("×"),
            );
            list = list.child(row);
        }

        let sidebar = div()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(panel)
            .border_r_1()
            .border_color(border)
            .child(list)
            .child(
                div()
                    .id("new-session")
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(border)
                    .text_color(dim)
                    .cursor_pointer()
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start(session_to_create(&[]), None, window, cx);
                    }))
                    .child("+ New session"),
            );

        let shown: AnyElement = match self.shown_view() {
            Some(view) => view.clone().into_any_element(),
            None => div()
                .size_full()
                .p(PADDING)
                .text_color(dim)
                .child("No session. Ctrl+Shift+T starts one.")
                .into_any_element(),
        };
        let mut main = div().flex_1().min_w_0().h_full().flex().flex_col();
        if self.client.is_none() {
            let notice = match &self.disconnected {
                Some(reason) => format!(
                    "No connection to the daemon: {reason}. Press a key or click here to try again."
                ),
                None => "Connecting to the daemon again…".to_owned(),
            };
            main = main.child(
                div()
                    .id("disconnected")
                    .px_2()
                    .py_1()
                    .bg(to_hsla(palette.ansi[3]))
                    .text_color(to_hsla(background))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.reconnect(window, cx);
                    }))
                    .child(SharedString::from(notice)),
            );
        }
        main = main.child(div().flex_1().min_h_0().child(shown));

        div()
            .size_full()
            .flex()
            .bg(to_hsla(background))
            .text_color(text)
            .text_size(TEXT_SIZE)
            .font_family(self.font_family.clone())
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(sidebar)
            .child(main)
    }
}
