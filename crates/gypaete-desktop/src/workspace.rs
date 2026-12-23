//! The window: the sessions of the daemon on the left, the terminal of one
//! of them on the right.
//!
//! Sessions belong to the daemon. Closing the window ends none of them, and
//! opening it again finds them as they are. If the daemon itself goes away,
//! the window connects to the next one, which has found the same sessions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, PathPromptOptions, Pixels, Point, SharedString, Subscription,
    SystemNotification, Task, Window, anchored, deferred, div, prelude::*, px,
};
use gypaete_client::{
    Client, ClientError, ClientEvent, CreateSession, RuntimeDir, SessionId, SessionInfo,
    WorktreeInfo, replace_daemon,
};
use gypaete_term::Palette;

use crate::cli::Options;
use crate::menu::{self, Action};
use crate::places::{self, Heading, Row};
use crate::status::{self, Notice, Tone};
use crate::task_prompt::{self, Outcome, Task as AskedTask, TaskPrompt, Unfinished};
use crate::terminal_element::to_hsla;
use crate::terminal_view::{Open, PADDING, SharedMetrics, TerminalView, ViewEvent, pick_font};
use crate::{Failure, describe};

pub(crate) const WINDOW_TITLE: &str = "Gypaete";

/// How this program names itself to a daemon.
const SOFTWARE: &str = concat!("gypaete-desktop ", env!("CARGO_PKG_VERSION"));

/// Wide enough for what an agent waits for to be read without opening its
/// session.
const SIDEBAR_WIDTH: Pixels = px(260.);
const TEXT_SIZE: Pixels = px(13.);
/// What a session says of itself, under its name.
const BADGE_TEXT_SIZE: Pixels = px(11.);
const MARKER_SIZE: Pixels = px(8.);
/// How many characters of what is typed for a task fit in the list.
const PROMPT_CHARACTERS: usize = 28;

/// How to reach the daemon.
#[derive(Clone, Debug)]
pub(crate) struct Connector {
    pub(crate) runtime_dir: RuntimeDir,
    /// The `gypaete` program that goes with this window. The daemon that
    /// runs is compared with it: one of another build may not know what
    /// this window asks.
    pub(crate) daemon_program: Option<PathBuf>,
    /// Whether a daemon is started with that program when none is running.
    /// Not in tests, which start theirs.
    pub(crate) starts_daemon: bool,
    /// How the window opens again as another build, when its own was
    /// replaced. `None` for a window that stays as it is.
    pub(crate) reopen: Option<Reopen>,
}

/// Opens the window again, on a session, as the build that is now where
/// this window was started from. Says whether it did: not when no other
/// build is there, and this window is then the one to stay.
#[derive(Clone)]
pub(crate) struct Reopen(Arc<Opener>);

type Opener = dyn Fn(Option<&SessionId>) -> bool + Send + Sync;

impl Reopen {
    pub(crate) fn new(open: impl Fn(Option<&SessionId>) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(open))
    }
}

impl std::fmt::Debug for Reopen {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Reopen")
    }
}

/// A connection to the daemon, with what it knew when the connection was
/// made and what it reports since.
pub(crate) struct Connection {
    client: Client,
    events: async_channel::Receiver<ClientEvent>,
    sessions: Vec<SessionInfo>,
    worktrees: Vec<WorktreeInfo>,
    daemon: DaemonBuild,
}

/// How the daemon compares with the `gypaete` program that goes with this
/// window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DaemonBuild {
    /// It is the build of that program, or there is nothing to compare it
    /// with.
    #[default]
    Same,
    /// It is another build: it can be older, and not know what the window
    /// asks. Said where the buttons are, with the way to replace it.
    Other,
    /// It is another build, which took the place of the one of this
    /// window: the window is the one that is out of date. It opens again
    /// as the build that is where it was started from, if there is another
    /// one there. Otherwise it is said where the buttons are, without the
    /// way to replace the daemon, which would bring back what was
    /// replaced.
    Successor,
}

/// What the window says or asks where its buttons are, until the next key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// Something that could not be done, and why. Any key closes it.
    Refusal { what: String, why: String },
    /// A worktree is about to be removed: Enter does it, any other key does
    /// not.
    Removal {
        repository: String,
        worktree: String,
    },
    /// A repository is about to be forgotten: Enter does it, any other key
    /// does not.
    Forgetting { repository: String },
    /// A session whose program still runs is about to be closed: Enter does
    /// it, any other key does not.
    Closing(SessionId),
}

/// A menu that is open on a line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    /// Where the click that opened it was.
    at: Point<Pixels>,
    pub(crate) actions: Vec<Action>,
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
            Some(program) if self.starts_daemon => {
                Client::connect_or_start(&self.runtime_dir, program, SOFTWARE, on_event)
            }
            _ => Client::connect(&self.runtime_dir.daemon_socket(), SOFTWARE, on_event),
        }?;
        let told = |told: fn(&Client, &Path) -> Option<bool>| {
            self.daemon_program
                .as_deref()
                .and_then(|program| told(&client, program))
        };
        let daemon = if told(Client::daemon_replaced_build_of) == Some(true) {
            DaemonBuild::Successor
        } else if told(Client::daemon_is_build_of) == Some(false) {
            DaemonBuild::Other
        } else {
            DaemonBuild::Same
        };
        // In this order: a session that appears in between is in both the
        // list and the events, which is harmless; the other way round it
        // would be in neither.
        client.subscribe()?;
        let sessions = client.list_sessions()?;
        // A daemon older than this window does not know the question: the
        // places of the list are then those of the sessions alone.
        let worktrees = client.list_worktrees("").unwrap_or_default();
        Ok(Connection {
            client,
            events,
            sessions,
            worktrees,
            daemon,
        })
    }
}

/// Why a daemon that does not know how to stop was not restarted, and what
/// is left to do, for a [`Said::Refusal`].
fn too_old_to_stop(process: Option<u32>) -> String {
    let how = match process {
        Some(process) => format!("`kill {process}` in a terminal ends it"),
        None => "ending its process stops it".to_owned(),
    };
    format!(
        "it is too old to be asked: {how}, its sessions keep running, and this window then \
         starts the next daemon"
    )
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
    /// The sessions of the daemon, in the order the list shows them: those
    /// of one worktree together, oldest first.
    pub(crate) sessions: Vec<SessionInfo>,
    /// The worktrees of the repositories the daemon knows, as it last
    /// listed them: each has its line in the list, with or without a
    /// session.
    pub(crate) worktrees: Vec<WorktreeInfo>,
    /// The worktrees are being asked for.
    listing: bool,
    /// They changed again since they were asked for.
    listing_again: bool,
    /// The prompt for a task, while it is open.
    pub(crate) prompt: Option<TaskPrompt>,
    /// The repositories are being asked for, to open that prompt.
    asking: bool,
    /// What the window says or asks, until the next key.
    pub(crate) said: Option<Said>,
    /// The menu that is open, until something is chosen in it, a key is
    /// pressed or a click is made elsewhere.
    pub(crate) menu: Option<Menu>,
    /// How the daemon compares with the program of this window.
    pub(crate) daemon: DaemonBuild,
    /// Another window was opened in the place of this one, which is on its
    /// way out.
    pub(crate) reopened: bool,
    /// The daemon was asked to stop every session and to stop: this window
    /// closes, and starts no daemon when that one hangs up.
    pub(crate) quitting: bool,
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
    /// What the user was told through the system, for the tests to see.
    #[cfg(test)]
    pub(crate) notices: Vec<Notice>,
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
            worktrees: Vec::new(),
            listing: false,
            listing_again: false,
            prompt: None,
            asking: false,
            said: None,
            menu: None,
            daemon: DaemonBuild::Same,
            reopened: false,
            quitting: false,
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
            #[cfg(test)]
            notices: Vec::new(),
        };
        workspace.adopt(connection, window, cx);

        // What was asked for on the command line; failing that the most
        // recent session; failing that a shell, as a terminal would open.
        let asked = options
            .session
            .as_deref()
            .map(SessionId::new)
            .filter(|asked| workspace.sessions.iter().any(|known| known.id == *asked));
        if options.bench_typing.is_some()
            || !options.program.is_empty()
            || workspace.sessions.is_empty()
        {
            let create = session_to_create(&options.program);
            workspace.start(create, options.bench_typing, window, cx);
        } else if let Some(asked) = asked {
            workspace.select(asked, window, cx);
        } else if let Some(latest) = places::latest(&workspace.sessions) {
            let latest = latest.id.clone();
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

    /// Whether there is a connection to the daemon.
    #[cfg(test)]
    pub(crate) fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    /// Whether a connection to the daemon is being made again.
    #[cfg(test)]
    pub(crate) fn is_reconnecting(&self) -> bool {
        self.reconnecting
    }

    // ---------------------------------------------------------- Connection

    /// Takes a new connection as the one to work with, and brings what is
    /// shown in line with what its daemon knows.
    fn adopt(&mut self, connection: Connection, window: &mut Window, cx: &mut Context<Self>) {
        let Connection {
            client,
            events,
            sessions,
            worktrees,
            daemon,
        } = connection;
        self.sessions = sessions;
        self.worktrees = worktrees;
        self.daemon = daemon;
        places::arrange(&mut self.sessions, &self.worktrees);
        self.disconnected = None;

        // Sessions that ended while we were away are gone; the others are
        // followed through the new connection.
        let known = |session: &SessionId| self.sessions.iter().any(|known| known.id == *session);
        let gone: Vec<SessionId> = self.views.keys().filter(|id| !known(id)).cloned().collect();
        for session in gone {
            self.forget(&session);
        }
        // Those that were stopped meanwhile have no terminal to follow.
        let sessions = &self.sessions;
        self.views.retain(|session, _| {
            !sessions
                .iter()
                .any(|known| known.id == *session && known.stopped)
        });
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

        // A daemon of another build took the place of the build of this
        // window. When that build, or a later one, is also where the window
        // was started from, the window opens again as it, on the session it
        // shows: whoever replaced the daemon asked for the new build.
        if self.daemon == DaemonBuild::Successor
            && let Some(reopen) = &self.connector.reopen
            && (reopen.0)(self.selected())
        {
            self.reopened = true;
            cx.quit();
        }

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
        let added = matches!(&event, ClientEvent::SessionAdded(_));
        match event {
            ClientEvent::WorktreesChanged => self.list_worktrees(window, cx),
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                // A session in a worktree the daemon did not list: one that
                // was made with git itself, of which the daemon tells
                // nothing.
                if added && !places::is_listed(&info, &self.worktrees) {
                    self.list_worktrees(window, cx);
                }
                let selected = self.selected() == Some(&info.id);
                let before = self.sessions.iter().find(|known| known.id == info.id);
                let notice = status::notice(before, &info);
                // A session that was stopped under its terminal has none
                // left to show: what is shown instead says so. A view that
                // is starting the session, or says why it could not, stays.
                let stopped = info.stopped
                    && self
                        .views
                        .get(&info.id)
                        .is_some_and(|shown| shown.view.read(cx).session().is_some());
                if stopped {
                    self.views.remove(&info.id);
                }
                self.remember(info);
                if selected && stopped {
                    self.show_selection(window, cx);
                } else if selected {
                    self.show_title(window);
                }
                // Whoever is looking at the session sees what it does.
                if let Some(notice) = notice
                    && !(selected && window.is_window_active())
                {
                    self.tell(notice, cx);
                }
                cx.notify();
            }
            ClientEvent::SessionRemoved(session) => {
                let neighbour = self.forget(&session);
                // Nothing is left to ask about it.
                let asked = Said::Closing(session.clone());
                if self.said.as_ref() == Some(&asked) {
                    self.said = None;
                    self.show_selection(window, cx);
                }
                if self.selected() == Some(&session) {
                    self.selection = match neighbour {
                        Some(next) => Selection::Session(next),
                        None => Selection::Nothing,
                    };
                    self.show_selection(window, cx);
                }
                cx.notify();
            }
            ClientEvent::Quitting => {
                // Everything was asked to stop, and this window is part of
                // it: left open, it would start the next daemon as soon as
                // this one hangs up.
                self.quitting = true;
                cx.quit();
            }
            ClientEvent::Disconnected => {
                self.client = None;
                self.prompt = None;
                self.said = None;
                self.menu = None;
                self.listing_again = false;
                self.daemon = DaemonBuild::Same;
                if !self.quitting {
                    self.reconnect(window, cx);
                }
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

    /// Has the daemon of this window take the place of the one that runs.
    /// The sessions keep running.
    ///
    /// It is the next daemon that asks the other one to stop, and it holds
    /// the lock on starting meanwhile. The daemon that stops hangs up, and
    /// the window connects again as after any loss of the connection; so do
    /// the other clients, which would each start the daemon of their own
    /// program if they found none: they all wait for the next daemon, and
    /// find the sessions there.
    ///
    /// A window that starts no daemon only asks the one that runs to stop.
    pub(crate) fn restart_daemon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let process = self.connector.runtime_dir.daemon_pid();
        let connector = self.connector.clone();
        let stopping = cx.background_spawn(async move {
            match &connector.daemon_program {
                Some(program) if connector.starts_daemon => {
                    replace_daemon(program, &connector.runtime_dir)
                }
                _ => client.stop_daemon(),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = stopping.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let why = if error.is_unsupported() {
                        too_old_to_stop(process)
                    } else {
                        describe(&error)
                    };
                    let refusal = Said::Refusal {
                        what: "The daemon was not restarted.".to_owned(),
                        why,
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }

    /// Tells the user through the system, for when the window is not what
    /// they are looking at.
    fn tell(&mut self, notice: Notice, cx: &mut Context<Self>) {
        #[cfg(test)]
        self.notices.push(notice.clone());
        cx.show_system_notification(SystemNotification {
            tag: notice.tag().into(),
            title: notice.title.into(),
            body: notice.body.into(),
            actions: Vec::new(),
        });
    }

    /// The user answered a notification: they want to see that session.
    pub(crate) fn notification_clicked(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = status::session_of_tag(tag) else {
            return;
        };
        if self.sessions.iter().any(|known| known.id == session) {
            self.select(session, window, cx);
            window.activate_window();
        }
    }

    // ------------------------------------------------------------ Sessions

    /// Records what the daemon says of a session, new or known.
    fn remember(&mut self, info: SessionInfo) {
        match self.sessions.iter_mut().find(|known| known.id == info.id) {
            Some(known) => *known = info,
            None => self.sessions.push(info),
        }
        // Where a session is can be learnt after the session itself.
        places::arrange(&mut self.sessions, &self.worktrees);
    }

    /// Asks the daemon again for the worktrees it knows, away from the UI
    /// thread. One question at a time: what changes meanwhile is asked for
    /// when the answer is there.
    pub(crate) fn list_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.listing {
            self.listing_again = true;
            return;
        }
        self.listing = true;
        let listing = cx.background_spawn(async move { client.list_worktrees("") });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing = false;
                match listed {
                    Ok(worktrees) => {
                        this.worktrees = worktrees;
                        places::arrange(&mut this.sessions, &this.worktrees);
                    }
                    Err(error) => {
                        log::warn!("cannot list the worktrees: {}", describe(&error));
                    }
                }
                if std::mem::take(&mut this.listing_again) {
                    this.list_worktrees(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Drops a session that no longer exists, and returns the one to look
    /// at in its place: the one that followed it in the list, or else the
    /// last one.
    fn forget(&mut self, session: &SessionId) -> Option<SessionId> {
        self.views.remove(session);
        let index = self.sessions.iter().position(|known| known.id == *session);
        if let Some(index) = index {
            self.sessions.remove(index);
        }
        index
            .and_then(|index| self.sessions.get(index))
            .or(self.sessions.last())
            .map(|next| next.id.clone())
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

    /// Opens the prompt for a task: a branch, in whose worktree a program
    /// is started. The repositories are asked for first, away from the UI
    /// thread. The prompt opens on `repository`, or else on that of what is
    /// being looked at.
    pub(crate) fn ask_for_task(
        &mut self,
        repository: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.asking || self.prompt.is_some() {
            return;
        }
        self.asking = true;
        let listing = cx.background_spawn(async move { client.list_repositories() });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
                this.said = None;
                this.menu = None;
                match listed {
                    Ok(repositories) => {
                        let preferred = repository
                            .or_else(|| {
                                let selected = this.selected()?;
                                let session = this.session(selected)?;
                                Some(session.repository.clone())
                            })
                            .unwrap_or_default();
                        this.prompt = Some(TaskPrompt::new(repositories, &preferred));
                        // What is typed is for the prompt, not for the
                        // terminal, however it is typed.
                        window.focus(&this.focus_handle, cx);
                    }
                    // A daemon older than this window, for one: said where
                    // the prompt would be, rather than nothing happening.
                    Err(error) => {
                        let refusal = Said::Refusal {
                            what: "The repositories cannot be listed.".to_owned(),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Says or asks something where the buttons of the list are. The next
    /// key answers it, and is for nothing else.
    fn say(&mut self, said: Said, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.menu = None;
        self.said = Some(said);
        // Whatever the key and however it is typed, it is not for the
        // terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Opens a menu where a line of the list was clicked.
    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        actions: Vec<Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt = None;
        self.said = None;
        self.menu = Some(Menu { at, actions });
        // The next key closes it, and is not for the terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Does what was chosen in a menu. What takes something away that
    /// cannot be brought back is asked first.
    pub(crate) fn choose(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        // What is shown has the keys again, unless what follows takes them.
        self.show_selection(window, cx);
        match action {
            Action::NewSession => self.start_terminal(window, cx),
            Action::NewSessionIn {
                repository,
                worktree,
            } => {
                let index = self
                    .worktrees
                    .iter()
                    .position(|known| known.repository == repository && known.name == worktree);
                if let Some(index) = index {
                    self.open_worktree(index, window, cx);
                }
            }
            Action::NewTask { repository } => self.ask_for_task(Some(repository), window, cx),
            Action::CloseSession(session) => self.ask_to_close(session, window, cx),
            Action::RemoveWorktree {
                repository,
                worktree,
            } => {
                let removal = Said::Removal {
                    repository,
                    worktree,
                };
                self.say(removal, window, cx);
            }
            Action::ForgetRepository { repository } => {
                self.say(Said::Forgetting { repository }, window, cx);
            }
        }
    }

    /// Starts a shell outside of the repositories: in the home directory of
    /// the user, since where the window was started from can be in one.
    fn start_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let create = CreateSession {
            cwd: String::new(),
            ..session_to_create(&[])
        };
        self.start(create, None, window, cx);
    }

    /// Starts a shell in a worktree the daemon listed: a task is returned
    /// to, or a terminal is opened beside its agent.
    pub(crate) fn open_worktree(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(worktree) = self.worktrees.get(index) else {
            return;
        };
        let create = CreateSession {
            cwd: worktree.path.clone(),
            ..session_to_create(&[])
        };
        self.start(create, None, window, cx);
    }

    /// Makes the daemon forget a repository, away from the UI thread, and
    /// asks for the list again; a refusal is said. Nothing is deleted.
    fn forget_repository(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let name = repository.clone();
        let forgetting = cx.background_spawn(async move { client.remove_repository(&name) });
        cx.spawn_in(window, async move |this, cx| {
            let forgotten = forgetting.await;
            let _ = this.update_in(cx, |this, window, cx| match forgotten {
                // As for a worktree: asked without waiting to be told.
                Ok(()) => this.list_worktrees(window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: format!("{repository} was not forgotten."),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Removes a worktree, away from the UI thread, and asks for the list
    /// again; a refusal is said. It is never forced: what git holds for
    /// work that is not committed stays.
    fn remove_worktree(
        &mut self,
        repository: String,
        worktree: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let place = places::heading(&repository, &worktree);
        let removing = cx
            .background_spawn(async move { client.remove_worktree(&repository, &worktree, false) });
        cx.spawn_in(window, async move |this, cx| {
            let removed = removing.await;
            let _ = this.update_in(cx, |this, window, cx| match removed {
                // The daemon says that its worktrees changed, unless it is
                // older than this window: asked without waiting to be told.
                Ok(()) => this.list_worktrees(window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: format!("{place} was not removed."),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Asks for a folder with the dialog of the desktop, and makes the
    /// repository it is in known to the daemon.
    pub(crate) fn ask_for_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(folders))) => {
                    if let Some(folder) = folders.into_iter().next() {
                        this.add_repository(folder, window, cx);
                    }
                }
                // Nothing was chosen, or the dialog went away.
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(error)) => {
                    let refusal = Said::Refusal {
                        what: "No folder could be asked for.".to_owned(),
                        why: format!(
                            "{error}. `gypaete repo add` adds a repository from a terminal"
                        ),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Makes the repository a folder is in known to the daemon, away from
    /// the UI thread. It enters the list when the daemon says that the
    /// worktrees changed; a refusal is said.
    pub(crate) fn add_repository(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let adding = cx.background_spawn(async move {
            match folder.to_str() {
                Some(folder) => client
                    .add_repository(folder, "")
                    .map_err(|error| describe(&error)),
                None => Err(format!(
                    "the name of {} cannot be told to the daemon",
                    folder.display()
                )),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let added = adding.await;
            let _ = this.update_in(cx, |this, window, cx| match added {
                // As for a removal: a daemon older than this window does
                // not say that its repositories changed.
                Ok(_) => this.list_worktrees(window, cx),
                Err(why) => {
                    let refusal = Said::Refusal {
                        what: "The repository was not added.".to_owned(),
                        why,
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Starts what the prompt asked for. A task that cannot be started
    /// says why where its terminal would be.
    fn start_task(&mut self, task: AskedTask, window: &mut Window, cx: &mut Context<Self>) {
        let create = CreateSession {
            cwd: task.directory,
            worktree: Some(task.worktree),
            ..session_to_create(&task.program)
        };
        self.start(create, None, window, cx);
    }

    /// Shows a session. One that is stopped is not started for that: what
    /// is shown says that it is stopped, and how to start it.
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

    /// What a click on the line of a session does: the session is shown,
    /// and started again if it is stopped. Going through the list with the
    /// keyboard starts nothing: the sessions passed over stay as they are.
    pub(crate) fn open_session(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(session, window, cx);
        self.start_shown(window, cx);
    }

    /// The stopped session that is looked at and is not being started:
    /// the one Enter, or a click, starts again.
    pub(crate) fn stopped_shown(&self, cx: &App) -> Option<SessionId> {
        let selected = self.selected()?;
        if !self.session(selected)?.stopped {
            return None;
        }
        // A view that is starting it is left to: only one that says why it
        // could not is tried again.
        match self.views.get(selected) {
            Some(shown) if shown.view.read(cx).failure().is_none() => None,
            _ => Some(selected.clone()),
        }
    }

    /// Starts the stopped session that is looked at, if there is one, and
    /// shows its terminal: as it was when the session was stopped, as soon
    /// as the daemon has started it.
    pub(crate) fn start_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(session), Some(client)) = (self.stopped_shown(cx), self.client.clone()) else {
            return;
        };
        let metrics = self.metrics.clone();
        let open = Open::Start(session.clone());
        let view = cx.new(|cx| TerminalView::new(client, open, None, metrics, window, cx));
        let subscription = cx.subscribe_in(&view, window, Self::on_view_event);
        self.views.insert(
            session,
            Shown {
                view,
                _subscription: subscription,
            },
        );
        self.show_selection(window, cx);
    }

    /// What to show when what was shown is gone: the most recent session.
    fn latest(&self) -> Selection {
        match places::latest(&self.sessions) {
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

    /// What the daemon said of a session, if it is still there.
    fn session(&self, session: &SessionId) -> Option<&SessionInfo> {
        self.sessions.iter().find(|known| known.id == *session)
    }

    /// Closes a session whose program has ended, and asks first for one
    /// whose program still runs: closing ends it.
    fn ask_to_close(&mut self, session: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        match self.session(&session).map(|known| known.exit.is_some()) {
            Some(true) => self.close(&session, cx),
            Some(false) => self.say(Said::Closing(session), window, cx),
            None => {}
        }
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
                self.ask_to_close(session, window, cx);
            }
        }
    }

    /// Makes the window show what is selected: its view, created if this is
    /// the first look at the session, with the focus and the title.
    fn show_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Selection::Session(session), Some(client)) = (&self.selection, &self.client)
            && !self.views.contains_key(session)
            // A stopped session has no terminal to attach to: it is shown
            // as stopped until it is started again.
            && !self.session(session).is_some_and(|known| known.stopped)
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
        // What is typed goes to what is shown, unless the window is asking
        // something: the answer has the keys until it is given.
        let focus = match self.shown_view() {
            Some(view) if self.prompt.is_none() && self.said.is_none() && self.menu.is_none() => {
                view.read(cx).focus_handle.clone()
            }
            _ => self.focus_handle.clone(),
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
                    self.remember(SessionInfo::clone(info));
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
            ViewEvent::Started(info) => {
                // Only if the daemon has not said so yet: what it has said
                // since is more recent than this.
                if self.session(&info.id).is_some_and(|known| known.stopped) {
                    self.remember(SessionInfo::clone(info));
                    cx.notify();
                }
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
        // A menu is for the mouse: any key closes it, and is for nothing
        // else.
        if self.menu.take().is_some() {
            self.show_selection(window, cx);
            cx.stop_propagation();
            return;
        }
        // What the window said or asked is answered by the next key: Enter
        // for what was asked to be done, any key for the rest to go away.
        if let Some(said) = self.said.take() {
            let held = event.keystroke.modifiers;
            let agreed = event.keystroke.key == "enter" && !held.modified();
            match said {
                Said::Removal {
                    repository,
                    worktree,
                } if agreed => self.remove_worktree(repository, worktree, window, cx),
                Said::Forgetting { repository } if agreed => {
                    self.forget_repository(repository, window, cx);
                }
                Said::Closing(session) if agreed => self.close(&session, cx),
                _ => {}
            }
            self.show_selection(window, cx);
            cx.stop_propagation();
            return;
        }
        // While a task is asked for, every key is for its prompt.
        if let Some(prompt) = &mut self.prompt {
            let held = event.keystroke.modifiers;
            // The key that pastes in a terminal, and the one that pastes
            // everywhere else.
            if held.control && !held.alt && !held.platform && event.keystroke.key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    prompt.insert(&text);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            match prompt.key(&event.keystroke) {
                Outcome::Open => {}
                Outcome::Cancelled => {
                    self.prompt = None;
                    self.show_selection(window, cx);
                }
                Outcome::Asked(task) => {
                    self.prompt = None;
                    self.start_task(task, window, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let held = event.keystroke.modifiers;
        // A stopped session that is looked at is started by Enter, as by
        // a click on its line.
        if event.keystroke.key == "enter" && !held.modified() && self.stopped_shown(cx).is_some() {
            self.start_shown(window, cx);
            cx.stop_propagation();
            return;
        }
        if !held.control || held.alt || held.platform {
            return;
        }
        match (event.keystroke.key.as_str(), held.shift) {
            ("t", true) => self.start(session_to_create(&[]), None, window, cx),
            ("n", true) => self.ask_for_task(None, window, cx),
            ("w", true) => self.close_selected(window, cx),
            ("tab", false) => self.select_neighbour(1, window, cx),
            ("tab", true) => self.select_neighbour(-1, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// What to ask the daemon for: `program` with its arguments, or a shell,
/// started where this application was and with its environment, less what
/// was put there for the application alone. The size is set by the view
/// that will show the session.
pub(crate) fn session_to_create(program: &[String]) -> CreateSession {
    let mut words = program.iter().cloned();
    CreateSession {
        program: words.next().unwrap_or_default(),
        args: words.collect(),
        cwd: std::env::current_dir()
            .ok()
            .and_then(|cwd| cwd.into_os_string().into_string().ok())
            .unwrap_or_default(),
        env: crate::environment::for_a_session(),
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

        // The line above the sessions of one place.
        let heading = |name: String| {
            div()
                // The list scrolls when it is too long: its lines are not
                // squeezed.
                .flex_shrink_0()
                .flex()
                .items_center()
                .px_2()
                .pt_2()
                .text_size(BADGE_TEXT_SIZE)
                .text_color(dim)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(name)),
                )
        };
        // The button that starts something there.
        let plus = |id: ElementId| {
            div()
                .id(id)
                .flex_shrink_0()
                .px_1()
                .text_size(TEXT_SIZE)
                .cursor_pointer()
                .hover(move |style| style.text_color(text))
                .child("+")
        };

        let selected = self.selected().cloned();
        let mut list = div()
            .id("sessions")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for row in places::rows(&self.sessions, &self.worktrees) {
            let index = match row {
                Row::Session(index) => index,
                // The sessions below are in no repository, and one is
                // started from here: a session only, there is nothing to
                // make a worktree of.
                Row::Terminals => {
                    let line = heading("Terminals".to_owned())
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.open_menu(
                                    event.position,
                                    vec![Action::NewSession],
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(plus("new-session".into()).on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.start_terminal(window, cx);
                            },
                        )));
                    list = list.child(line);
                    continue;
                }
                // The sessions above are in no repository.
                Row::Separator => {
                    list = list.child(
                        div()
                            .flex_shrink_0()
                            .mx_2()
                            .mt_3()
                            .mb_1()
                            .border_t_1()
                            .border_color(border),
                    );
                    continue;
                }
                // Where the sessions below are.
                Row::Heading(Heading {
                    text: place,
                    worktree,
                }) => {
                    let listed =
                        worktree.and_then(|index| Some((index, self.worktrees.get(index)?)));
                    let mut name = place;
                    if listed.is_some_and(|(_, worktree)| worktree.missing) {
                        name.push_str(" (missing)");
                    }
                    let mut line = heading(name);
                    // What is started from here has a button. What ends or
                    // removes something is only in the menu of a right
                    // click: it would be one stray click away.
                    if let Some((index, worktree)) = listed {
                        let to_start = menu::to_start(worktree);
                        let actions = menu::of_worktree(worktree);
                        line = line
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    this.open_menu(event.position, actions.clone(), window, cx);
                                }),
                            )
                            .child(plus(("start-in", index).into()).on_click(cx.listener(
                                move |this, event: &ClickEvent, window, cx| {
                                    // One thing to start needs no menu.
                                    match to_start.as_slice() {
                                        [only] => this.choose(only.clone(), window, cx),
                                        several => this.open_menu(
                                            event.position(),
                                            several.to_vec(),
                                            window,
                                            cx,
                                        ),
                                    }
                                },
                            )));
                    }
                    list = list.child(line);
                    continue;
                }
            };
            let session = &self.sessions[index];
            let badge = status::badge(session);
            // A mark that can be told at a glance, in a place that is the
            // same for every row.
            let mark = badge.as_ref().and_then(|badge| match badge.tone {
                Tone::Quiet => None,
                Tone::Busy => Some(palette.ansi[4]),
                Tone::Attention => Some(palette.ansi[3]),
                Tone::Finished => Some(palette.ansi[2]),
            });
            let mut marker = div().flex_shrink_0().size(MARKER_SIZE).rounded_full();
            if let Some(mark) = mark {
                marker = marker.bg(to_hsla(mark));
            }
            let mut name = div().flex_1().min_w_0().flex().flex_col().child(
                div()
                    .truncate()
                    .child(SharedString::from(session.label().to_owned())),
            );
            if let Some(badge) = badge {
                name = name.child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .line_clamp(2)
                        .text_size(BADGE_TEXT_SIZE)
                        .text_color(dim)
                        .child(SharedString::from(badge.text)),
                );
            }
            if status::has_another_host(session) {
                name = name.child(
                    div()
                        .truncate()
                        .text_size(BADGE_TEXT_SIZE)
                        .text_color(dim)
                        .child(status::ANOTHER_HOST),
                );
            }

            let (to_open, to_close) = (session.id.clone(), session.id.clone());
            let mut row = div()
                .id(("session", index))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .cursor_pointer()
                .hover(move |style| style.bg(hovered))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_session(to_open.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let actions = vec![Action::CloseSession(to_close.clone())];
                        this.open_menu(event.position, actions, window, cx);
                    }),
                )
                .child(marker)
                .child(name);
            if selected.as_ref() == Some(&session.id) {
                row = row.bg(chosen);
            }
            // Nothing runs in it: it stands back from those that do.
            if session.stopped {
                row = row.text_color(dim);
            }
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
            .child(list);
        let footer = div()
            .flex()
            .flex_col()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(border)
            .text_color(dim);
        let small = |words: String| {
            div()
                .text_size(BADGE_TEXT_SIZE)
                .child(SharedString::from(words))
        };
        let footer = match (&self.said, &self.prompt) {
            // Something that could not be done.
            (Some(Said::Refusal { what, why }), _) => footer
                .child(SharedString::from(what.clone()))
                .child(small(format!("{why}. Any key closes this."))),
            // A worktree to remove, or not.
            (
                Some(Said::Removal {
                    repository,
                    worktree,
                }),
                _,
            ) => footer
                .child(SharedString::from(format!(
                    "Remove {}?",
                    places::heading(repository, worktree)
                )))
                .child(small(
                    "Its branch stays, and git refuses if it holds work that is not committed. \
                     Enter removes it, any other key keeps it."
                        .to_owned(),
                )),
            // A repository to forget, or not.
            (Some(Said::Forgetting { repository }), _) => footer
                .child(SharedString::from(format!("Forget {repository}?")))
                .child(small(
                    "Nothing is deleted: its folder, its worktrees and its branches stay, and \
                     what runs there goes on. Enter forgets it, any other key keeps it."
                        .to_owned(),
                )),
            // A session to close while its program runs, or not.
            (Some(Said::Closing(session)), _) => {
                let session = self.session(session);
                let label = session.map_or("", SessionInfo::label);
                let state = session.map_or("", status::before_closing);
                footer
                    .child(
                        div()
                            .truncate()
                            .child(SharedString::from(format!("Close {label}?"))),
                    )
                    .child(small(format!(
                        "{state} Enter closes it, any other key keeps it."
                    )))
            }
            // A task is being asked for: what is typed, and for which
            // repository.
            (None, Some(prompt)) => match prompt.repository() {
                Some(repository) => {
                    let mut title = format!("New task in {}", repository.name);
                    if prompt.has_a_choice() {
                        title.push_str(" (Tab: another)");
                    }
                    let (before, after) = prompt.around_cursor();
                    let (before, after) = task_prompt::window(before, after, PROMPT_CHARACTERS);
                    // Where what is typed goes.
                    let cursor = div().w(px(2.)).mx(px(1.)).bg(text);
                    let line = div()
                        .flex()
                        .px_1()
                        .bg(to_hsla(background))
                        .border_1()
                        .border_color(border);
                    let line = if prompt.text().is_empty() {
                        line.child(cursor).child("branch, then a command")
                    } else {
                        line.text_color(text)
                            .child(SharedString::from(before))
                            .child(cursor)
                            .child(SharedString::from(after))
                    };
                    let keys = match prompt.unfinished() {
                        // Before anything is typed, what a branch stands
                        // for: it is how an agent is started in a worktree
                        // that exists, the main one included.
                        None if prompt.text().is_empty() => {
                            "A branch that has a worktree is joined. Esc cancels"
                        }
                        None => "Enter starts it, Esc cancels",
                        Some(Unfinished::Quote) => "A quote is not closed. Esc cancels",
                        Some(Unfinished::Backslash) => "Nothing follows the backslash. Esc cancels",
                    };
                    footer
                        .child(div().truncate().child(SharedString::from(title)))
                        .child(line)
                        .child(small(keys.to_owned()))
                }
                None => footer.child("No repository is known.").child(small(
                    "Add one with “+ Add a repository”, then ask again. Any key closes this."
                        .to_owned(),
                )),
            },
            (None, None) => footer
                .child(
                    div()
                        .id("add-repository")
                        .cursor_pointer()
                        .hover(move |style| style.text_color(text))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask_for_repository(window, cx);
                        }))
                        .child("+ Add a repository"),
                )
                // Last, and only when there is something to say: the
                // daemon is not the one this window would have started.
                .when(self.daemon == DaemonBuild::Successor, |footer| {
                    footer
                        .child(small("This build of Gypaete was replaced.".to_owned()))
                        .child(small(
                            "Close this window and open Gypaete again.".to_owned(),
                        ))
                })
                .when(self.daemon == DaemonBuild::Other, |footer| {
                    footer
                        .child(small(
                            "The daemon is another build of Gypaete than this window.".to_owned(),
                        ))
                        .child(
                            div()
                                .id("restart-daemon")
                                .cursor_pointer()
                                .hover(move |style| style.text_color(text))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.restart_daemon(window, cx);
                                }))
                                .child("> Restart the daemon"),
                        )
                        .child(small("Its sessions keep running.".to_owned()))
                }),
        };
        let sidebar = sidebar.child(footer);

        let stopped = self
            .selected()
            .and_then(|selected| self.session(selected))
            .filter(|session| session.stopped);
        let shown: AnyElement = match (self.shown_view(), stopped) {
            (Some(view), _) => view.clone().into_any_element(),
            // In the place of its terminal, until it is started again: a
            // click here does it too.
            (None, Some(session)) => div()
                .id("stopped-session")
                .size_full()
                .p(PADDING)
                .text_color(dim)
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_shown(window, cx);
                }))
                .child(SharedString::from(status::when_stopped(session)))
                .into_any_element(),
            (None, None) => div()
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
        main = main.child(
            div()
                .flex_1()
                .min_h_0()
                // A terminal that is clicked takes the focus. Were a prompt
                // left open, it would still take the keys while what an
                // input method writes went to the terminal: a click here
                // closes the prompt, before the terminal hears of it, and
                // what is shown has the keys again wherever the click was.
                .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    let asked = this.prompt.take().is_some();
                    if this.said.take().is_some() || asked {
                        this.show_selection(window, cx);
                    }
                }))
                .child(shown),
        );

        // Drawn last, over everything else, and kept inside the window.
        let menu = self.menu.as_ref().map(|menu| {
            let mut items = div()
                .id("menu")
                .occlude()
                .flex()
                .flex_col()
                .py_1()
                .bg(hovered)
                .border_1()
                .border_color(border)
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.menu = None;
                    this.show_selection(window, cx);
                    // The terminal keeps the focus it was just given, even
                    // when the click is on nothing.
                    window.prevent_default();
                }));
            for (index, action) in menu.actions.iter().enumerate() {
                if index > 0 && action.takes_away() {
                    items = items.child(div().my_1().border_t_1().border_color(border));
                }
                let to_do = action.clone();
                items = items.child(
                    div()
                        .id(("menu-item", index))
                        .px_3()
                        .py_1()
                        .cursor_pointer()
                        .hover(move |style| style.bg(chosen))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.choose(to_do.clone(), window, cx);
                        }))
                        .child(action.label()),
                );
            }
            deferred(
                anchored()
                    .position(menu.at)
                    .snap_to_window_with_margin(px(4.))
                    .child(items),
            )
        });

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
            .children(menu)
    }
}
