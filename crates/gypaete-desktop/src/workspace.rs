//! The window: on the left the places the sessions of the daemon are in,
//! which are the working trees of its repositories; on the right the tabs
//! of one place, and the terminal of one of them (ADR 0024).
//!
//! Sessions belong to the daemon. Closing the window ends none of them, and
//! opening it again finds them as they are. If the daemon itself goes away,
//! the window connects to the next one, which has found the same sessions.

mod beside;
mod bones;
mod company;
mod folds;
mod frame;
mod handovers;
mod look;
mod order;
mod proposals;
mod questions;
mod remotes;
mod review;
mod sheets;
mod together;
mod updates;
mod usage;

#[cfg(test)]
pub(crate) use frame::NoFrame;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::path::{Path, PathBuf};
use std::rc::Weak;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, PathPromptOptions, Pixels,
    Point, ScrollHandle, SharedString, Subscription, SystemNotification, Task, Window, prelude::*,
};
use gypaete_client::{
    self as client, AgentChoice, AgentInfo, Client, ClientError, ClientEvent, Comparison,
    CreateSession, InWorktree, Known, Question, QuestionChange, RuntimeDir, SessionId, SessionInfo,
    Usage, WindowRequest, WindowSocket, WorktreeInfo, notices, place_label, replace_daemon,
};

use crate::cli::Options;
use crate::drawn::Drawn;
use crate::gaze::Gaze;
use crate::left::{self, Left};
use crate::marble::Surface;
use crate::marks::{Eyes, Wordmark};
use crate::menu::{Action, Runs};
use crate::panel::Panel;
use crate::places::{self, Place};
use crate::settings::{self, Settings};
use crate::spine::Spines;
use crate::split::{Axis, Layout, Zone};
use crate::status::{self, About, Mark, Notice};
use crate::task_prompt::{
    Named, Outcome, RenamePrompt, Task as AskedTask, TaskPrompt, WorktreePrompt,
};
use crate::terminal_view::{Open, SharedMetrics, TerminalView, ViewEvent, pick_font};
use crate::theme;
use crate::{Failure, describe};

use self::beside::Beside;
#[cfg(test)]
pub(crate) use self::beside::Side;
use self::bones::Bones;
use self::folds::Folds;
use self::order::Landing;
use self::questions::Questions;
use self::remotes::{Exchange, Remotes};
use self::review::Reviews;
use self::sheets::Sheets;
use self::together::Groups;
pub(crate) use self::together::Picks;

pub(crate) const WINDOW_TITLE: &str = "Gypaete";

/// How this program names itself to a daemon.
const SOFTWARE: &str = concat!("gypaete-desktop ", env!("CARGO_PKG_VERSION"));

/// How long the mark of what works takes to go round and rest, and how often
/// it is drawn meanwhile: often enough to be seen moving, and far less than
/// the display could.
const TURN: Duration = Duration::from_millis(1900);
const TURN_STEP: Duration = Duration::from_millis(50);

/// How long after it changed how the window is is written for the next one.
const WRITTEN_AFTER: Duration = Duration::from_millis(500);

/// The least room a terminal is given by moving what is next to it.
const LEAST_PANE: Pixels = gpui::px(90.);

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
    /// A worktree is about to be removed, with its tabs: Enter does it, any
    /// other key does not. When something runs there, it is done only once
    /// a box was ticked for it, with a click or with Space.
    Removal {
        repository: String,
        worktree: String,
        /// The sessions that ran when the box was ticked, for which it was.
        /// One that is started meanwhile is not among them, and the box is
        /// then to be ticked again.
        ending: Vec<SessionId>,
        /// Whether what was committed there is merged.
        compared: Compared,
    },
    /// A worktree that came to its end is about to go, with its tabs, once
    /// it is merged: Enter does it, any other key does not. No box has to
    /// be ticked first: it is only asked where no agent works.
    Ending {
        repository: String,
        worktree: String,
        /// The commit it had when it was asked: what the user agrees to.
        head: String,
        /// Its branch goes too: a box that is ticked unless the user
        /// unticks it, with a click or with Space.
        delete_branch: bool,
    },
    /// A repository is about to be forgotten: Enter does it, any other key
    /// does not.
    Forgetting { repository: String },
    /// Worktrees are about to be merged at once: Enter does it, any other
    /// key does not.
    Together(Box<Picks>),
    /// Such a merge is about to be given up, with what an agent did for it:
    /// Enter does it, any other key does not.
    GivingUp { repository: String },
    /// A session whose program still runs is about to be closed: Enter does
    /// it, any other key does not.
    Closing(SessionId),
}

/// How a worktree came to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Its work is ready to be merged.
    Ready,
    /// Its work was said to be ready, and the main working tree has it.
    Merged,
    /// It was removed with git itself: only its tabs are left.
    Removed,
}

impl End {
    /// What is said of the worktree, in a word.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Ready => "ready to merge",
            Self::Merged => "merged",
            Self::Removed => "removed",
        }
    }
}

/// What the daemon says of the commits of a worktree next to those of the
/// main working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Compared {
    /// It was asked, and has not answered.
    Asked,
    Told(Comparison),
    /// It could not tell. A daemon older than this window does not know the
    /// question.
    Unknown,
}

/// A tab that is being dragged.
#[derive(Clone, Debug)]
pub(crate) struct DraggedTab(SessionId);

/// What is between two terminals, while it is dragged: the parts that lead
/// to the split it is in, and which part of that split it is before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Divider {
    path: Vec<usize>,
    index: usize,
}

/// Where the tab that is being dragged would go.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Dropping {
    /// The tab of the terminal it is over.
    target: SessionId,
    zone: Zone,
    /// When that terminal is its own: the tab that has the rest of its
    /// room, which was not on the screen.
    beside: Option<SessionId>,
}

/// The edge of the list, while it is dragged.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ListEdge;

/// A menu that is open on a line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    /// Where the click that opened it was.
    at: Point<Pixels>,
    pub(crate) actions: Vec<Action>,
    /// The proposal it chooses for, by its number, instead of the actions:
    /// it is then under the button that opened it.
    choice: Option<u64>,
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
    /// The worktrees that have tabs, and that git did not know any more
    /// when the daemon last listed those of their repository.
    removed_with_git: HashSet<Place>,
    /// The end of the turn of an agent that was on the screen, by when it
    /// was: what it said then was read. Kept by the window, as what was
    /// looked at.
    read: HashMap<SessionId, u64>,
    /// The agents that can be started by their name, as the daemon last
    /// listed them: those that are offered are in the menus.
    pub(crate) agents: Vec<AgentInfo>,
    /// Why the daemon could not list them, when it could not.
    pub(crate) agents_unknown: Option<String>,
    /// The agents are being asked for.
    listing_agents: bool,
    /// They changed again since they were asked for.
    listing_agents_again: bool,
    /// What the agents last said of the limits of their accounts (ADR
    /// 0048), as the daemon told it. Nothing from a daemon that does not
    /// know of them.
    pub(crate) usage: Vec<Usage>,
    listing_usage: bool,
    listing_usage_again: bool,
    /// What draws the window again when a limit starts again.
    next_reset: Option<Task<()>>,
    /// The agents are shown in the place of a terminal, for the user to
    /// choose those that are offered.
    pub(crate) in_settings: bool,
    /// The changes of a worktree, which are shown in the place of a
    /// terminal too.
    reviews: Reviews,
    /// What waits for the user, which is shown there as well.
    questions: Questions,
    /// What agents write for the user to read, which is shown there too.
    sheets: Sheets,
    /// How either shares the window with the terminals.
    beside: Beside,
    /// Which worktrees can be merged at once.
    groups: Groups,
    folds: Folds,
    /// What goes on with the remotes.
    remotes: Remotes,
    /// The place whose tabs are shown.
    pub(crate) place: Place,
    /// The tabs that were looked at, the last one at the end. The last one
    /// of a place is shown when the place is returned to.
    looked_at: Vec<SessionId>,
    /// How the tabs share the room in the places that show several. A
    /// place that is not here shows one tab at a time.
    pub(crate) layouts: HashMap<Place, Layout>,
    /// Where the tab that is being dragged would go.
    dropping: Option<Dropping>,
    /// Where the repository or the worktree that is being dragged would go.
    landing: Option<Landing>,
    /// It was over the place of another one since it is dragged.
    went_elsewhere: bool,
    /// How wide the list is.
    pub(crate) panel: Panel,
    /// Its edge is being dragged: its width is kept once it is let go.
    resizing: bool,
    /// The names of the repositories, for when the list is folded.
    spines: Spines,
    /// The sessions the daemon said are gone. A program can end while its
    /// session is still being opened here: it is not to come back as a tab.
    removed: HashSet<SessionId>,
    /// When the window opened: what turns is as far as the time since.
    opened: Instant,
    /// Something that turns was drawn in the last frame.
    turns: Cell<bool>,
    /// What draws the next step of it.
    turning: Option<Task<()>>,
    /// The prompt for a task, while it is open.
    pub(crate) prompt: Option<TaskPrompt>,
    /// The prompt for the name of a new worktree, while it is open.
    pub(crate) naming: Option<WorktreePrompt>,
    /// The prompt for the name of a branch, while it is open.
    pub(crate) renaming: Option<RenamePrompt>,
    /// What a prompt opens with is being asked for: the repositories, or a
    /// name.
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
    /// What happens to the lines of the worktrees that leave the list.
    bones: Bones,
    /// Which stones this window is made of: no two windows have the same.
    stone: u32,
    /// The marble behind the list, and that of a page that shows no
    /// terminal.
    list_surface: Entity<Surface>,
    page_surface: Entity<Surface>,
    /// How far the tabs are scrolled, when they are too many for the room
    /// there is, and which was last brought into sight, in what room.
    tabs_scroll: ScrollHandle,
    tab_followed: (Option<usize>, Pixels),
    eyes: Eyes,
    wordmark: Wordmark,
    /// What the eye next to the name of the window does.
    pub(crate) gaze: Gaze,
    /// Since when what is being started is.
    starting_since: Instant,
    metrics: SharedMetrics,
    print_metrics: bool,
    /// `--bench-typing`: the window closes when the typing is done.
    bench: bool,
    failure: Failure,
    events_task: Option<Task<()>>,
    _quit: Subscription,
    /// Says what the user looks at when they go to another window and come
    /// back.
    _activation: Subscription,
    /// How the icon of the notification area knows of this window, once it
    /// can.
    socket: Weak<WindowSocket>,
    /// How the window is, as of the last frame, and as it was last written
    /// for the next window.
    left: Left,
    written: Left,
    /// What writes it, a moment after it changed.
    writing: Option<Task<()>>,
    /// The proposals and the requests that were handed over whose message is
    /// shown whole, by kind and number, and the proposals the user
    /// started, until they are gone.
    unfolded: HashSet<(&'static str, u64)>,
    accepted: HashSet<u64>,
    /// What the user chose to start a proposal with, by its number, where it
    /// is not what was proposed.
    chosen: HashMap<u64, AgentChoice>,
    /// Why the user dismisses a proposal, by its number, from the moment
    /// they click where it is written.
    pub(crate) reasons: HashMap<u64, proposals::Reason>,
    /// The agents of one folder of which the user knows that they are there
    /// together: it is not said again until another one is opened.
    company_seen: HashSet<SessionId>,
    /// Where the button went down on what the window is moved by.
    moving: Option<Point<Pixels>>,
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
        let left = left::kept(cx);
        let quit = cx.on_app_quit(|this, cx| {
            this.report_metrics();
            this.write_left(cx);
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
            removed_with_git: HashSet::new(),
            read: left.read.clone(),
            agents: Vec::new(),
            agents_unknown: None,
            listing_agents: false,
            listing_agents_again: false,
            usage: Vec::new(),
            listing_usage: false,
            listing_usage_again: false,
            next_reset: None,
            in_settings: false,
            reviews: Reviews::new(left.reviewed.clone(), left.comments.clone()),
            questions: Questions::new(left.answers.clone(), cx),
            sheets: Sheets::new(cx),
            beside: Beside::new(left.side_share),
            groups: Groups::default(),
            folds: Folds::default(),
            remotes: Remotes::default(),
            place: Place::default(),
            looked_at: left.looked_at.clone(),
            layouts: left.layouts.clone(),
            dropping: None,
            landing: None,
            went_elsewhere: false,
            panel: Panel::kept(cx),
            resizing: false,
            spines: Spines::default(),
            removed: HashSet::new(),
            opened: cx.background_executor().now(),
            turns: Cell::new(false),
            turning: None,
            prompt: None,
            naming: None,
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
            bones: Bones::default(),
            stone: RandomState::new().hash_one(WINDOW_TITLE) as u32,
            list_surface,
            page_surface,
            tabs_scroll: ScrollHandle::new(),
            tab_followed: (None, Pixels::ZERO),
            eyes: Eyes::new(),
            wordmark: Wordmark::new(),
            gaze: Gaze::default(),
            starting_since: Instant::now(),
            metrics,
            print_metrics: options.metrics,
            bench: options.bench_typing.is_some(),
            failure,
            events_task: None,
            _quit: quit,
            _activation: cx.observe_window_activation(window, |this, window, cx| {
                this.say_what_is_looked_at(window);
                this.see_sheet(window, cx);
            }),
            socket: Weak::new(),
            left: left.clone(),
            written: left.clone(),
            writing: None,
            unfolded: HashSet::new(),
            accepted: HashSet::new(),
            chosen: HashMap::new(),
            reasons: HashMap::new(),
            company_seen: HashSet::new(),
            moving: None,
            drawn: Drawn::default(),
            #[cfg(test)]
            notices: Vec::new(),
        };
        workspace.adopt(connection, window, cx);

        // What was asked for on the command line; failing that what the last
        // window showed; failing that the most recent session; failing that
        // a shell, as a terminal would open.
        let is_there = |asked: &SessionId| workspace.session(asked).is_some();
        let asked = options.session.as_deref().map(SessionId::new);
        let asked = asked.filter(is_there);
        let without_a_tab = asked.is_none()
            && left.session.is_none()
            && !left.place.is_loose()
            && workspace.worktree(&left.place).is_some();
        let asked = asked.or_else(|| left.session.clone().filter(is_there));
        if options.bench_typing.is_some()
            || !options.program.is_empty()
            || workspace.sessions.is_empty()
        {
            let create = session_to_create(&options.program);
            workspace.start(create, options.bench_typing, window, cx);
        } else if let Some(asked) = asked {
            workspace.select(asked, window, cx);
        } else if without_a_tab {
            workspace.select_place(left.place, window, cx);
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

    /// The tabs of the place that is shown which share the screen, from
    /// left to right and from top to bottom. None when it shows one tab at
    /// a time.
    pub(crate) fn panes(&self) -> Vec<&SessionInfo> {
        self.panes_of(&self.place)
    }

    fn panes_of(&self, place: &Place) -> Vec<&SessionInfo> {
        self.layouts
            .get(place)
            .map(|layout| {
                let tabs = layout.tabs().into_iter();
                tabs.filter_map(|tab| self.session(tab)).collect()
            })
            .unwrap_or_default()
    }

    /// Takes out of the layouts the tabs that are gone, or that turned out
    /// to be somewhere else.
    fn tidy_layouts(&mut self) {
        let sessions = &self.sessions;
        self.layouts = std::mem::take(&mut self.layouts)
            .into_iter()
            .filter_map(|(place, layout)| {
                let left = layout.keeping(&|tab| {
                    sessions
                        .iter()
                        .any(|known| known.id == *tab && place.holds(known))
                })?;
                // One tab alone shares nothing.
                left.is_split().then_some((place, left))
            })
            .collect();
    }

    /// Whether the directory of a place is gone from where it was, as the
    /// daemon last said.
    pub(crate) fn is_missing(&self, place: &Place) -> bool {
        self.worktree(place).is_some_and(|known| known.missing)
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
        place_label(&place.repository, &place.worktree, self.worktree(place))
    }

    /// The same, for what is said or asked about a whole repository or one
    /// of its worktrees: the main working tree is the repository itself.
    fn heading_of(&self, place: &Place) -> String {
        if place.is_attached() {
            self.place_label(place)
        } else {
            place.repository.clone()
        }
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
        let last = self.last_look_at(&self.place).cloned();
        // Where several tabs share the screen, one that was not among them
        // takes the place of the one that was looked at last: what is
        // selected is on the screen.
        if let Some(layout) = self.layouts.get_mut(&self.place)
            && !layout.holds(selected)
        {
            let leaving = last
                .filter(|last| layout.holds(last))
                .or_else(|| layout.tabs().first().copied().cloned());
            if let Some(leaving) = leaving {
                layout.put_in_place_of(&leaving, selected);
            }
        }
        self.looked_at.retain(|tab| tab != selected);
        self.looked_at.push(selected.clone());
    }

    /// The tab of a place that was looked at last, if one was.
    fn last_look_at(&self, place: &Place) -> Option<&SessionId> {
        let mut looked_at = self.looked_at.iter().rev();
        looked_at.find(|tab| self.session(tab).is_some_and(|tab| place.holds(tab)))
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

    /// Whether the marble of what is shown is drawn. Tabs that share the screen
    /// have none, even those that are stopped.
    #[cfg(test)]
    pub(crate) fn has_its_marble(&self, cx: &App) -> bool {
        self.list_surface.read(cx).is_complete()
            && (self.shown_view().is_some()
                || self.panes().len() > 1
                || self.page_surface.read(cx).is_complete())
    }

    /// Whether something that turns was drawn, and will be again.
    #[cfg(test)]
    pub(crate) fn is_turning(&self) -> bool {
        self.turns.get() && self.turning.is_some()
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
        places::merges_first(&mut self.worktrees);
        // This daemon is still to be asked.
        self.groups = Groups::default();
        self.daemon = daemon;
        places::arrange(&mut self.sessions, &self.worktrees);
        self.note_what_was_removed();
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
        self.tidy_layouts();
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
        self.reconnect_review(cx);
        self.list_questions(window, cx);
        self.show_selection(window, cx);
        self.list_agents(window, cx);
        self.list_usage(window, cx);
        self.keep_fetching(cx);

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
            ClientEvent::WorktreesChanged => {
                self.list_worktrees(window, cx);
                self.refresh_review(cx);
            }
            ClientEvent::AgentsChanged => self.list_agents(window, cx),
            ClientEvent::QuestionsChanged => self.list_questions(window, cx),
            ClientEvent::UsageChanged => self.list_usage(window, cx),
            ClientEvent::MergedTogether(merged) => {
                self.were_merged(&merged, cx);
                self.list_worktrees(window, cx);
            }
            ClientEvent::SessionAdded(info) | ClientEvent::SessionChanged(info) => {
                // A session in a worktree the daemon did not list: one that
                // was made with git itself, of which the daemon tells
                // nothing.
                if added && !places::is_listed(&info, &self.worktrees) {
                    self.list_worktrees(window, cx);
                }
                let selected = self.selected() == Some(&info.id);
                let before = self.sessions.iter().find(|known| known.id == info.id);
                // Only what changes is news, and whoever is looking at the
                // session sees what it does.
                let news = match before {
                    Some(before) if self.looks_at(window) != Some(&info.id) => {
                        notices(&Known::from(before), &info)
                    }
                    _ => Vec::new(),
                };
                let place = Place::of(&info);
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
                self.note_what_was_taken(&info, cx);
                self.remember(info);
                self.follow();
                self.show_what_a_merge_started(window, cx);
                if selected && stopped {
                    self.show_selection(window, cx);
                } else if selected {
                    self.show_title(window);
                }
                self.withdraw_what_goes_on(window, cx);
                self.forget_choices(window, cx);
                for notice in news {
                    self.tell_of_session(notice, &place, cx);
                }
                cx.notify();
            }
            ClientEvent::SessionRemoved(session) => {
                let neighbour = self.forget(&session);
                self.removed.insert(session.clone());
                self.forget_choices(window, cx);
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
                self.naming = None;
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
                        what: "The daemon was not restarted".to_owned(),
                        why,
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }

    /// Tells the user through the system, for when the session is not what
    /// they are looking at. The icon of the notification area does it, for
    /// every window and without any; without the icon it is for the window
    /// (ADR 0045).
    fn tell_of_session(&mut self, notice: client::Notice, place: &Place, cx: &mut Context<Self>) {
        if self
            .socket
            .upgrade()
            .is_some_and(|socket| socket.leaves_to_the_icon(&notice.session, &notice.subject))
        {
            return;
        }
        let notice = Notice {
            title: notice.title(&self.place_label(place)),
            about: About::Session(notice.session),
            body: notice.body,
        };
        self.tell(notice, cx);
    }

    /// Tells the user through the system. What is not about a session, only
    /// the window tells.
    fn tell(&mut self, notice: Notice, cx: &mut Context<Self>) {
        #[cfg(test)]
        self.notices.push(notice.clone());
        cx.show_system_notification(SystemNotification {
            tag: notice.about.tag().into(),
            title: notice.title.into(),
            body: notice.body.into(),
            actions: Vec::new(),
        });
    }

    /// The session the user is looking at: the one that has the keys, on the
    /// screen of the window they work in.
    fn looks_at(&self, window: &Window) -> Option<&SessionId> {
        let looks = window.is_window_active() && !self.is_covered();
        self.selected().filter(|_| looks)
    }

    /// Tells the icon of the notification area what is looked at, if it
    /// changed: it says nothing of that session, nor of what is asked in
    /// those whose questions the user is shown.
    pub(crate) fn say_what_is_looked_at(&self, window: &Window) {
        if let Some(socket) = self.socket.upgrade() {
            socket.shows_questions_of(&self.shows_questions_of(window));
            socket.looks_at(self.looks_at(window));
        }
    }

    /// The icon can know of this window, from here on.
    pub(crate) fn is_known_by(&mut self, socket: Weak<WindowSocket>, window: &Window) {
        self.socket = socket;
        self.say_what_is_looked_at(window);
    }

    /// The icon of the notification area asks something of this window.
    pub(crate) fn asked(
        &mut self,
        request: WindowRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            // As its own button does. What it shows is kept for the next.
            WindowRequest::Hide => window.remove_window(),
            WindowRequest::Show(session) => {
                if let Some(session) = session {
                    self.select(session.clone(), window, cx);
                    self.open_question_of(&session, window, cx);
                }
                window.activate_window();
            }
        }
    }

    /// The user answered a notification: they want to see that session.
    pub(crate) fn notification_clicked(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = match status::about_of_tag(tag) {
            Some(About::Session(session)) => session,
            Some(About::Merge(repository)) => {
                self.select_place(self.place_of_merge(&repository), window, cx);
                window.activate_window();
                return;
            }
            None => return,
        };
        let asks = |question: &Question| question.session.as_ref() == Some(&session);
        if self.session(&session).is_some() || self.open_questions_where(asks) > 0 {
            self.select(session.clone(), window, cx);
            self.open_question_of(&session, window, cx);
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
        self.tidy_layouts();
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
                    Ok(mut worktrees) => {
                        places::merges_first(&mut worktrees);
                        let before = std::mem::replace(&mut this.worktrees, worktrees);
                        this.follow_merges(&before, window, cx);
                        this.forget_reviews();
                        places::arrange(&mut this.sessions, &this.worktrees);
                        // A session that came meanwhile can be in a worktree
                        // made since: the next answer tells.
                        if !this.listing_again {
                            this.note_what_was_removed();
                        }
                        this.withdraw_what_goes_on(window, cx);
                        let left = this.leave_what_is_gone();
                        // What could not be started because its directory is
                        // gone gives way to what says so.
                        let failed = matches!(
                            &this.selection,
                            Selection::Starting(shown, _) if shown.view.read(cx).failure().is_some()
                        ) && this.is_missing(&this.place);
                        if failed {
                            this.selection = this.tab_to_show(&this.place);
                        }
                        if left || failed {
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
    /// Asks the daemon what the agents last said of their limits.
    fn list_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.listing_usage {
            self.listing_usage_again = true;
            return;
        }
        self.listing_usage = true;
        let listing = cx.background_spawn(async move { client.list_usage() });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing_usage = false;
                // A daemon older than this window knows nothing of them:
                // nothing is shown.
                this.usage = listed.unwrap_or_default();
                this.redraw_at_the_next_reset(cx);
                if std::mem::take(&mut this.listing_usage_again) {
                    this.list_usage(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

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
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.in_settings = true;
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
                        what: "The choice of agents cannot be kept".to_owned(),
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
        self.looked_at.retain(|tab| tab != session);
        self.read.remove(session);
        // What shared the screen with it stays there: the one that comes
        // after it, or else before it, is looked at next.
        let beside_it = self.session(session).map(Place::of).and_then(|place| {
            let panes = self.panes_of(&place);
            let at = panes.iter().position(|pane| pane.id == *session)?;
            let before = at.checked_sub(1).and_then(|before| panes.get(before));
            panes.get(at + 1).or(before).map(|pane| pane.id.clone())
        });
        let index = self
            .sessions
            .iter()
            .position(|known| known.id == *session)?;
        let place = Place::of(&self.sessions.remove(index));
        self.tidy_layouts();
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
        self.in_settings = false;
        // A worktree that is being made has no changes to be beside.
        if making.is_some() {
            self.leave_side();
        } else {
            self.make_way();
        }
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
        self.starting_since = Instant::now();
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
        self.naming = None;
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
                            what: "The repositories cannot be listed".to_owned(),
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
        self.naming = None;
        self.renaming = None;
        self.menu = None;
        self.said = Some(said);
        // Whatever the key and however it is typed, it is not for the
        // terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Takes the answer to what the window said or asked: what was asked is
    /// done if the user agreed, and nothing is otherwise. Agreeing to what a
    /// box is to be ticked for first is no answer: it is still asked.
    pub(crate) fn answer(&mut self, agreed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if agreed && !self.can_agree() {
            return;
        }
        match self.said.take() {
            Some(Said::Removal {
                repository,
                worktree,
                ..
            }) if agreed => self.remove_worktree(repository, worktree, None, false, window, cx),
            Some(Said::Ending {
                repository,
                worktree,
                head,
                delete_branch,
            }) if agreed => self.end(repository, worktree, head, delete_branch, window, cx),
            Some(Said::Forgetting { repository }) if agreed => {
                self.forget_repository(repository, window, cx);
            }
            Some(Said::Closing(session)) if agreed => self.close(&session, cx),
            Some(Said::Together(picks)) if agreed => self.merge_together(&picks, window, cx),
            Some(Said::GivingUp { repository }) if agreed => {
                self.give_up(repository, window, cx);
            }
            _ => {}
        }
        self.show_selection(window, cx);
    }

    /// Notes which worktrees that have tabs git does not know any more: an
    /// agent, or the user, removed them without Gypaete.
    fn note_what_was_removed(&mut self) {
        let is_there = |place: &Place| {
            self.worktree(place)
                .is_some_and(|worktree| !worktree.missing)
        };
        self.removed_with_git = self
            .sessions
            .iter()
            .map(Place::of)
            .filter(|place| {
                place.is_attached()
                    && self.worktree(place).is_none()
                    && is_there(&Place::new(&place.repository, ""))
            })
            .collect();
    }

    /// The sessions that go with a worktree.
    fn sessions_of<'a>(&'a self, place: &'a Place) -> impl Iterator<Item = &'a SessionInfo> {
        let directory = self.worktree(place).map(|known| known.path.as_str());
        places::inside(&self.sessions, place, directory)
    }

    /// How a worktree came to its end, if it did and no agent works there
    /// or waits for the user.
    pub(crate) fn end_of(&self, place: &Place) -> Option<End> {
        if !place.is_attached() {
            return None;
        }
        let end = match self.worktree(place) {
            Some(worktree) => {
                let readiness = worktree.readiness.as_ref()?;
                if readiness.is_merged() {
                    Some(End::Merged)
                } else {
                    readiness.is_ready().then_some(End::Ready)
                }
            }
            None => self
                .removed_with_git
                .contains(place)
                .then_some(End::Removed),
        }?;
        let goes_on = self
            .sessions_of(place)
            .any(|session| matches!(status::mark(session), Mark::Working | Mark::Waiting));
        (!goes_on).then_some(end)
    }

    /// The tab to read before a worktree that came to its end goes: the one
    /// whose agent said that it is ready, then any other whose agent ended
    /// its turn while nobody looked. None once all were read.
    pub(crate) fn to_read(&self, place: &Place) -> Option<SessionId> {
        self.end_of(place)?;
        self.unread(place)
    }

    /// The same, wherever a worktree is in its life.
    fn unread(&self, place: &Place) -> Option<SessionId> {
        let by = self
            .worktree(place)
            .and_then(|known| known.readiness.as_ref()?.session.as_ref());
        self.sessions_of(place)
            .filter(|session| {
                status::mark(session) == Mark::Over
                    && self.read.get(&session.id) != Some(&session.status_unix_ms)
            })
            .max_by_key(|session| (by == Some(&session.id), session.status_unix_ms))
            .map(|session| session.id.clone())
    }

    /// The same, where it stands in the way of the end: only for a worktree
    /// that git removed, whose tabs would go with what they say. One that is
    /// ready or merged is asked about at once, and the question says that
    /// there are words to read, and leads to them (ADR 0055).
    pub(crate) fn to_read_first(&self, place: &Place) -> Option<SessionId> {
        self.to_read(place)
            .filter(|_| self.end_of(place) == Some(End::Removed))
    }

    /// Notes that what the agents on the screen last said is read: their
    /// terminals are shown, in the window the user works in.
    fn note_what_is_read(&mut self, window: &Window) {
        if self.is_covered() || !window.is_window_active() {
            return;
        }
        let selected = self.selected().and_then(|id| self.session(id));
        let on_screen: Vec<(SessionId, u64)> = selected
            .into_iter()
            .chain(
                selected
                    .is_some()
                    .then(|| self.panes())
                    .into_iter()
                    .flatten(),
            )
            .filter(|session| status::mark(session) == Mark::Over)
            .map(|session| (session.id.clone(), session.status_unix_ms))
            .collect();
        self.read.extend(on_screen);
    }

    /// Asks whether to do away with a worktree that came to its end. Its
    /// changes are opened first when it is to be merged, and then what its
    /// agents said is read: each is shown instead when it was not. One that
    /// is merged already is asked about at once.
    pub(crate) fn ask_to_end(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.to_review(place) {
            self.open_review(place, window, cx);
            return;
        }
        if let Some(session) = self.to_read_first(place) {
            self.select(session, window, cx);
            return;
        }
        if self.end_of(place).is_none() {
            return;
        }
        let ending = Said::Ending {
            repository: place.repository.clone(),
            worktree: place.worktree.clone(),
            head: self.head_of(place),
            delete_branch: true,
        };
        self.say(ending, window, cx);
        // What was committed there since the last listing is noticed, and
        // takes the question back.
        self.list_worktrees(window, cx);
    }

    /// The commit a worktree has checked out, as far as the daemon said.
    fn head_of(&self, place: &Place) -> String {
        self.worktree(place)
            .map(|worktree| worktree.head.clone())
            .unwrap_or_default()
    }

    /// Takes back the question about a worktree that came to its end when
    /// it goes on after all: an agent was given something to do, or it has
    /// changed since.
    fn withdraw_what_goes_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.withdraw_what_is_merged(window, cx);
        let Some(Said::Ending {
            repository,
            worktree,
            head,
            ..
        }) = &self.said
        else {
            return;
        };
        let place = Place::new(repository, worktree);
        if self.end_of(&place).is_none() || self.head_of(&place) != *head {
            self.said = None;
            self.show_selection(window, cx);
        }
    }

    /// Does away with a worktree that came to its end: it is merged if it
    /// was not, and removed with its tabs and, with `delete_branch`, its
    /// branch. Only the tabs are closed when git
    /// does not have it any more.
    fn end(
        &mut self,
        repository: String,
        worktree: String,
        head: String,
        delete_branch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.end_of(&Place::new(&repository, &worktree)) {
            Some(End::Ready) if !self.is_up_to_date(&Place::new(&repository, &worktree)) => {
                self.merge_with_main(repository, worktree, head, delete_branch, window, cx);
            }
            Some(End::Ready) => {
                let merge = Some(head);
                self.remove_worktree(repository, worktree, merge, delete_branch, window, cx);
            }
            Some(End::Merged) => {
                self.remove_worktree(repository, worktree, None, delete_branch, window, cx);
            }
            Some(End::Removed) => {
                let (active, inactive) = self.inside(&repository, &worktree);
                for session in active.iter().chain(&inactive) {
                    self.close(session, cx);
                }
                let place = Place::new(&repository, &worktree);
                self.bones.left(place, true);
            }
            None => {}
        }
    }

    /// What goes with a worktree when it is removed: the sessions there
    /// whose program runs, then the others.
    pub(crate) fn inside(
        &self,
        repository: &str,
        worktree: &str,
    ) -> (Vec<SessionId>, Vec<SessionId>) {
        let place = Place::new(repository, worktree);
        let directory = self.worktree(&place).map(|known| known.path.as_str());
        let (active, inactive): (Vec<&SessionInfo>, Vec<&SessionInfo>) =
            places::inside(&self.sessions, &place, directory)
                .partition(|session| !session.stopped && session.exit.is_none());
        let ids = |sessions: Vec<&SessionInfo>| {
            let sessions = sessions.into_iter();
            sessions.map(|session| session.id.clone()).collect()
        };
        (ids(active), ids(inactive))
    }

    /// Whether what is asked can be agreed to: for a worktree where
    /// something runs, once the box was ticked for all of it.
    pub(crate) fn can_agree(&self) -> bool {
        match &self.said {
            Some(Said::Removal {
                repository,
                worktree,
                ending,
                ..
            }) => {
                let (active, _) = self.inside(repository, worktree);
                active.iter().all(|session| ending.contains(session))
            }
            Some(Said::Together(picks)) => self.can_merge_together(picks),
            _ => true,
        }
    }

    /// The branch that can go with a worktree that came to its end: none
    /// when git does not have the worktree any more, or on no branch.
    pub(crate) fn branch_to_delete(&self, place: &Place) -> Option<&str> {
        if self.end_of(place)? == End::Removed {
            return None;
        }
        let branch = self.worktree(place)?.branch.as_str();
        (!branch.is_empty()).then_some(branch)
    }

    /// Ticks the box of what is asked, or unticks it: that of a removal is
    /// for what runs in the worktree now, that of a worktree that came to
    /// its end for its branch. Returns whether there is such a box.
    pub(crate) fn toggle_box(&mut self, cx: &mut Context<Self>) -> bool {
        if matches!(self.said, Some(Said::Together(_))) {
            self.toggle_pick_shown(cx);
            return true;
        }
        if let Some(Said::Ending {
            repository,
            worktree,
            ..
        }) = &self.said
        {
            let place = Place::new(repository, worktree);
            let there = self.branch_to_delete(&place).is_some();
            if let Some(Said::Ending { delete_branch, .. }) = &mut self.said
                && there
            {
                *delete_branch = !*delete_branch;
                cx.notify();
            }
            return there;
        }
        let Some(Said::Removal {
            repository,
            worktree,
            ..
        }) = &self.said
        else {
            return false;
        };
        let (active, _) = self.inside(repository, worktree);
        if active.is_empty() {
            return false;
        }
        let ticked = self.can_agree();
        if let Some(Said::Removal { ending, .. }) = &mut self.said {
            *ending = if ticked { Vec::new() } else { active };
        }
        cx.notify();
        true
    }

    /// Closes what the window asks, with nothing done.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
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
    /// for the name of a new worktree.
    fn named(&mut self, named: Named, window: &mut Window, cx: &mut Context<Self>) {
        let asked = match named {
            Named::Open => return,
            Named::Cancelled => None,
            Named::Asked(name) => Some(name),
        };
        if let (Some(prompt), Some(name)) = (self.naming.take(), asked) {
            self.new_worktree(prompt.repository, name, &prompt.runs, window, cx);
        }
        self.show_selection(window, cx);
    }

    /// Does what a key, or the button that stands for it, did to the prompt
    /// for another name.
    fn renamed(&mut self, renamed: Named, window: &mut Window, cx: &mut Context<Self>) {
        let asked = match renamed {
            Named::Open => return,
            Named::Cancelled => None,
            Named::Asked(branch) => Some(branch),
        };
        if let (Some(prompt), Some(branch)) = (self.renaming.take(), asked) {
            self.rename_branch(&prompt, branch, window, cx);
        }
        self.show_selection(window, cx);
    }

    /// Closes the choice of agents: what it took the place of is shown.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.in_settings = false;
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
        if actions.is_empty() {
            return;
        }
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.said = None;
        self.menu = Some(Menu {
            at,
            actions,
            choice: None,
        });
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
                self.ask_for_worktree(repository, runs, window, cx);
            }
            Action::ShowChanges(place) => self.open_review(&place, window, cx),
            Action::GiveAnswer {
                question, session, ..
            } => self.send_answer(question, Some(session), window, cx),
            Action::PutAway(id) => {
                self.change_question(id, QuestionChange::PutAway, window, cx);
            }
            Action::BringBack(id) => {
                self.change_question(id, QuestionChange::BringBack, window, cx);
            }
            Action::Push { place, .. } => self.exchange(place, Exchange::Push, window, cx),
            Action::Pull { place, .. } => self.exchange(place, Exchange::Pull, window, cx),
            Action::Fetch(place) => self.exchange(place, Exchange::Fetch, window, cx),
            Action::NewTask { repository } => self.ask_for_task(Some(repository), window, cx),
            Action::MarkReady { name, path, ready } => {
                self.mark_ready(name, path, ready, window, cx);
            }
            Action::AskToUpdate {
                repository,
                worktree,
            } => self.ask_to_update(repository, worktree, window, cx),
            Action::LeaveOut {
                repository,
                worktree,
            } => self.leave_out(repository, worktree, window, cx),
            Action::RenameBranch {
                repository,
                worktree,
                branch,
            } => {
                self.prompt = None;
                self.naming = None;
                self.said = None;
                self.renaming = Some(RenamePrompt::new(&repository, &worktree, &branch));
                // What is typed is for the prompt, not for the terminal.
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            Action::ShowAlone(session) => self.show_alone(session, window, cx),
            Action::CloseSession(session) => self.ask_to_close(session, window, cx),
            Action::RemoveWorktree {
                repository,
                worktree,
            } => {
                self.ask_to_remove(repository, worktree, window, cx);
            }
            Action::FindRepository { repository } => {
                self.ask_for_location(repository, window, cx);
            }
            Action::ForgetRepository { repository } => {
                self.say(Said::Forgetting { repository }, window, cx);
            }
        }
    }

    /// Asks whether to remove a worktree. Whether its work is merged is
    /// asked of the daemon meanwhile, and said in the question.
    fn ask_to_remove(
        &mut self,
        repository: String,
        worktree: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = (repository.clone(), worktree.clone());
        let client = self.client.clone();
        let removal = Said::Removal {
            repository,
            worktree,
            ending: Vec::new(),
            compared: match client {
                Some(_) => Compared::Asked,
                None => Compared::Unknown,
            },
        };
        self.say(removal, window, cx);
        let Some(client) = client else {
            return;
        };
        let asked = place.clone();
        let comparing =
            cx.background_spawn(async move { client.compare_worktree(&asked.0, &asked.1) });
        cx.spawn(async move |this, cx| {
            let told = comparing.await.map_or(Compared::Unknown, Compared::Told);
            let _ = this.update(cx, |this, cx| {
                // The question may have been answered, or be another one.
                if let Some(Said::Removal {
                    repository,
                    worktree,
                    compared,
                    ..
                }) = &mut this.said
                    && (&*repository, &*worktree) == (&place.0, &place.1)
                {
                    *compared = told;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens a tab in a place: an agent or a shell, started in the
    /// worktree. Outside of the repositories that is the home directory of
    /// the user, since where the window was started from can be in one.
    /// Nothing can run in a directory that is gone: the place is shown, and
    /// says so.
    pub(crate) fn open_tab(
        &mut self,
        place: &Place,
        runs: &Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_missing(place) {
            self.select_place(place.clone(), window, cx);
            return;
        }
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

    /// Asks what to call a new worktree, with a name to agree to: the
    /// daemon proposes one that nothing has. It is asked for first, away
    /// from the UI thread.
    fn ask_for_worktree(
        &mut self,
        repository: String,
        runs: Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.asking {
            return;
        }
        self.asking = true;
        let name = repository.clone();
        let proposing = cx.background_spawn(async move { client.propose_worktree(&name) });
        cx.spawn_in(window, async move |this, cx| {
            let proposed = proposing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
                let proposed = match proposed {
                    Ok(name) => name,
                    // A daemon older than this window has none to propose:
                    // it gives one to a worktree that is asked for without.
                    Err(error) if error.is_unsupported() => String::new(),
                    Err(error) => {
                        let refusal = Said::Refusal {
                            what: format!("No worktree can be made of {repository}"),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                        // Its directory may be what is gone.
                        this.list_worktrees(window, cx);
                        return;
                    }
                };
                this.prompt = None;
                this.renaming = None;
                this.said = None;
                this.menu = None;
                this.naming = Some(WorktreePrompt::new(repository, runs, &proposed));
                // What is typed is for the prompt, not for the terminal.
                window.focus(&this.focus_handle, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes a worktree of a repository, on the branch `name`, and opens a
    /// tab there. A branch that is new starts from what the main working
    /// tree has checked out. Without a name, the daemon gives one.
    fn new_worktree(
        &mut self,
        repository: String,
        name: String,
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
                branch: name,
                base: String::new(),
            }),
            ..session_to_create(&runs.program())
        };
        self.start_for(create, None, Some(repository), window, cx);
    }

    /// Says that the work of the worktree at `path` is ready to be merged,
    /// or that it is not any more, away from the UI thread. The daemon
    /// checks that it can be merged, and what it refuses it for is said.
    fn mark_ready(
        &mut self,
        name: String,
        path: String,
        ready: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let marking = cx.background_spawn(async move {
            if ready {
                client.mark_ready(&path, "", None).map(|_| ())
            } else {
                client.unmark_ready(&path)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let marked = marking.await;
            let _ = this.update_in(cx, |this, window, cx| match marked {
                // As for a worktree: asked without waiting to be told.
                Ok(()) => this.list_worktrees(window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: if ready {
                            format!("{name} is not ready to merge")
                        } else {
                            format!("{name} is still marked as ready")
                        },
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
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
                        what: format!("The branch {before} was not renamed"),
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
                        what: format!("{repository} was not forgotten"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Removes a worktree with the sessions there, away from the UI thread,
    /// and asks for the list again; a refusal is said. With `merge`, the
    /// commit the user agreed to, it is merged first. With `delete_branch`,
    /// its branch goes too, if it is merged. It is never forced: what git
    /// holds for work that is not committed stays.
    fn remove_worktree(
        &mut self,
        repository: String,
        worktree: String,
        merge: Option<String>,
        delete_branch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        // The first steps can be done when another one is not.
        let done = match (merge.is_some(), delete_branch) {
            (true, _) => "fully merged and removed",
            (false, true) => "fully removed",
            (false, false) => "removed",
        };
        let place = Place::new(&repository, &worktree);
        let heading = self.heading_of(&place);
        self.bones.leaves(place.clone());
        // Those the user was told of. The daemon refuses if there are more.
        let (mut close, inactive) = self.inside(&repository, &worktree);
        close.extend(inactive);
        let removing = cx.background_spawn(async move {
            match merge {
                Some(head) => {
                    client.merge_worktree(&repository, &worktree, &head, &close, delete_branch)
                }
                None => {
                    client.remove_worktree(&repository, &worktree, false, &close, delete_branch)
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let removed = removing.await;
            let _ = this.update_in(cx, |this, window, cx| match removed {
                // The daemon says that its worktrees changed, unless it is
                // older than this window: asked without waiting to be told.
                Ok(()) => {
                    this.bones.left(place, true);
                    this.list_worktrees(window, cx);
                }
                Err(error) => {
                    this.bones.left(place, false);
                    let refusal = Said::Refusal {
                        what: format!("{heading} was not {done}"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                    // What it was refused for may not be shown yet.
                    this.list_worktrees(window, cx);
                }
            });
        })
        .detach();
    }

    /// Asks for a folder with the dialog of the desktop, and makes the
    /// repository it is in known to the daemon.
    pub(crate) fn ask_for_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let otherwise = ". `gypaete repo add` adds a repository from a terminal";
        self.ask_for_folder("Add", otherwise, Self::add_repository, window, cx);
    }

    /// Asks for the folder a repository is in now, with the dialog of the
    /// desktop, and tells the daemon.
    pub(crate) fn ask_for_location(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let relocate = move |this: &mut Self, folder, window: &mut Window, cx: &mut Context<_>| {
            this.relocate_repository(repository, folder, window, cx);
        };
        self.ask_for_folder("It is here", "", relocate, window, cx);
    }

    /// Asks for a folder with the dialog of the desktop, whose button says
    /// `agree`, and does `then` with it. When there is no such dialog, what
    /// can be done `otherwise` is said.
    fn ask_for_folder(
        &mut self,
        agree: &'static str,
        otherwise: &'static str,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(agree.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(folders))) => {
                    if let Some(folder) = folders.into_iter().next() {
                        then(this, folder, window, cx);
                    }
                }
                // Nothing was chosen, or the dialog went away.
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(error)) => {
                    let refusal = Said::Refusal {
                        what: "No folder could be asked for".to_owned(),
                        why: format!("{error}{otherwise}"),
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
                Ok(added) => {
                    this.folds.unfold(&added.name);
                    this.list_worktrees(window, cx);
                }
                Err(why) => {
                    let refusal = Said::Refusal {
                        what: "The repository was not added".to_owned(),
                        why,
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Tells the daemon that a repository is now where a folder is, away
    /// from the UI thread, and asks for the list again; a refusal is said.
    pub(crate) fn relocate_repository(
        &mut self,
        repository: String,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let name = repository.clone();
        let relocating = cx.background_spawn(async move {
            match folder.to_str() {
                Some(folder) => client
                    .relocate_repository(&name, folder)
                    .map_err(|error| describe(&error)),
                None => Err(format!(
                    "the name of {} cannot be told to the daemon",
                    folder.display()
                )),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let relocated = relocating.await;
            let _ = this.update_in(cx, |this, window, cx| match relocated {
                // As for an addition: asked without waiting to be told.
                Ok(added) => {
                    this.folds.unfold(&added.name);
                    this.list_worktrees(window, cx);
                }
                Err(why) => {
                    let refusal = Said::Refusal {
                        what: format!("{repository} was not found there"),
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
        self.in_settings = false;
        self.make_way();
        self.selection = Selection::Session(session);
        self.show_selection(window, cx);
    }

    /// The tab that takes the rest of the room when one is dropped on a side
    /// of its own terminal.
    fn to_share_with(&self, dragged: &SessionId) -> Option<SessionId> {
        let tabs: Vec<&SessionId> = self.tabs().map(|tab| &tab.id).collect();
        let panes = self.panes();
        places::to_share_with(dragged, &tabs, &self.looked_at, |tab| {
            panes.iter().any(|pane| pane.id == *tab)
        })
    }

    /// Takes note of where the tab that is dragged is, over the terminal of
    /// `target`: what it would do there is shown. Over its own, it goes on
    /// a side if there is another tab to leave the rest to.
    fn drag_over(
        &mut self,
        target: &SessionId,
        dragged: &SessionId,
        terminal: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dropping = if terminal.contains(&at) {
            let zone = Zone::at(terminal, at);
            let own = target == dragged;
            let beside = if own {
                self.to_share_with(dragged)
            } else {
                None
            };
            let goes_there = !own || (zone != Zone::Middle && beside.is_some());
            goes_there.then(|| Dropping {
                target: target.clone(),
                zone,
                beside,
            })
        } else if self
            .dropping
            .as_ref()
            .is_some_and(|dropping| dropping.target == *target)
        {
            None
        } else {
            return;
        };
        if self.dropping != dropping {
            self.dropping = dropping;
            cx.notify();
        }
    }

    /// Puts a tab where it was dropped, on the terminal it is over: on the
    /// side it is near, or in its place. On a side of its own terminal, the
    /// tab that was looked at before it has the rest. It has the keys from
    /// then on.
    fn drop_tab(&mut self, dragged: &SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dropping) = self.dropping.take() else {
            return;
        };
        let Dropping {
            target,
            zone,
            beside,
        } = dropping;
        let here = |id: &SessionId| self.session(id).is_some_and(|tab| self.place.holds(tab));
        if !here(dragged) || !here(&target) || !beside.as_ref().is_none_or(here) {
            return;
        }
        let mut layout = self
            .layouts
            .remove(&self.place)
            .unwrap_or_else(|| Layout::Tab(target.clone()));
        // It leaves its place to the other one, and is dropped on that.
        let target = match beside {
            Some(beside) => {
                layout.put_in_place_of(&target, &beside);
                beside
            }
            None => target,
        };
        let layout = layout.drop_on(&target, zone, dragged);
        if layout.is_split() {
            self.layouts.insert(self.place.clone(), layout);
        }
        self.select(dragged.clone(), window, cx);
    }

    /// Gives the terminals before and after a divider the room that puts it
    /// under the pointer. `split` is where the split it is in is drawn.
    fn move_divider(
        &mut self,
        divider: &Divider,
        split: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let layout = self.layouts.get_mut(&self.place);
        let Some(shared) = layout.and_then(|layout| layout.split_at(&divider.path)) else {
            return;
        };
        let (at, length) = match shared.axis {
            Axis::Across => (at.x - split.origin.x, split.size.width),
            Axis::Down => (at.y - split.origin.y, split.size.height),
        };
        shared.move_divider(divider.index, at / length, LEAST_PANE / length);
        cx.notify();
    }

    /// Gives the terminals of the split a divider is in the same room.
    fn even_out(&mut self, divider: &Divider, cx: &mut Context<Self>) {
        let layout = self.layouts.get_mut(&self.place);
        if let Some(split) = layout.and_then(|layout| layout.split_at(&divider.path)) {
            split.even();
            cx.notify();
        }
    }

    /// Folds the list to the marks of its places, or unfolds it.
    pub(crate) fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.panel.folded = !self.panel.folded;
        self.panel.keep(cx);
        cx.notify();
    }

    /// How far what turns is, from 0 to 1.
    fn turn(&self, cx: &App) -> f32 {
        let since = cx.background_executor().now().duration_since(self.opened);
        let turns = since.as_secs_f64() / TURN.as_secs_f64();
        turns.fract() as f32
    }

    /// Leaves nothing to chance: the marble of the window, and what the bird
    /// does when a line falls. A film is then the same each time it is made.
    #[cfg(test)]
    pub(crate) fn leave_nothing_to_chance(&mut self, stone: u32, visit: u16) {
        self.stone = stone;
        self.bones.visit = Some(visit);
    }

    /// Something is being started, and did not fail.
    fn is_starting(&self, cx: &App) -> bool {
        matches!(&self.selection, Selection::Starting(shown, _)
            if shown.view.read(cx).failure().is_none())
    }

    /// Has the next step of what turns drawn, if something does. Each step
    /// asks for the next one when it is drawn: nothing is woken up when
    /// nothing turns, or when the window is not shown.
    fn keep_turning(&mut self, cx: &mut Context<Self>) {
        if self.turning.is_some() {
            return;
        }
        let step = cx.background_executor().timer(TURN_STEP);
        self.turning = Some(cx.spawn(async move |this, cx| {
            step.await;
            let _ = this.update(cx, |this, cx| {
                this.turning = None;
                if this.turns.get() {
                    cx.notify();
                }
            });
        }));
    }

    /// Shows a tab alone, where several shared the screen.
    pub(crate) fn show_alone(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(place) = self.session(&session).map(Place::of) {
            self.layouts.remove(&place);
        }
        self.select(session, window, cx);
    }

    /// Shows a place whose line was clicked: where it came to its end, what
    /// is to be read of it first. This is when it matters that its
    /// directory is still where it was, which nothing else tells: the
    /// daemon is asked again.
    pub(crate) fn visit(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        match self.to_read(&place) {
            Some(session) => self.select(session, window, cx),
            None => self.select_place(place, window, cx),
        }
        self.list_worktrees(window, cx);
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
        self.in_settings = false;
        self.selection = self.tab_to_show(&place);
        self.place = place;
        self.show_selection(window, cx);
    }

    /// What to show of a place: the tab that was last looked at there, or
    /// else the one started last, or nothing where there is no tab.
    fn tab_to_show(&self, place: &Place) -> Selection {
        let tab = self
            .last_look_at(place)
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
        // Nor can it start where its directory is no more.
        if !self.session(selected)?.stopped || self.is_missing(&self.place) {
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
    /// around its ends. Where several share the screen, among those: the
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
        // share it.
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
        self.attend(window, cx);
        // What is typed goes to what is shown, unless the window is asking
        // something: the answer has the keys until it is given.
        let asking = self.prompt.is_some()
            || self.naming.is_some()
            || self.renaming.is_some()
            || self.said.is_some()
            || self.menu.is_some()
            || self.in_settings;
        let terminal = || Some(self.shown_view()?.read(cx).focus_handle.clone());
        let focus = (!asking)
            .then(|| self.focus_of_side(cx).or_else(terminal))
            .flatten()
            .unwrap_or_else(|| self.focus_handle.clone());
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
            ViewEvent::Created(info) if self.removed.contains(&info.id) => {
                // Its program ended, and the daemon said that it is gone,
                // before this came.
                if matches!(&self.selection, Selection::Starting(shown, _) if shown.view == *view) {
                    self.selection = self.latest_here();
                    self.show_selection(window, cx);
                }
            }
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
                // It may be that its directory is gone.
                self.list_worktrees(window, cx);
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
    /// Notes how the window is, and has it written for the next one if it
    /// changed: a moment later, once for all that changes meanwhile, as
    /// while its edge is dragged.
    fn note_how_it_is(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !left::is_kept(cx) {
            return;
        }
        // What is being started will be there to be shown.
        if !matches!(self.selection, Selection::Starting(..)) {
            self.left.session = self.selected().cloned();
            self.left.place = self.place.clone();
        }
        // The sessions of a daemon that is away are still there.
        if self.client.is_some() {
            let sessions = &self.sessions;
            let is_there = |id: &SessionId| sessions.iter().any(|known| known.id == *id);
            self.left.looked_at = self.looked_at.clone();
            self.left.looked_at.retain(is_there);
            self.left.read = self.read.clone();
            self.left.read.retain(|id, _| is_there(id));
        }
        self.left.layouts = self.layouts.clone();
        self.left.reviewed = self.reviews.reviewed.clone();
        self.left.comments = self.reviews.comments.clone();
        self.left.answers = self.questions.drafts();
        self.left.side_share = self.beside.share;
        self.left.note_bounds(window.inner_window_bounds());
        if self.left == self.written || self.writing.is_some() {
            return;
        }
        let later = cx.background_executor().timer(WRITTEN_AFTER);
        self.writing = Some(cx.spawn(async move |this, cx| {
            later.await;
            let _ = this.update(cx, |this, cx| {
                this.writing = None;
                this.write_left(cx);
            });
        }));
    }

    fn write_left(&mut self, cx: &App) {
        if self.left != self.written {
            left::keep(&self.left, cx);
            self.written = self.left.clone();
        }
    }

    /// Changes a setting of the application, for this window too.
    pub(crate) fn set(
        &mut self,
        change: impl FnOnce(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = settings::current(cx);
        let settings = settings::change(change, cx);
        if settings.frame.decorations() != before.frame.decorations() {
            frame::ask_for(settings.frame, window, cx);
        }
        if settings.fetches != before.fetches {
            self.keep_fetching(cx);
        }
        cx.refresh_windows();
    }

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
        // Escape folds the list of all that waits.
        if self.questions.overview && event.keystroke.key == "escape" {
            self.fold_overview(window, cx);
            cx.stop_propagation();
            return;
        }
        // What the window said or asked is answered by the next key: Enter
        // for what was asked to be done, any key for the rest to go away.
        if self.said.is_some() {
            let held = event.keystroke.modifiers;
            // The arrows are for the boxes, where there are several.
            if let (Some(Said::Together(picks)), "up" | "down") =
                (&mut self.said, event.keystroke.key.as_str())
            {
                picks.step(event.keystroke.key == "down");
                cx.stop_propagation();
                cx.notify();
                return;
            }
            // Space is for the box, where there is one to tick.
            if event.keystroke.key == "space" && !held.modified() && self.toggle_box(cx) {
                cx.stop_propagation();
                return;
            }
            let agreed = event.keystroke.key == "enter" && !held.modified();
            self.answer(agreed, window, cx);
            cx.stop_propagation();
            return;
        }
        // While a name is asked for, every key is for its prompt.
        if let Some(prompt) = &mut self.naming {
            let held = event.keystroke.modifiers;
            if held.control && !held.alt && !held.platform && event.keystroke.key == "v" {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    prompt.insert(&text);
                }
            } else {
                let named = prompt.key(&event.keystroke);
                self.named(named, window, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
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
        if self.in_settings && event.keystroke.key == "escape" && !held.modified() {
            self.close_settings(window, cx);
            cx.stop_propagation();
            return;
        }
        // A stopped session that is looked at is started by Enter, as by
        // a click on its tab.
        if event.keystroke.key == "enter"
            && !held.modified()
            && !self.is_covered()
            && !self.keys_are_for_side()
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
            ("d", true) => self.toggle_review(window, cx),
            ("q", true) => self.toggle_questions(window, cx),
            ("f", true) if self.side().is_some() => self.spread_side(window, cx),
            // The side is what has the keys, and not the tab next to it.
            ("w", true) if self.keys_are_for_side() => self.close_side(window, cx),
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
