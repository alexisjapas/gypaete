//! The window: on the left the places the sessions of the daemon are in,
//! which are the working trees of its repositories; on the right the tabs
//! of one place, and the terminal of one of them (ADR 0024).
//!
//! Sessions belong to the daemon. Closing the window ends none of them, and
//! opening it again finds them as they are. If the daemon itself goes away,
//! the window connects to the next one, which has found the same sessions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent,
    MouseButton, MouseDownEvent, PathPromptOptions, Pixels, Point, SharedString, Subscription,
    SystemNotification, Task, Window, anchored, deferred, div, prelude::*, px,
};
use gypaete_client::{
    AgentInfo, Client, ClientError, ClientEvent, CreateSession, InWorktree, RuntimeDir, SessionId,
    SessionInfo, WorktreeInfo, replace_daemon,
};
use gypaete_term::Palette;

use crate::cli::Options;
use crate::drawn::{Drawn, Named as _};
use crate::menu::{self, Action, Runs};
use crate::places::{self, Line, Place, Row};
use crate::status::{self, Notice, Tone};
use crate::task_prompt::{
    self, Outcome, RenamePrompt, Renamed, Task as AskedTask, TaskPrompt, Unfinished,
};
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
/// How high the line of the tabs is, above the terminal.
const TABS_HEIGHT: Pixels = px(30.);
/// The widest a tab gets: the title a program sets can be long.
const TAB_WIDTH: Pixels = px(180.);
/// How wide what ties a worktree to the main working tree of its
/// repository is, in the list.
const BRANCHING_WIDTH: Pixels = px(12.);
/// How far down the line of a worktree that tie reaches it: the middle of
/// its name.
const BRANCHING_HEIGHT: Pixels = px(14.);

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
    /// Where the programs of agents are looked for, as `PATH` lists
    /// directories. `None` for where the programs of the sessions this
    /// window starts are looked for: an agent is installed if it can be
    /// started from here. The tests say where, so that they find no agent
    /// but their own.
    pub(crate) agents_path: Option<String>,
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
    /// A session that is being created, or that could not be. With the
    /// name of the repository a worktree is being made of for it: where
    /// the session will be is known once it is there.
    Starting(Shown, Option<String>),
    Session(SessionId),
}

pub(crate) struct Workspace {
    connector: Connector,
    /// `None` while the connection to the daemon is lost.
    client: Option<Client>,
    /// Why the connection could not be made again, once that was tried.
    disconnected: Option<String>,
    reconnecting: bool,
    /// The sessions of the daemon, in the order their tabs are shown:
    /// those of one place together, oldest first.
    pub(crate) sessions: Vec<SessionInfo>,
    /// The worktrees of the repositories the daemon knows, as it last
    /// listed them: each has its line in the list, with or without a
    /// session.
    pub(crate) worktrees: Vec<WorktreeInfo>,
    /// The worktrees are being asked for.
    listing: bool,
    /// They changed again since they were asked for.
    listing_again: bool,
    /// The agents that can be started by their name, as the daemon last
    /// listed them: those that are offered are in the menus.
    pub(crate) agents: Vec<AgentInfo>,
    /// Why the daemon could not list them, when it could not.
    pub(crate) agents_unknown: Option<String>,
    /// The agents are being asked for.
    listing_agents: bool,
    /// They changed again since they were asked for.
    listing_agents_again: bool,
    /// The agents are shown in the place of a terminal, for the user to
    /// choose those that are offered.
    pub(crate) choosing_agents: bool,
    /// The place whose tabs are shown.
    pub(crate) place: Place,
    /// The tab that was last looked at in each place: the one shown when
    /// the place is returned to.
    last_tabs: HashMap<Place, SessionId>,
    /// The tabs that are shown side by side in the places that show
    /// several, in no order: they are shown in that of the tabs. A place
    /// that is not here shows one tab at a time. Kept by the window:
    /// another window, or this one opened again, starts with one tab at a
    /// time.
    beside: HashMap<Place, Vec<SessionId>>,
    /// The prompt for a task, while it is open.
    pub(crate) prompt: Option<TaskPrompt>,
    /// The prompt for the name of a branch, while it is open.
    pub(crate) renaming: Option<RenamePrompt>,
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
    /// Where the parts of the window were last drawn, for the tests to
    /// click on them.
    pub(crate) drawn: Drawn,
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
            agents: Vec::new(),
            agents_unknown: None,
            listing_agents: false,
            listing_agents_again: false,
            choosing_agents: false,
            place: Place::default(),
            last_tabs: HashMap::new(),
            beside: HashMap::new(),
            prompt: None,
            renaming: None,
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
            drawn: Drawn::default(),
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
            Selection::Starting(shown, _) => Some(&shown.view),
            Selection::Session(session) => self.views.get(session).map(|shown| &shown.view),
        }
    }

    /// The session whose terminal is shown.
    pub(crate) fn selected(&self) -> Option<&SessionId> {
        match &self.selection {
            Selection::Session(session) => Some(session),
            Selection::Nothing | Selection::Starting(..) => None,
        }
    }

    /// The tabs of the place that is shown.
    pub(crate) fn tabs(&self) -> impl Iterator<Item = &SessionInfo> {
        places::tabs(&self.sessions, &self.place)
    }

    /// The tabs of the place that is shown which are side by side, from
    /// left to right. None when it shows one tab at a time.
    pub(crate) fn panes(&self) -> Vec<&SessionInfo> {
        self.panes_of(&self.place)
    }

    /// The tabs of a place which are side by side, in the order of its
    /// tabs: what is at the left above the terminals is at the left among
    /// them.
    fn panes_of(&self, place: &Place) -> Vec<&SessionInfo> {
        let Some(beside) = self.beside.get(place) else {
            return Vec::new();
        };
        let panes: Vec<&SessionInfo> = self
            .sessions
            .iter()
            .filter(|tab| place.holds(tab) && beside.contains(&tab.id))
            .collect();
        if panes.len() > 1 { panes } else { Vec::new() }
    }

    /// The worktree the daemon listed for a place, if it did.
    fn worktree(&self, place: &Place) -> Option<&WorktreeInfo> {
        self.worktrees
            .iter()
            .find(|worktree| Place::of_worktree(worktree) == *place)
    }

    /// What a place is called in a sentence and above its tabs: its
    /// repository, then what the list calls it. Nothing for what is in no
    /// repository.
    fn place_label(&self, place: &Place) -> String {
        if place.is_loose() {
            return String::new();
        }
        let name = places::name(place, self.worktree(place));
        format!("{} › {name}", place.repository)
    }

    /// Keeps the place that is shown the one of the session that is: where
    /// a session is can be learnt after the session itself.
    fn follow(&mut self) {
        let Selection::Session(selected) = &self.selection else {
            return;
        };
        let Some(session) = self.sessions.iter().find(|known| known.id == *selected) else {
            return;
        };
        self.place = Place::of(session);
        // Where several tabs are side by side, one that was not among them
        // takes the place of the one that was looked at last: what is
        // selected is on the screen.
        if let Some(panes) = self.beside.get_mut(&self.place)
            && !panes.contains(selected)
        {
            let last = self.last_tabs.get(&self.place);
            match panes.iter().position(|pane| Some(pane) == last) {
                Some(index) => panes[index] = selected.clone(),
                None => panes.push(selected.clone()),
            }
        }
        self.last_tabs.insert(self.place.clone(), selected.clone());
    }

    /// Leaves a place that is no longer in the list: a worktree that was
    /// removed, or a place the daemon does not list once its last session
    /// is gone. The main working tree of its repository is shown instead
    /// when the daemon lists it, and else what is in no repository.
    /// Returns whether the place changed.
    fn leave_what_is_gone(&mut self) -> bool {
        if self.place.is_loose()
            || self.worktree(&self.place).is_some()
            || self.tabs().next().is_some()
        {
            return false;
        }
        let main = Place::new(&self.place.repository, "");
        self.place = if self.worktree(&main).is_some() {
            main
        } else {
            Place::default()
        };
        // What is being started is still what is shown.
        if !matches!(self.selection, Selection::Starting(..)) {
            self.selection = self.tab_to_show(&self.place);
        }
        true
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
        self.leave_what_is_gone();
        for shown in self.views.values() {
            let client = client.clone();
            shown
                .view
                .update(cx, |view, cx| view.reconnect(client, window, cx));
        }
        self.client = Some(client);
        self.show_selection(window, cx);
        self.list_agents(window, cx);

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
            ClientEvent::AgentsChanged => self.list_agents(window, cx),
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                // A session in a worktree the daemon did not list: one that
                // was made with git itself, of which the daemon tells
                // nothing.
                if added && !places::is_listed(&info, &self.worktrees) {
                    self.list_worktrees(window, cx);
                }
                let selected = self.selected() == Some(&info.id);
                let before = self.sessions.iter().find(|known| known.id == info.id);
                let notice = status::notice(before, &info, &self.place_label(&Place::of(&info)));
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
                self.follow();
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
                if self.leave_what_is_gone() {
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
                self.renaming = None;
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
                        if this.leave_what_is_gone() {
                            this.show_selection(window, cx);
                        }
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

    /// Asks the daemon again for the agents that can be started by their
    /// name, away from the UI thread: which are installed, and which the
    /// user wants offered. One question at a time, as for the worktrees.
    pub(crate) fn list_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.listing_agents {
            self.listing_agents_again = true;
            return;
        }
        self.listing_agents = true;
        let path = self.connector.agents_path.clone().unwrap_or_else(|| {
            crate::environment::for_a_session()
                .into_iter()
                .find(|(name, _)| name == "PATH")
                .map(|(_, path)| path)
                .unwrap_or_default()
        });
        let listing = cx.background_spawn(async move { client.list_agents(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing_agents = false;
                match listed {
                    Ok(agents) => {
                        this.agents = agents;
                        this.agents_unknown = None;
                    }
                    // A daemon older than this window, for one: no agent
                    // is offered, and a terminal still is. Why is said
                    // where the agents are chosen.
                    Err(error) => {
                        let reason = describe(&error);
                        log::warn!("cannot list the agents: {reason}");
                        this.agents.clear();
                        this.agents_unknown = Some(reason);
                    }
                }
                if std::mem::take(&mut this.listing_agents_again) {
                    this.list_agents(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the agents in the place of the terminal, for the user to
    /// choose among them, and asks the daemon for them again: one may have
    /// been installed since.
    pub(crate) fn choose_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.choosing_agents = true;
        self.list_agents(window, cx);
        // What is typed is not for the terminal that is hidden.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Offers an agent where something is started, or no longer does. One
    /// that is no longer offered is no longer the one that is preferred.
    pub(crate) fn offer_agent(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut offered = self.offered();
        let mut preferred = self.preferred();
        match offered.iter().position(|known| known == name) {
            Some(index) => {
                offered.remove(index);
                if preferred == name {
                    preferred.clear();
                }
            }
            None => offered.push(name.to_owned()),
        }
        self.set_agents(offered, preferred, window, cx);
    }

    /// Makes an agent the one that is started where no choice is given,
    /// which it is offered for; asked of the one that is already, none is.
    pub(crate) fn prefer_agent(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut offered = self.offered();
        let preferred = if self.preferred() == name {
            String::new()
        } else {
            if !offered.iter().any(|known| known == name) {
                offered.push(name.to_owned());
            }
            name.to_owned()
        };
        self.set_agents(offered, preferred, window, cx);
    }

    /// The names of the agents that are offered.
    fn offered(&self) -> Vec<String> {
        let offered = self.agents.iter().filter(|agent| agent.offered);
        offered.map(|agent| agent.name.clone()).collect()
    }

    /// The name of the agent that is preferred, or nothing.
    fn preferred(&self) -> String {
        let preferred = self.agents.iter().find(|agent| agent.preferred);
        preferred
            .map(|agent| agent.name.clone())
            .unwrap_or_default()
    }

    /// Has the daemon keep a choice of agents, away from the UI thread. It
    /// tells every window when it has: the list is asked for again then. A
    /// refusal is said.
    fn set_agents(
        &mut self,
        offered: Vec<String>,
        preferred: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let setting = cx.background_spawn(async move { client.set_agents(&offered, &preferred) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = setting.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let refusal = Said::Refusal {
                        what: "The choice of agents cannot be kept.".to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }

    /// Drops a session that no longer exists, and returns the one to look
    /// at in its place: the tab that was beside it on the screen, or else
    /// the one that followed it in its place, or the one before it. A
    /// place that has no tab left shows none.
    fn forget(&mut self, session: &SessionId) -> Option<SessionId> {
        self.views.remove(session);
        self.last_tabs.retain(|_, tab| tab != session);
        // What was side by side with it stays on the screen: the one at
        // its right, or else at its left, is looked at next.
        let beside_it = self.session(session).map(Place::of).and_then(|place| {
            let panes = self.panes_of(&place);
            let at = panes.iter().position(|pane| pane.id == *session)?;
            let before = at.checked_sub(1).and_then(|before| panes.get(before));
            panes.get(at + 1).or(before).map(|pane| pane.id.clone())
        });
        // One tab alone is no longer beside anything.
        for panes in self.beside.values_mut() {
            panes.retain(|pane| pane != session);
        }
        self.beside.retain(|_, panes| panes.len() > 1);
        let index = self
            .sessions
            .iter()
            .position(|known| known.id == *session)?;
        let place = Place::of(&self.sessions.remove(index));
        // The sessions of a place follow each other.
        let after = self.sessions.get(index);
        let before = index.checked_sub(1).and_then(|at| self.sessions.get(at));
        let neighbour = after
            .into_iter()
            .chain(before)
            .find(|neighbour| place.holds(neighbour))
            .map(|neighbour| neighbour.id.clone());
        beside_it.or(neighbour)
    }

    /// Starts a program in a new session and shows it.
    pub(crate) fn start(
        &mut self,
        create: CreateSession,
        bench_typing: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_for(create, bench_typing, None, window, cx);
    }

    /// Starts a program in a new session and shows it. `making` names the
    /// repository a worktree is made of for it, when one is.
    fn start_for(
        &mut self,
        create: CreateSession,
        bench_typing: Option<u32>,
        making: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.choosing_agents = false;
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
        let shown = Shown {
            view,
            _subscription: subscription,
        };
        self.selection = Selection::Starting(shown, making);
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
        self.renaming = None;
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
                        let preferred = repository.unwrap_or_else(|| this.place.repository.clone());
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
        self.renaming = None;
        self.menu = None;
        self.said = Some(said);
        // Whatever the key and however it is typed, it is not for the
        // terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Opens a menu where a line of the list, or a tab, was clicked.
    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        actions: Vec<Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt = None;
        self.renaming = None;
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
            Action::NewTab { place, runs } => self.open_tab(&place, &runs, window, cx),
            Action::NewWorktree { repository, runs } => {
                self.new_worktree(repository, &runs, window, cx);
            }
            Action::NewTask { repository } => self.ask_for_task(Some(repository), window, cx),
            Action::RenameBranch {
                repository,
                worktree,
                branch,
            } => {
                self.prompt = None;
                self.said = None;
                self.renaming = Some(RenamePrompt::new(&repository, &worktree, &branch));
                // What is typed is for the prompt, not for the terminal.
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            Action::ShowBeside(session) => self.show_beside(session, window, cx),
            Action::ShowAlone(session) => self.show_alone(session, window, cx),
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

    /// Opens a tab in a place: an agent or a shell, started in the
    /// worktree. Outside of the repositories that is the home directory of
    /// the user, since where the window was started from can be in one.
    pub(crate) fn open_tab(
        &mut self,
        place: &Place,
        runs: &Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd = if place.is_loose() {
            String::new()
        } else {
            // A place the daemon did not list is where its sessions say
            // they are.
            let listed = self.worktree(place).map(|worktree| worktree.path.clone());
            let told = || {
                places::tabs(&self.sessions, place)
                    .next()
                    .map(|tab| tab.cwd.clone())
            };
            let Some(cwd) = listed.or_else(told) else {
                return;
            };
            cwd
        };
        // The tab that is being opened is shown among those of its place.
        self.place = place.clone();
        let create = CreateSession {
            cwd,
            ..session_to_create(&runs.program())
        };
        self.start(create, None, window, cx);
    }

    /// Makes a worktree of a repository, on a new branch from what its
    /// main working tree has checked out, and opens a tab there. The
    /// daemon names both: the branch can be given another name afterwards.
    pub(crate) fn new_worktree(
        &mut self,
        repository: String,
        runs: &Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(main) = self.worktree(&Place::new(&repository, "")) else {
            return;
        };
        let create = CreateSession {
            cwd: main.path.clone(),
            worktree: Some(InWorktree {
                repository: repository.clone(),
                branch: String::new(),
                base: String::new(),
            }),
            ..session_to_create(&runs.program())
        };
        self.start_for(create, None, Some(repository), window, cx);
    }

    /// Gives the branch of a worktree another name, away from the UI
    /// thread; a refusal is said. The daemon tells when it is done, and
    /// the list is asked for again then.
    fn rename_branch(
        &mut self,
        asked: &RenamePrompt,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let (repository, worktree) = (asked.repository.clone(), asked.worktree.clone());
        let before = asked.branch.clone();
        let renaming = cx
            .background_spawn(async move { client.rename_branch(&repository, &worktree, &branch) });
        cx.spawn_in(window, async move |this, cx| {
            let renamed = renaming.await;
            let _ = this.update_in(cx, |this, window, cx| match renamed {
                // The daemon says that its worktrees changed: asked without
                // waiting to be told, all the same.
                Ok(()) => this.list_worktrees(window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: format!("The branch {before} was not renamed."),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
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
        self.choosing_agents = false;
        self.selection = Selection::Session(session);
        self.show_selection(window, cx);
    }

    /// Shows a tab beside those of its place that are on the screen, and
    /// gives it the keys.
    pub(crate) fn show_beside(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.session(&session).map(Place::of) else {
            return;
        };
        // The tab that was shown alone is the first of them.
        let alone = self
            .selected()
            .filter(|shown| self.session(shown).is_some_and(|shown| place.holds(shown)))
            .or_else(|| self.last_tabs.get(&place))
            .cloned();
        let panes = self.beside.entry(place).or_default();
        if panes.is_empty()
            && let Some(alone) = alone
        {
            panes.push(alone);
        }
        if !panes.contains(&session) {
            panes.push(session.clone());
        }
        self.beside.retain(|_, panes| panes.len() > 1);
        self.select(session, window, cx);
    }

    /// Shows a tab alone, where several were side by side.
    pub(crate) fn show_alone(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(place) = self.session(&session).map(Place::of) {
            self.beside.remove(&place);
        }
        self.select(session, window, cx);
    }

    /// Shows every tab of the place that is shown side by side, or, where
    /// several are, only the one that has the keys.
    pub(crate) fn toggle_side_by_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.beside.remove(&self.place).is_none() {
            let tabs: Vec<SessionId> = self.tabs().map(|tab| tab.id.clone()).collect();
            if tabs.len() > 1 {
                self.beside.insert(self.place.clone(), tabs);
            }
        }
        self.show_selection(window, cx);
    }

    /// Shows a place: the tab that was last looked at there, or else the
    /// one started last. Nothing is started for that: a tab that is
    /// stopped says so.
    pub(crate) fn select_place(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choosing_agents = false;
        self.selection = self.tab_to_show(&place);
        self.place = place;
        self.show_selection(window, cx);
    }

    /// What to show of a place: the tab that was last looked at there, or
    /// else the one started last, or nothing where there is no tab.
    fn tab_to_show(&self, place: &Place) -> Selection {
        let last = self.last_tabs.get(place).filter(|tab| {
            self.session(tab)
                .is_some_and(|session| place.holds(session))
        });
        let tab = last
            .cloned()
            .or_else(|| places::latest_in(&self.sessions, place).map(|tab| tab.id.clone()));
        match tab {
            Some(tab) => Selection::Session(tab),
            None => Selection::Nothing,
        }
    }

    /// What a click on a tab does: its session is shown, and started again
    /// if it is stopped. Going through the tabs with the keyboard starts
    /// nothing: those passed over stay as they are.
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

    /// What to show in the place that is shown when what was shown there
    /// is gone: its most recent tab.
    fn latest_here(&self) -> Selection {
        match places::latest_in(&self.sessions, &self.place) {
            Some(latest) => Selection::Session(latest.id.clone()),
            None => Selection::Nothing,
        }
    }

    /// Moves the selection by `step` tabs in the place that is shown,
    /// around its ends. Where several are side by side, among those: the
    /// keys go from one to the next, and what is on the screen stays.
    fn select_neighbour(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let panes = self.panes();
        let tabs: Vec<&SessionId> = if panes.is_empty() {
            self.tabs().map(|tab| &tab.id).collect()
        } else {
            panes.iter().map(|pane| &pane.id).collect()
        };
        let Some(next) = neighbour(
            tabs.len(),
            tabs.iter().position(|tab| self.selected() == Some(tab)),
            step,
        ) else {
            return;
        };
        let session = tabs[next].clone();
        self.select(session, window, cx);
    }

    /// Moves to the place `step` lines further in the list, around its
    /// ends.
    fn select_neighbour_place(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let places = places::places(&places::rows(&self.sessions, &self.worktrees));
        let current = places.iter().position(|place| *place == self.place);
        if let Some(next) = neighbour(places.len(), current, step) {
            self.select_place(places[next].clone(), window, cx);
        }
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
            // view goes. If the session comes to exist, it is a tab of its
            // place.
            Selection::Starting(..) => {
                self.selection = self.latest_here();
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
        self.follow();
        // What is on the screen: the tab that is selected, and those that
        // are side by side with it.
        let mut on_screen: Vec<SessionId> = self.selected().into_iter().cloned().collect();
        on_screen.extend(self.panes().into_iter().map(|pane| pane.id.clone()));
        for session in on_screen {
            let Some(client) = self.client.clone() else {
                break;
            };
            if self.views.contains_key(&session)
                // A stopped session has no terminal to attach to: it is
                // shown as stopped until it is started again.
                || self.session(&session).is_some_and(|known| known.stopped)
            {
                continue;
            }
            let metrics = self.metrics.clone();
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
        let asking = self.prompt.is_some()
            || self.renaming.is_some()
            || self.said.is_some()
            || self.menu.is_some()
            || self.choosing_agents;
        let focus = match self.shown_view() {
            Some(view) if !asking => view.read(cx).focus_handle.clone(),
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
            .map(status::label)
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
                    Selection::Starting(shown, _) if shown.view == *view => {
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
        // While a name is asked for, every key is for its prompt.
        if let Some(prompt) = &mut self.renaming {
            let held = event.keystroke.modifiers;
            if held.control && !held.alt && !held.platform && event.keystroke.key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    prompt.insert(&text);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            match prompt.key(&event.keystroke) {
                Renamed::Open => {}
                Renamed::Cancelled => {
                    self.renaming = None;
                    self.show_selection(window, cx);
                }
                Renamed::Asked(branch) => {
                    if let Some(asked) = self.renaming.take() {
                        self.rename_branch(&asked, branch, window, cx);
                    }
                    self.show_selection(window, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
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
        // The agents are shown in the place of the terminal: Escape puts
        // it back, and no other key is for it meanwhile.
        if self.choosing_agents && event.keystroke.key == "escape" && !held.modified() {
            self.choosing_agents = false;
            self.show_selection(window, cx);
            cx.stop_propagation();
            return;
        }
        // A stopped session that is looked at is started by Enter, as by
        // a click on its tab.
        if event.keystroke.key == "enter"
            && !held.modified()
            && !self.choosing_agents
            && self.stopped_shown(cx).is_some()
        {
            self.start_shown(window, cx);
            cx.stop_propagation();
            return;
        }
        if !held.control || held.alt || held.platform {
            return;
        }
        match (event.keystroke.key.as_str(), held.shift) {
            ("t", true) => {
                let place = self.place.clone();
                self.open_tab(&place, &Runs::Terminal, window, cx);
            }
            ("n", true) => self.ask_for_task(None, window, cx),
            ("w", true) => self.close_selected(window, cx),
            ("tab", false) => self.select_neighbour(1, window, cx),
            ("tab", true) => self.select_neighbour(-1, window, cx),
            ("pagedown", true) => self.select_neighbour_place(1, window, cx),
            ("pageup", true) => self.select_neighbour_place(-1, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// The index `step` further than `current` among `count`, around the ends.
/// From nowhere, the first going forward and the last going back.
fn neighbour(count: usize, current: Option<usize>, step: isize) -> Option<usize> {
    let count = isize::try_from(count).ok().filter(|count| *count > 0)?;
    let next = match current {
        Some(current) => (current as isize + step).rem_euclid(count),
        None if step < 0 => count - 1,
        None => 0,
    };
    usize::try_from(next).ok()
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

/// What marks, among several tabs that are side by side, the one that has
/// the keys: a line along the top of its tab and of its terminal. Laid
/// over what it is the child of, which has to be `relative`.
fn focus_mark(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(2.))
        .bg(color)
}

/// What is shown in the place of a terminal in a place that has no tab.
pub(crate) const NO_TAB: &str = "No tab here. Ctrl+Shift+T opens a terminal.";

/// The colours of the window, made from those of the terminal.
#[derive(Clone, Copy)]
struct Colors {
    background: Hsla,
    panel: Hsla,
    hovered: Hsla,
    chosen: Hsla,
    border: Hsla,
    dim: Hsla,
    text: Hsla,
    /// What tells a worktree from the main working tree of its repository.
    worktree: Hsla,
    busy: Hsla,
    attention: Hsla,
    finished: Hsla,
}

impl Colors {
    fn new() -> Self {
        let palette = Palette::default();
        let (background, foreground) = (palette.background, palette.foreground);
        Self {
            background: to_hsla(background),
            panel: to_hsla(background.mix(foreground, 0.05)),
            hovered: to_hsla(background.mix(foreground, 0.10)),
            chosen: to_hsla(background.mix(foreground, 0.17)),
            border: to_hsla(background.mix(foreground, 0.14)),
            dim: to_hsla(foreground.mix(background, 0.45)),
            text: to_hsla(foreground),
            worktree: to_hsla(palette.ansi[5]),
            busy: to_hsla(palette.ansi[4]),
            attention: to_hsla(palette.ansi[3]),
            finished: to_hsla(palette.ansi[2]),
        }
    }

    /// The colour of the mark of a state: one that can be told at a
    /// glance, and none for what asks nothing.
    fn mark(&self, tone: Tone) -> Option<Hsla> {
        match tone {
            Tone::Quiet => None,
            Tone::Busy => Some(self.busy),
            Tone::Attention => Some(self.attention),
            Tone::Finished => Some(self.finished),
        }
    }

    /// The mark of a state, of the same size whether it has a colour or
    /// not: what is beside it does not move.
    fn marker(&self, tone: Option<Tone>) -> gpui::Div {
        let marker = div().flex_shrink_0().size(MARKER_SIZE).rounded_full();
        match tone.and_then(|tone| self.mark(tone)) {
            Some(mark) => marker.bg(mark),
            None => marker,
        }
    }
}

impl Workspace {
    /// The list: the place of what is in no repository, then every
    /// repository with its working trees under its name.
    fn render_list(&self, colors: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Colors {
            border, dim, text, ..
        } = *colors;
        let mut list = div()
            .id("places")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let rows = places::rows(&self.sessions, &self.worktrees);
        for (index, row) in rows.into_iter().enumerate() {
            match row {
                // What is in no repository: a place like the others,
                // which is always there.
                Row::Terminals => {
                    let line = Line {
                        place: Place::default(),
                        listed: None,
                        last: true,
                    };
                    list = list.child(self.render_place(index, &line, colors, cx));
                }
                Row::Separator => {
                    list = list.child(
                        div()
                            .flex_shrink_0()
                            .mx_2()
                            .mt_2()
                            .mb_1()
                            .border_t_1()
                            .border_color(border),
                    );
                }
                // The name of a repository, above its working trees. A
                // worktree is made from here: what ends something is only
                // in the menu of a right click, where a stray click does
                // not reach it.
                Row::Repository { name, listed } => {
                    let mut line = div()
                        .named(&self.drawn, || format!("repository:{name}"))
                        // The list scrolls when it is too long: its lines
                        // are not squeezed.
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
                                .child(SharedString::from(name.clone())),
                        );
                    if listed {
                        let actions = menu::of_repository(&name, &self.agents);
                        let new = menu::new_worktree(&name, &self.agents);
                        line = line
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    this.open_menu(event.position, actions.clone(), window, cx);
                                }),
                            )
                            .child(
                                div()
                                    .id(("new-worktree", index))
                                    .named(&self.drawn, || format!("new-worktree:{name}"))
                                    .flex_shrink_0()
                                    .px_1()
                                    .text_size(TEXT_SIZE)
                                    .cursor_pointer()
                                    .hover(move |style| style.text_color(text))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.choose(new.clone(), window, cx);
                                        },
                                    ))
                                    .child("+"),
                            );
                    }
                    list = list.child(line);
                }
                Row::Worktree(line) => {
                    list = list.child(self.render_place(index, &line, colors, cx));
                }
            }
        }
        list
    }

    /// The line of a place: what ties a worktree to the main working tree
    /// of its repository, its name, what its tabs say together, and how
    /// many they are when there are several.
    fn render_place(
        &self,
        index: usize,
        line: &Line,
        colors: &Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let Colors {
            hovered,
            chosen,
            dim,
            text,
            worktree: branching,
            ..
        } = *colors;
        let place = &line.place;
        let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
        let mut name = if place.is_loose() {
            "Terminals".to_owned()
        } else {
            places::name(place, worktree)
        };
        if worktree.is_some_and(|worktree| worktree.missing) {
            name.push_str(" (missing)");
        }
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let badge = status::of_place(tabs.iter().copied());
        let tone = badge.as_ref().map(|badge| badge.tone);

        let mut words = div()
            .flex_1()
            .min_w_0()
            .py_1()
            .flex()
            .flex_col()
            .child(div().truncate().child(SharedString::from(name)));
        if let Some(badge) = badge {
            words = words.child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_size(BADGE_TEXT_SIZE)
                    .text_color(dim)
                    .child(SharedString::from(badge.text)),
            );
        }

        let actions = match worktree {
            Some(worktree) => menu::of_worktree(worktree, &self.agents),
            None => menu::to_start(place, &self.agents),
        };
        let to_show = place.clone();
        let mut row = div()
            .id(("place", index))
            .named(&self.drawn, || {
                format!("place:{}/{}", place.repository, place.worktree)
            })
            .flex_shrink_0()
            .flex()
            .gap_2()
            .px_2()
            .cursor_pointer()
            .hover(move |style| style.bg(hovered))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select_place(to_show.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, actions.clone(), window, cx);
                }),
            );
        // What ties a worktree to the main working tree above it, as
        // `tree` draws it: a line that comes down to the middle of its
        // name, and goes on to the next one if there is one.
        // In the colour of a worktree, which what is above its tabs has
        // too: the eye ties the two.
        if place.is_attached() {
            let mut below = div().flex_1();
            if !line.last {
                below = below.border_l_1().border_color(branching);
            }
            row = row.child(
                div()
                    .flex_shrink_0()
                    .ml(px(3.))
                    .w(BRANCHING_WIDTH)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_shrink_0()
                            .h(BRANCHING_HEIGHT)
                            .border_l_1()
                            .border_b_1()
                            .border_color(branching),
                    )
                    .child(below),
            );
        }
        row = row.child(words);
        if tabs.len() > 1 {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .self_center()
                    .text_size(BADGE_TEXT_SIZE)
                    .text_color(dim)
                    .child(SharedString::from(tabs.len().to_string())),
            );
        }
        row = row.child(colors.marker(tone).self_center());
        // A terminal outside of the repositories is opened from its line.
        if place.is_loose() {
            row = row.child(
                div()
                    .id("new-terminal")
                    .named(&self.drawn, || "new-terminal".to_owned())
                    .flex_shrink_0()
                    .self_center()
                    .px_1()
                    .text_color(dim)
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        // The line under the button is not what was
                        // clicked.
                        cx.stop_propagation();
                        this.open_tab(&Place::default(), &Runs::Terminal, window, cx);
                    }))
                    .child("+"),
            );
        }
        if self.place == *place {
            row = row.bg(chosen);
        }
        // Nothing runs there: it stands back from where something does.
        if !tabs.iter().any(|tab| !tab.stopped) {
            row = row.text_color(dim);
        }
        row
    }

    /// The line above the terminal: where the tabs are, the tabs of that
    /// place, and what opens another.
    fn render_tabs(&self, colors: &Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Colors {
            background,
            panel,
            hovered,
            border,
            dim,
            text,
            ..
        } = *colors;
        let making = match &self.selection {
            Selection::Starting(_, making) => making.as_deref(),
            _ => None,
        };
        let place = &self.place;
        // A worktree is told from the main working tree of its repository
        // by more than its name: nothing done there touches the main one.
        let (label, attached) = match making {
            Some(repository) => (format!("{repository} › new worktree"), true),
            None if place.is_loose() => ("Terminals".to_owned(), false),
            None => (self.place_label(place), place.is_attached()),
        };
        let mut heading = div()
            .flex_shrink_0()
            .max_w(px(320.))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .child(div().truncate().child(SharedString::from(label)));
        if attached {
            heading = heading.text_color(colors.worktree).child(
                div()
                    .flex_shrink_0()
                    .px_1()
                    .border_1()
                    .border_color(colors.worktree)
                    .text_size(BADGE_TEXT_SIZE)
                    .child("worktree"),
            );
        }
        let mut bar = div()
            .id("tabs")
            .flex_shrink_0()
            .h(TABS_HEIGHT)
            .flex()
            .bg(panel)
            .border_b_1()
            .border_color(if attached { colors.worktree } else { border })
            .child(heading);

        let selected = self.selected();
        // A worktree that is being made has no tab but the one that
        // starts.
        let tabs: Vec<&SessionInfo> = match making {
            Some(_) => Vec::new(),
            None => self.tabs().collect(),
        };
        let panes = self.panes();
        for (index, tab) in tabs.iter().enumerate() {
            let tone = status::badge(tab).map(|badge| badge.tone);
            let to_open = tab.id.clone();
            let is_selected = selected == Some(&tab.id);
            let on_screen = is_selected || panes.iter().any(|pane| pane.id == tab.id);
            let actions = menu::of_tab(&tab.id, on_screen, !panes.is_empty());
            let mut item = div()
                .id(("tab", index))
                .named(&self.drawn, || format!("tab:{}", tab.id))
                .relative()
                .min_w_0()
                .max_w(TAB_WIDTH)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .border_l_1()
                .border_color(border)
                .cursor_pointer()
                .hover(move |style| style.bg(hovered))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_session(to_open.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(event.position, actions.clone(), window, cx);
                    }),
                )
                .child(colors.marker(tone))
                .child(
                    div()
                        .truncate()
                        .child(SharedString::from(status::label(tab).to_owned())),
                );
            // A tab that is shown is of a piece with its terminal.
            if on_screen {
                item = item.bg(background);
            }
            // Among several, the one that has the keys is marked, as its
            // terminal is.
            if is_selected && !panes.is_empty() {
                item = item.child(focus_mark(text));
            }
            // Nothing runs in it: it stands back from those that do.
            if tab.stopped {
                item = item.text_color(dim);
            }
            bar = bar.child(item);
        }
        if matches!(self.selection, Selection::Starting(..)) {
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .border_l_1()
                    .border_color(border)
                    .bg(background)
                    .text_color(dim)
                    .child("starting…"),
            );
        }
        // What opens a tab here: one thing to start needs no menu.
        if making.is_none() && self.client.is_some() {
            let actions = menu::to_start(place, &self.agents);
            bar = bar.child(
                div()
                    .id("new-tab")
                    .named(&self.drawn, || "new-tab".to_owned())
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .border_l_1()
                    .border_color(border)
                    .text_color(dim)
                    .cursor_pointer()
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        match actions.as_slice() {
                            [only] => this.choose(only.clone(), window, cx),
                            several => {
                                this.open_menu(event.position(), several.to_vec(), window, cx)
                            }
                        }
                    }))
                    .child("+"),
            );
        }
        bar = bar.child(div().flex_1());
        // What was changed in the host since the session was started is
        // not in it: said of the tab that is shown.
        if selected
            .and_then(|selected| self.session(selected))
            .is_some_and(status::has_another_host)
        {
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_2()
                    .text_size(BADGE_TEXT_SIZE)
                    .text_color(dim)
                    .child(status::ANOTHER_HOST),
            );
        }
        // Several tabs can be looked at together: all of them at once from
        // here, and one more or one alone from the menu of a tab.
        if tabs.len() > 1 {
            bar = bar.child(
                div()
                    .id("side-by-side")
                    .named(&self.drawn, || "side-by-side".to_owned())
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .text_size(BADGE_TEXT_SIZE)
                    .text_color(dim)
                    .cursor_pointer()
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_side_by_side(window, cx);
                    }))
                    .child(if panes.is_empty() {
                        "Side by side"
                    } else {
                        "One at a time"
                    }),
            );
        }
        bar
    }

    /// The tabs that are side by side, each in a column of its own, when
    /// several are: the one that has the keys is marked. While a tab is
    /// being started, it is shown where the one it takes the place of was.
    /// `None` when one tab is shown at a time.
    fn render_panes(&self, colors: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Colors {
            border, dim, text, ..
        } = *colors;
        let panes = self.panes();
        let (starting, focused) = match &self.selection {
            Selection::Session(session) => (None, Some(session)),
            // In the place that is shown: where the tab that was looked at
            // last is.
            Selection::Starting(shown, None) => {
                (Some(&shown.view), self.last_tabs.get(&self.place))
            }
            // A worktree that is being made is not this place.
            Selection::Starting(_, Some(_)) => return None,
            Selection::Nothing => (None, None),
        };
        let has_keys = |pane: &SessionInfo| focused == Some(&pane.id);
        if panes.is_empty() || (starting.is_some() && !panes.iter().any(|pane| has_keys(pane))) {
            return None;
        }
        let mut columns = div().size_full().flex();
        for (index, pane) in panes.into_iter().enumerate() {
            let has_keys = has_keys(pane);
            let (to_select, to_start) = (pane.id.clone(), pane.id.clone());
            let content: AnyElement = match (starting, self.views.get(&pane.id)) {
                (Some(view), _) if has_keys => view.clone().into_any_element(),
                (_, Some(shown)) => shown.view.clone().into_any_element(),
                // In the place of its terminal, until it is started again:
                // a click here does it.
                (_, None) if pane.stopped => div()
                    .id(("stopped-pane", index))
                    .size_full()
                    .p(PADDING)
                    .text_color(dim)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_session(to_start.clone(), window, cx);
                    }))
                    .child(if has_keys {
                        status::WHEN_STOPPED
                    } else {
                        status::WHEN_STOPPED_BESIDE
                    })
                    .into_any_element(),
                (_, None) => div().size_full().into_any_element(),
            };
            let mut column = div()
                .id(("pane", index))
                .named(&self.drawn, || format!("pane:{}", pane.id))
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                // A click in a column gives it the keys, before its
                // terminal hears of the click.
                .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    if this.selected() != Some(&to_select) {
                        this.select(to_select.clone(), window, cx);
                    }
                }))
                .child(content);
            if index > 0 {
                column = column.border_l_1().border_color(border);
            }
            if has_keys {
                column = column.child(focus_mark(text));
            }
            columns = columns.child(column);
        }
        Some(columns.into_any_element())
    }

    /// The agents, in the place of the terminal: which are installed,
    /// which are offered where a tab is opened, and which one the `+` of a
    /// repository starts.
    fn render_agents(&self, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let Colors {
            hovered, dim, text, ..
        } = *colors;
        let small = |words: &'static str| {
            div()
                .text_size(BADGE_TEXT_SIZE)
                .text_color(dim)
                .child(words)
        };
        let mut panel = div()
            .id("agents")
            .size_full()
            .p(PADDING)
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll()
            .child("Agents")
            .child(small(
                "Those that are ticked are offered where a tab is opened. The one that is \
                 preferred is started by the + of a repository, in a new worktree.",
            ))
            .child(div().h_2());
        for (index, agent) in self.agents.iter().enumerate() {
            let (to_offer, to_prefer) = (agent.name.clone(), agent.name.clone());
            let mut name = div()
                .id(("offer-agent", index))
                .named(&self.drawn, || format!("offer:{}", agent.name))
                .w(px(190.))
                .flex()
                .gap_2()
                .child(if agent.offered { "[x]" } else { "[ ]" })
                .child(SharedString::from(agent.label.clone()));
            // One that is no longer installed can still be taken away.
            if agent.installed || agent.offered {
                name = name
                    .cursor_pointer()
                    .hover(move |style| style.bg(hovered))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.offer_agent(&to_offer, window, cx);
                    }));
            } else {
                name = name.text_color(dim);
            }
            let preference: AnyElement = if agent.installed {
                div()
                    .id(("prefer-agent", index))
                    .named(&self.drawn, || format!("prefer:{}", agent.name))
                    .w(px(110.))
                    .text_color(if agent.preferred { text } else { dim })
                    .cursor_pointer()
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.prefer_agent(&to_prefer, window, cx);
                    }))
                    .child(if agent.preferred {
                        "preferred"
                    } else {
                        "prefer"
                    })
                    .into_any_element()
            } else {
                div()
                    .w(px(110.))
                    .text_color(dim)
                    .child("not installed")
                    .into_any_element()
            };
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(name)
                    .child(preference)
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(130.))
                            .text_size(BADGE_TEXT_SIZE)
                            .text_color(dim)
                            .child(if agent.reports_status {
                                "reports its status"
                            } else {
                                "status not shown"
                            }),
                    )
                    // Where its program was found, on one line: what does
                    // not fit is cut.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(BADGE_TEXT_SIZE)
                            .text_color(dim)
                            .child(SharedString::from(if agent.installed {
                                agent.program.clone()
                            } else {
                                String::new()
                            })),
                    ),
            );
        }
        if let Some(reason) = &self.agents_unknown {
            panel = panel.child(div().text_color(colors.attention).child(SharedString::from(
                format!("The agents cannot be listed: {reason}"),
            )));
        } else if self.agents.is_empty() {
            panel = panel.child(small("The daemon listed none."));
        }
        panel
            .child(div().h_2())
            .child(small("Escape closes this."))
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.clear();
        let colors = Colors::new();
        let Colors {
            background,
            panel,
            hovered,
            chosen,
            border,
            dim,
            text,
            ..
        } = colors;
        let list = self.render_list(&colors, cx);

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
        let footer = match &self.renaming {
            // Another name is asked for the branch of a worktree.
            Some(renaming) => {
                let (before, after) = renaming.around_cursor();
                let (before, after) = task_prompt::window(before, after, PROMPT_CHARACTERS);
                footer
                    .child(div().truncate().child(SharedString::from(format!(
                        "Rename the branch {}",
                        renaming.branch
                    ))))
                    .child(
                        div()
                            .flex()
                            .px_1()
                            .bg(background)
                            .border_1()
                            .border_color(border)
                            .text_color(text)
                            .child(SharedString::from(before))
                            // Where what is typed goes.
                            .child(div().w(px(2.)).mx(px(1.)).bg(text))
                            .child(SharedString::from(after)),
                    )
                    .child(small(
                        "Its worktree stays where it is. Enter renames it, Esc cancels".to_owned(),
                    ))
            }
            None => match (&self.said, &self.prompt) {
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
                let label = session.map_or("", status::label);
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
                        .bg(background)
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
                        .named(&self.drawn, || "add-repository".to_owned())
                        .cursor_pointer()
                        .hover(move |style| style.text_color(text))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask_for_repository(window, cx);
                        }))
                        .child("+ Add a repository"),
                )
                .child(
                    div()
                        .id("choose-agents")
                        .named(&self.drawn, || "choose-agents".to_owned())
                        .cursor_pointer()
                        .hover(move |style| style.text_color(text))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.choose_agents(window, cx);
                        }))
                        .child("Agents…"),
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
            },
        };
        let sidebar = sidebar.child(footer);

        let stopped = self
            .selected()
            .and_then(|selected| self.session(selected))
            .is_some_and(|session| session.stopped);
        let side_by_side = self.render_panes(&colors, cx);
        let shown: AnyElement = match (side_by_side, self.shown_view()) {
            // In the place of the terminal, until the user has chosen.
            _ if self.choosing_agents => self.render_agents(&colors, cx),
            (Some(columns), _) => columns,
            (None, Some(view)) => view.clone().into_any_element(),
            // In the place of its terminal, until it is started again: a
            // click here does it too.
            (None, None) if stopped => div()
                .id("stopped-session")
                .size_full()
                .p(PADDING)
                .text_color(dim)
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_shown(window, cx);
                }))
                .child(status::WHEN_STOPPED)
                .into_any_element(),
            (None, None) => div()
                .size_full()
                .p(PADDING)
                .text_color(dim)
                .child(NO_TAB)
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
                    .bg(colors.attention)
                    .text_color(background)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.reconnect(window, cx);
                    }))
                    .child(SharedString::from(notice)),
            );
        }
        main = main.child(self.render_tabs(&colors, cx)).child(
            div()
                .flex_1()
                .min_h_0()
                // A terminal that is clicked takes the focus. Were a prompt
                // left open, it would still take the keys while what an
                // input method writes went to the terminal: a click here
                // closes the prompt, before the terminal hears of it, and
                // what is shown has the keys again wherever the click was.
                .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    let asked = this.prompt.take().is_some() | this.renaming.take().is_some();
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
                        .child(SharedString::from(action.label())),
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
            .bg(background)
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
