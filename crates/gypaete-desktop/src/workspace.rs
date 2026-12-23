//! The window: on the left the places the sessions of the daemon are in,
//! which are the working trees of its repositories; on the right the tabs
//! of one place, and the terminal of one of them (ADR 0024).
//!
//! Sessions belong to the daemon. Closing the window ends none of them, and
//! opening it again finds them as they are. If the daemon itself goes away,
//! the window connects to the next one, which has found the same sessions.

mod look;

use std::collections::HashMap;
use std::hash::{BuildHasher as _, RandomState};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, PathPromptOptions, Pixels, Point,
    SharedString, Subscription, SystemNotification, Task, Window, prelude::*,
};
use gypaete_client::{
    AgentInfo, Client, ClientError, ClientEvent, CreateSession, InWorktree, RuntimeDir, SessionId,
    SessionInfo, WorktreeInfo, replace_daemon,
};

use crate::cli::Options;
use crate::drawn::Drawn;
use crate::marble::Surface;
use crate::marks::Eyes;
use crate::menu::{Action, Runs};
use crate::places::{self, Place};
use crate::status::{self, Notice};
use crate::task_prompt::{Outcome, RenamePrompt, Renamed, Task as AskedTask, TaskPrompt};
use crate::terminal_view::{Open, SharedMetrics, TerminalView, ViewEvent, pick_font};
use crate::theme;
use crate::{Failure, describe};

pub(crate) const WINDOW_TITLE: &str = "Gypaete";

/// How this program names itself to a daemon.
const SOFTWARE: &str = concat!("gypaete-desktop ", env!("CARGO_PKG_VERSION"));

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

/// What the window says or asks, over everything else, until it is answered:
/// with a key, or with a click.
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
    /// The font of terminals, for what is typed for one.
    font_family: SharedString,
    /// Which stones this window is made of: no two windows have the same.
    stone: u32,
    /// The marble behind the list, and that of a page that shows no
    /// terminal.
    list_surface: Entity<Surface>,
    page_surface: Entity<Surface>,
    eyes: Eyes,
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
        let surface = |cx: &mut Context<Self>| {
            let surface = cx.new(|_| Surface::default());
            // Its marble comes in after it was asked for.
            cx.observe(&surface, |_, _, cx| cx.notify()).detach();
            surface
        };
        let (list_surface, page_surface) = (surface(cx), surface(cx));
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
            stone: RandomState::new().hash_one(WINDOW_TITLE) as u32,
            list_surface,
            page_surface,
            eyes: Eyes::new(),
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

    /// Whether the marble of what is shown is drawn.
    #[cfg(test)]
    pub(crate) fn has_its_marble(&self, cx: &App) -> bool {
        self.list_surface.read(cx).is_complete()
            && (self.shown_view().is_some() || self.page_surface.read(cx).is_complete())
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
        // Before any terminal is asked for: the first screen of each has the
        // colors of the window.
        client.set_palette(theme::current(cx).palette());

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

    /// Goes to the other theme, for the window and for the terminals it
    /// shows.
    pub(crate) fn switch_theme(&mut self, cx: &mut Context<Self>) {
        let theme = theme::switch(cx);
        if let Some(client) = &self.client {
            client.set_palette(theme.palette());
        }
        cx.refresh_windows();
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
                Open::Create(Box::new(create)),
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

    /// Says or asks something over the window. The next key answers it, and
    /// is for nothing else.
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

    /// Takes the answer to what the window said or asked: what was asked is
    /// done if the user agreed, and nothing is otherwise.
    pub(crate) fn answer(&mut self, agreed: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.said.take() {
            Some(Said::Removal {
                repository,
                worktree,
            }) if agreed => self.remove_worktree(repository, worktree, window, cx),
            Some(Said::Forgetting { repository }) if agreed => {
                self.forget_repository(repository, window, cx);
            }
            Some(Said::Closing(session)) if agreed => self.close(&session, cx),
            _ => {}
        }
        self.show_selection(window, cx);
    }

    /// Closes what the window asks, with nothing done.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.renaming = None;
        self.answer(false, window, cx);
    }

    /// Starts the task that is typed in the prompt, if it is one yet.
    fn submit_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.prompt.as_ref().and_then(TaskPrompt::task) {
            self.prompt = None;
            self.start_task(task, window, cx);
        }
    }

    /// Does what a key, or the button that stands for it, did to the prompt
    /// for a name.
    fn renamed(&mut self, renamed: Renamed, window: &mut Window, cx: &mut Context<Self>) {
        let asked = match renamed {
            Renamed::Open => return,
            Renamed::Cancelled => None,
            Renamed::Asked(branch) => Some(branch),
        };
        if let (Some(prompt), Some(branch)) = (self.renaming.take(), asked) {
            self.rename_branch(&prompt, branch, window, cx);
        }
        self.show_selection(window, cx);
    }

    /// Closes the choice of agents: what it took the place of is shown.
    fn stop_choosing_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing_agents = false;
        self.show_selection(window, cx);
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
        if self.said.is_some() {
            let held = event.keystroke.modifiers;
            let agreed = event.keystroke.key == "enter" && !held.modified();
            self.answer(agreed, window, cx);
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
            let renamed = prompt.key(&event.keystroke);
            self.renamed(renamed, window, cx);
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
            self.stop_choosing_agents(window, cx);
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
