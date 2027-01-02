//! The window: on the left the places the sessions of the daemon are in,
//! which are the working trees of its repositories; on the right the tabs
//! of one place, and the terminal of one of them (ADR 0024).
//!
//! Sessions belong to the daemon. Closing the window ends none of them, and
//! opening it again finds them as they are. If the daemon itself goes away,
//! the window connects to the next one, which has found the same sessions.

mod about;
mod beside;
mod bones;
mod company;
mod computers_page;
mod connection;
mod decisions;
mod dialogs;
mod doing;
mod elsewhere;
mod ending;
mod folded;
mod folds;
mod frame;
mod handovers;
mod in_the_way;
mod keys;
mod leaks;
mod list;
mod look;
mod mains;
mod menus;
mod notifications;
mod order;
mod others;
mod page;
mod panes;
mod project;
mod prompts;
mod proposals;
mod pulls;
mod questions;
mod remains;
mod remotes;
mod repositories;
mod review;
mod selection;
mod settings_page;
mod sheets;
mod tabs;
pub(crate) mod talk;
mod together;
mod updates;
mod usage;
mod voice;

#[cfg(test)]
pub(crate) use frame::NoFrame;
pub(crate) use list::name_width;
#[cfg(test)]
pub(crate) use project::Spot;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Pixels, Point, ScrollHandle, SharedString,
    Subscription, Task, Window, prelude::*,
};
use gypaete_client::{
    AgentChoice, AgentInfo, Client, ClientEvent, CreateSession, Known, SessionId, SessionInfo,
    Status, Usage, WindowSocket, WorktreeInfo, notices, place_label,
};

use crate::cli::Options;
use crate::computers::{Computer, computer_of};
use crate::drawn::Drawn;
use crate::gaze::Gaze;
use crate::left::{self, Left};
use crate::marble::Surface;
use crate::marks::{Eyes, Wordmark};
use crate::menu::Action;
use crate::pages::Pages;
use crate::panel::Panel;
use crate::places::{self, Place};
use crate::settings::{self, Settings};
use crate::spine::Spines;
use crate::split::Zone;
#[cfg(test)]
use crate::status::Notice;
use crate::status::{self, Mark};
use crate::task_prompt::{RenamePrompt, TaskPrompt, WorktreePrompt};
use crate::terminal_view::{Open, SharedMetrics, TerminalView, ViewEvent, pick_font};
use crate::theme;
use crate::{Failure, describe};

use self::beside::Beside;
#[cfg(test)]
pub(crate) use self::beside::Side;
use self::bones::Bones;
#[cfg(test)]
pub(crate) use self::computers_page::Step as PairingStep;
#[cfg(test)]
pub(crate) use self::computers_page::version_in_words;
pub(crate) use self::connection::{Connection, Connector, DaemonBuild, Reopen};
use self::decisions::Decisions;
pub(crate) use self::dialogs::{Compared, Said};
pub(crate) use self::ending::End;
use self::folds::Folds;
use self::leaks::Looks;
use self::order::Landing;
use self::others::Others;
use self::panes::Dropping;
use self::project::Projects;
use self::questions::Questions;
use self::remains::Remaining;
#[cfg(test)]
pub(crate) use self::remotes::Exchange;
use self::remotes::Remotes;
#[cfg(test)]
pub(crate) use self::review::Face;
use self::review::Reviews;
use self::sheets::Sheets;
use self::tabs::InStrip;
use self::together::Groups;
#[cfg(test)]
pub(crate) use self::together::Picks;

use self::voice::Voice;

pub(crate) const WINDOW_TITLE: &str = "Gypaete";

/// How long the mark of what works takes to go round and rest, and how often
/// it is drawn meanwhile: often enough to be seen moving, and far less than
/// the display could.
const TURN: Duration = Duration::from_millis(1900);
const TURN_STEP: Duration = Duration::from_millis(50);

/// How long the light takes to go round the card of a topic an agent works on:
/// slow, as several of them can be side by side for hours.
const ROUND: Duration = Duration::from_secs(6);

/// How long after it changed how the window is is written for the next one.
const WRITTEN_AFTER: Duration = Duration::from_millis(500);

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
    /// A page is shown in the place of a terminal: the settings, or the
    /// other computers when `others.shown` says so.
    pub(crate) in_settings: bool,
    /// The page of a project, which is shown there too.
    projects: Projects,
    /// The changes of a worktree, which are shown in the place of a
    /// terminal too.
    reviews: Reviews,
    /// What waits for the user, which is shown there as well.
    questions: Questions,
    /// What waits for them in the files of the projects, and what they
    /// answer to it.
    decisions: Decisions,
    /// What agents write for the user to read, which is shown there too.
    sheets: Sheets,
    /// How either shares the window with the terminals.
    beside: Beside,
    /// Which worktrees can be merged at once.
    groups: Groups,
    /// What is left where nobody works any more.
    remaining: Remaining,
    folds: Folds,
    /// What was found that should perhaps not leave this computer.
    looks: Looks,
    /// What is dictated, and the models that write it.
    voice: Voice,
    /// What goes on with the remotes.
    remotes: Remotes,
    /// The places whose main branch is being joined with another one.
    joining: Vec<Place>,
    /// The other computers, and what their daemons tell.
    pub(crate) others: Others,
    /// The place whose tabs are shown.
    pub(crate) place: Place,
    /// The tabs that were looked at, the last one at the end. The last one
    /// of a place is shown when the place is returned to.
    looked_at: Vec<SessionId>,
    /// The pages of each place, which are its tabs: each holds one terminal,
    /// or several that share its room.
    pub(crate) pages: Pages,
    /// The terminal a new one is being started beside, and on which side.
    starting_beside: Option<(SessionId, Zone)>,
    /// How big the page that is shown was drawn, when it holds several
    /// terminals.
    page_room: Rc<Cell<gpui::Size<Pixels>>>,
    /// Where what is being dragged would go on a terminal.
    dropping: Option<Dropping>,
    /// Where it would go in the strip of the tabs, and the page that opens
    /// if it is held there.
    in_strip: Option<InStrip>,
    holding: Option<Task<()>>,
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
    /// What the agents said they are doing.
    doing: doing::Doing,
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
    /// When the user last pressed a key or a button in this window.
    acted: Option<Instant>,
    /// The tab whose terminal was last on the screen.
    last_shown: Option<SessionId>,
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
    /// The computer the user chose to start a proposal on, by its number, as
    /// the name of the project there, where it is not that of its agent.
    chosen_on: HashMap<u64, String>,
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
            projects: Projects::shown_as(
                left.board,
                left.tried.clone(),
                left.talk_away,
                left.talk_share,
            ),
            reviews: Reviews::new(&left),
            questions: Questions::new(left.answers.clone(), cx),
            decisions: Decisions::new(left.replies.clone()),
            sheets: Sheets::new(cx),
            beside: Beside::new(left.side_share),
            groups: Groups::default(),
            remaining: Remaining::default(),
            folds: Folds::default(),
            looks: Looks::default(),
            voice: Voice::default(),
            remotes: Remotes::default(),
            joining: Vec::new(),
            others: Others::default(),
            place: Place::default(),
            looked_at: left.looked_at.clone(),
            pages: left.pages.clone(),
            starting_beside: None,
            page_room: Rc::default(),
            dropping: None,
            in_strip: None,
            holding: None,
            landing: None,
            went_elsewhere: false,
            panel: Panel::kept(cx),
            resizing: false,
            spines: Spines::default(),
            removed: HashSet::new(),
            opened: cx.background_executor().now(),
            doing: doing::Doing::default(),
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
            acted: None,
            last_shown: None,
            failure,
            events_task: None,
            _quit: quit,
            _activation: cx.observe_window_activation(window, |this, window, cx| {
                this.watch_the_microphone(window, cx);
                this.say_what_is_looked_at(window);
                this.see_sheet(window, cx);
                // The user comes back to this window.
                if window.is_window_active() {
                    this.take_shown(cx);
                    this.refresh_on_return(window, cx);
                }
            }),
            socket: Weak::new(),
            left: left.clone(),
            written: left.clone(),
            writing: None,
            unfolded: HashSet::new(),
            accepted: HashSet::new(),
            chosen: HashMap::new(),
            chosen_on: HashMap::new(),
            reasons: HashMap::new(),
            company_seen: HashSet::new(),
            moving: None,
            drawn: Drawn::default(),
            #[cfg(test)]
            notices: Vec::new(),
        };
        workspace.adopt(connection, window, cx);
        workspace.watch_link(window, cx);

        // What was asked for on the command line; failing that what the last
        // window showed; failing that the most recent session; failing that
        // a shell, as a terminal would open.
        let is_there = |asked: &SessionId| workspace.session(asked).is_some();
        let asked = options.session.as_deref().map(SessionId::new);
        // One of another computer is shown once that computer answers.
        let elsewhere = asked
            .clone()
            .filter(|asked| computer_of(asked.as_str()).is_some());
        let asked = asked.filter(is_there);
        let project = (asked.is_none() && left.project).then(|| left.place.repository.clone());
        let project = project.filter(|name| workspace.worktree(&Place::new(name, "")).is_some());
        let home = asked.is_none() && left.home && !workspace.worktrees.is_empty();
        let without_a_tab = asked.is_none()
            && left.session.is_none()
            && !left.place.is_loose()
            && workspace.worktree(&left.place).is_some();
        let asked = asked.or_else(|| left.session.clone().filter(is_there));
        if options.bench_typing.is_some()
            || !options.program.is_empty()
            || workspace.sessions.is_empty() && elsewhere.is_none()
        {
            let create = session_to_create(&options.program);
            workspace.start(create, options.bench_typing, window, cx);
            return workspace;
        }
        if let Some(project) = project {
            workspace.open_project(&project, window, cx);
        } else if let Some(asked) = asked {
            workspace.select(asked, window, cx);
        } else if without_a_tab {
            workspace.select_place(left.place, window, cx);
        } else if let Some(latest) = places::latest(&workspace.sessions) {
            let latest = latest.id.clone();
            workspace.select(latest, window, cx);
        }
        if let Some(elsewhere) = elsewhere {
            workspace.await_session(elsewhere, window, cx);
        }
        // What is under it is what it goes back to.
        if home {
            workspace.open_home(window, cx);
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

    /// What waits in a place since the sessions that proposed it were
    /// closed: in the main working tree of a repository (ADR 0061).
    pub(crate) fn left_proposals(&self, place: &Place) -> &[gypaete_client::Proposal] {
        if !place.worktree.is_empty() {
            return &[];
        }
        self.worktree(place)
            .map_or(&[], |known| known.proposals.as_slice())
    }

    /// What a place is called in a sentence and above its tabs: its
    /// repository, then what the list calls it, and the computer it is on
    /// when it is another one. Nothing for what is in no repository here.
    fn place_label(&self, place: &Place) -> String {
        let repository = crate::computers::bare(&place.repository);
        let label = place_label(repository, &place.worktree, self.worktree(place));
        on_its_computer(label, &place.repository)
    }

    /// The same, for what is said or asked about a whole repository or one
    /// of its worktrees: the main working tree is the repository itself.
    fn heading_of(&self, place: &Place) -> String {
        if place.is_attached() {
            self.place_label(place)
        } else {
            let repository = crate::computers::bare(&place.repository).to_owned();
            on_its_computer(repository, &place.repository)
        }
    }

    /// Keeps the place that is shown the one of the session that is: where
    /// a session is can be learnt after the session itself. Its page is
    /// shown as it is: nothing that shows a terminal changes a page.
    fn follow(&mut self) {
        let Selection::Session(selected) = &self.selection else {
            return;
        };
        let Some(session) = self.sessions.iter().find(|known| known.id == *selected) else {
            return;
        };
        self.place = Place::of(session);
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
        // That of another computer may have no line: this one's stands for it.
        let main = Place::new(&self.place.repository, "");
        let has_a_line = places::places(&self.rows()).contains(&main);
        let main = if has_a_line {
            main
        } else {
            Place::new(self.others.shown_as(&main.repository), "")
        };
        self.place = if self.worktree(&main).is_some() {
            main
        } else {
            Place::default()
        };
        self.leave_the_page_of_what_is_gone();
        // What is being started is still what is shown.
        if !matches!(self.selection, Selection::Starting(..)) {
            self.selection = self.tab_to_show(&self.place);
        }
        true
    }

    /// Whether the marble of what is shown is drawn. Tabs that share the screen
    /// have none, even those that are stopped, and neither has a page.
    #[cfg(test)]
    pub(crate) fn has_its_marble(&self, cx: &App) -> bool {
        self.list_surface.read(cx).is_complete()
            && (self.in_page()
                || self.shown_view().is_some()
                || self.panes().len() > 1
                || self.page_surface.read(cx).is_complete())
    }

    /// Whether the daemon said of each terminal that shares the screen that
    /// it has the size it was last drawn with.
    #[cfg(test)]
    pub(crate) fn panes_have_their_size(&self, cx: &App) -> bool {
        self.panes().iter().all(|session| {
            let shown = self.views.get(&session.id);
            let drawn = shown.and_then(|shown| shown.view.read(cx).layout.as_ref());
            drawn.is_some_and(|drawn| drawn.size == session.size)
        })
    }

    /// Whether something that turns was drawn, and will be again.
    #[cfg(test)]
    pub(crate) fn is_turning(&self) -> bool {
        self.turns.get() && self.turning.is_some()
    }

    // ---------------------------------------------------------- Connection

    /// Takes in what the daemon of a computer says. What another computer
    /// says is named by it first.
    fn handle_event(
        &mut self,
        computer: &Computer,
        event: ClientEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let added = matches!(&event, ClientEvent::SessionAdded(_));
        let here = computer.is_here();
        match event {
            ClientEvent::WorktreesChanged => {
                self.list_worktrees_of(computer.clone(), window, cx);
                self.refresh_review(cx);
            }
            ClientEvent::AgentsChanged => self.list_agents_of(computer.clone(), window, cx),
            ClientEvent::QuestionsChanged => self.list_questions_of(computer.clone(), window, cx),
            ClientEvent::Activity(activity) => {
                self.were_told_what_is_done(computer, activity);
                if self.project_shown().is_some() {
                    cx.notify();
                }
            }
            // The limits of the accounts are those of this computer.
            ClientEvent::UsageChanged if here => self.list_usage(window, cx),
            ClientEvent::UsageChanged => {}
            // Followed by the daemons, and never asked for here.
            ClientEvent::MainsChanged(_) => {}
            ClientEvent::MergedTogether(mut merged) => {
                merged.repository = computer.named(&merged.repository);
                self.were_merged(&merged, cx);
                self.list_worktrees_of(computer.clone(), window, cx);
            }
            ClientEvent::SessionAdded(mut info) | ClientEvent::SessionChanged(mut info) => {
                computer.name_session(&mut info);
                // A session in a worktree the daemon did not list: one that
                // was made with git itself, of which the daemon tells
                // nothing.
                if added && !places::is_listed(&info, &self.worktrees) {
                    self.list_worktrees_of(computer.clone(), window, cx);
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
                // What it did may be committed.
                let comes_back = !info.stopped && before.is_some_and(|before| before.stopped);
                let turned = before.is_some_and(|before| {
                    before.status == Status::Working && info.status != Status::Working
                });
                self.note_who_has_the_answer(&info, window, cx);
                if turned {
                    self.refresh_where_it_worked(&info.repository, window, cx);
                }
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
                self.note_what_the_author_took(&info);
                self.remember(info);
                self.follow();
                self.show_what_a_merge_started(window, cx);
                // One that goes on another way is stopped, then started
                // again, and its view may have gone with the first.
                if (selected && stopped) || comes_back {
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
                let session = computer.session(&session);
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
            ClientEvent::Quitting if !here => {
                // That computer stops everything: its link hangs up next.
            }
            ClientEvent::Quitting => {
                // Everything was asked to stop, and this window is part of
                // it: left open, it would start the next daemon as soon as
                // this one hangs up.
                self.quitting = true;
                cx.quit();
            }
            ClientEvent::Disconnected if !here => self.lost(computer, window, cx),
            ClientEvent::Disconnected => {
                self.client = None;
                self.doing.forget(computer);
                self.prompt = None;
                self.naming = None;
                self.renaming = None;
                self.said = None;
                self.forget_pushes(cx);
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

    /// Goes to the other theme, for the window and for the terminals it
    /// shows.
    pub(crate) fn switch_theme(&mut self, cx: &mut Context<Self>) {
        let theme = theme::switch(cx);
        self.daemons().set_palette(&theme.palette());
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
        self.tidy_pages();
    }

    /// Drops a session that no longer exists, and returns the one to look
    /// at in its place: the terminal that was beside it on its page, or else
    /// the page that followed it in its place, or the one before it. A
    /// place that has no tab left shows none.
    fn forget(&mut self, session: &SessionId) -> Option<SessionId> {
        self.views.remove(session);
        self.looked_at.retain(|tab| tab != session);
        self.read.remove(session);
        // What shared its page stays there: the one that comes after it, or
        // else before it, is looked at next.
        let page: Vec<SessionId> = self
            .pages
            .page_of(session)
            .map(|page| page.tabs().into_iter().cloned().collect())
            .unwrap_or_default();
        let beside_it = page.iter().position(|tab| tab == session).and_then(|at| {
            let before = at.checked_sub(1).and_then(|before| page.get(before));
            page.get(at + 1).or(before).cloned()
        });
        let found = self.pages.find(session);
        let (place, at) = found.map(|(place, at)| (place.clone(), at))?;
        let index = self
            .sessions
            .iter()
            .position(|known| known.id == *session)?;
        self.sessions.remove(index);
        self.tidy_pages();
        // The pages of a place follow each other.
        let pages = self.pages.of(&place);
        let neighbour = pages
            .get(at)
            .or_else(|| pages.get(at.checked_sub(1)?))
            .and_then(|page| self.focus_of(page))
            .cloned();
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
        mut create: CreateSession,
        bench_typing: Option<u32>,
        making: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Where it is to run: in the worktree it names, for the proposal it
        // starts, or else in the place that is shown.
        let computer = match &create.worktree {
            Some(worktree) => self.computer_of(&worktree.repository),
            None if create.proposal != 0 => self.daemons().computer_of_number(create.proposal),
            None => self.computer_of(&self.place.repository),
        };
        let daemons = self.daemons();
        if daemons.client(&computer).is_err() {
            return;
        }
        create.conversation = settings::current(cx).conversations
            && self
                .agents_on(computer.name())
                .iter()
                .any(|agent| agent.converses && agent.program == create.program);
        self.leave_pages();
        // A worktree that is being made has no changes to be beside.
        if making.is_some() {
            self.leave_side();
        } else {
            self.make_way();
        }
        // What is started has a page of its own, unless it is asked for
        // beside a terminal after this.
        self.starting_beside = None;
        let drawn = (self.metrics.clone(), self.drawn.clone());
        let view = cx.new(|cx| {
            TerminalView::new(
                daemons,
                Open::Create(Box::new(create), computer),
                bench_typing,
                drawn,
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
                // What a reviewer found is in the question itself.
                status::mark(session) == Mark::Over
                    && !session.is_reviewer()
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
        if !window.is_window_active() {
            return;
        }
        if self.is_covered() {
            let talked_to = self.talked_to().and_then(|id| self.session(id));
            let over = talked_to.filter(|session| status::mark(session) == Mark::Over);
            let read = over.map(|session| (session.id.clone(), session.status_unix_ms));
            self.read.extend(read);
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

    /// Folds the list to the marks of its places, or unfolds it.
    pub(crate) fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.panel.toggle();
        self.panel.keep(cx);
        cx.notify();
    }

    /// How far something is that starts again every `round`, from 0 to 1.
    fn part_of(&self, round: Duration, cx: &App) -> f32 {
        let since = cx.background_executor().now().duration_since(self.opened);
        let turns = since.as_secs_f64() / round.as_secs_f64();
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

    /// What the daemon said of a session, if it is still there.
    fn session(&self, session: &SessionId) -> Option<&SessionInfo> {
        self.sessions.iter().find(|known| known.id == *session)
    }

    fn on_view_event(
        &mut self,
        view: &Entity<TerminalView>,
        event: &ViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.main_agent_began(view, event, window, cx) {
            return;
        }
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
                self.note_who_has_the_answer(info, window, cx);
                // Unless the user has moved on to something else meanwhile.
                let starting = std::mem::replace(&mut self.selection, Selection::Nothing);
                self.selection = match starting {
                    Selection::Starting(shown, _) if shown.view == *view => {
                        self.views.insert(info.id.clone(), shown);
                        // It was asked for beside a terminal: it is on its page.
                        if let Some((beside, zone)) = self.starting_beside.take() {
                            self.pages.put_tab(&info.id, &beside, zone);
                        }
                        Selection::Session(info.id.clone())
                    }
                    other => other,
                };
                self.show_selection(window, cx);
            }
            ViewEvent::Started(info) => {
                self.was_switched();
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
                let computer = self.computer_of(&self.place.repository);
                self.list_worktrees_of(computer, window, cx);
            }
            ViewEvent::NotSwitched(reason) => {
                self.was_switched();
                let refusal = Said::Refusal {
                    what: "The session goes on as it was".to_owned(),
                    why: reason.clone(),
                };
                self.say(refusal, window, cx);
            }
            ViewEvent::LeftInTerminal => {
                self.was_switched();
                // The page of its project shows no terminal: what is typed
                // is for the page then.
                self.show_selection(window, cx);
            }
            ViewEvent::TopicsTouched(at) => self.topics_were_touched(*at, window, cx),
            ViewEvent::ShowChanges => {
                // From the page of its project, they are beside its tab.
                if let Some(session) = self.talked_to().cloned() {
                    self.select(session, window, cx);
                }
                let place = self.place.clone();
                self.open_review(&place, window, cx);
            }
            ViewEvent::Dictate(text) => self.dictate(Some(text.clone()), None, window, cx),
            ViewEvent::Corrected { heard, sent } => {
                let session = view.read(cx).session();
                let session = session.and_then(|session| self.session(session));
                let directory = session.map(|session| session.cwd.clone());
                self.learn_from(heard, sent, directory, cx);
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
            self.left.project = self.project_beneath().is_some();
            self.left.home = self.home_open();
        }
        self.left.board = self.projects.board;
        // The sessions of a daemon that is away are still there.
        if self.client.is_some() {
            let sessions = &self.sessions;
            let is_there = |id: &SessionId| sessions.iter().any(|known| known.id == *id);
            self.left.looked_at = self.looked_at.clone();
            self.left.looked_at.retain(is_there);
            self.left.read = self.read.clone();
            self.left.read.retain(|id, _| is_there(id));
        }
        self.left.pages = self.pages.clone();
        self.left.reviewed = self.reviews.reviewed.clone();
        self.left.comments = self.reviews.comments.clone();
        self.left.in_words = self.reviews.in_words.clone();
        self.left.waved = self.reviews.waved.clone();
        self.left.answers = self.questions.drafts();
        self.left.replies = self.decisions.replies();
        self.left.tried = self.projects.tries.tried.clone();
        self.left.side_share = self.beside.share;
        self.left.talk_away = self.projects.conversation.away;
        self.left.talk_share = self.projects.conversation.share;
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

/// What is said of something of another computer says which: `label` with
/// "on desktop" after it, or alone for what is of this computer.
fn on_its_computer(label: String, name: &str) -> String {
    match (crate::computers::computer_of(name), label.is_empty()) {
        (None, _) => label,
        (Some(computer), true) => format!("Terminals on {computer}"),
        (Some(computer), false) => format!("{label} on {computer}"),
    }
}
