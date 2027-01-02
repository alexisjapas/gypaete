//! Which place is shown, and which of its tabs: choosing them, going from
//! one to the next, and opening and closing tabs.

use std::time::{Duration, Instant};

use gpui::{App, Context, Focusable as _, Window, prelude::*};
use gypaete_client::{AgentInfo, CreateSession, SessionId, SessionInfo};

use super::look::ALL_PROJECTS;
use super::{Said, Selection, Shown, WINDOW_TITLE, Workspace, session_to_create};
use crate::menu::{Action, Runs};
use crate::places::{self, Place};
use crate::split::Zone;
use crate::terminal_view::{Open, TerminalView};
use crate::{describe, status};

/// How long after the last key or button the user still counts as being
/// there: the time it takes to close a tab, or to merge, and not that of
/// going to another room.
const PRESENCE: Duration = Duration::from_secs(20);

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

impl Workspace {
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
        self.open_tab_asking(place, runs, "", window, cx);
    }

    /// The same, for an agent that is asked something as it starts; nothing
    /// for an empty request.
    pub(super) fn open_tab_asking(
        &mut self,
        place: &Place,
        runs: &Runs,
        request: &str,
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
            ..session_to_create(&runs.asking(request))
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
        self.leave_pages();
        self.others.awaited = None;
        self.make_way();
        self.selection = Selection::Session(session);
        self.show_selection(window, cx);
        self.take_shown(cx);
    }

    /// Takes a terminal off the page it shares, to a page of its own just
    /// after it, which is shown. The others share its room.
    pub(crate) fn put_apart(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, at)) = self.pages.find(&session) {
            self.pages.put_apart(&session, at + 1);
        }
        self.select(session, window, cx);
    }

    /// Closes a page with all of its terminals, and asks first when a
    /// program still runs there: closing ends it.
    pub(super) fn ask_to_close_page(
        &mut self,
        session: &SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.page_of(session) else {
            return;
        };
        let tabs: Vec<SessionId> = page.tabs().into_iter().cloned().collect();
        let runs = self
            .sessions_of_page(page)
            .iter()
            .any(|tab| tab.exit.is_none());
        if runs {
            self.say(Said::ClosingPage(tabs), window, cx);
        } else {
            for tab in &tabs {
                self.close(tab, cx);
            }
        }
    }

    /// Opens a terminal on the page that is shown, on a side of the one
    /// that has the keys, in the same working tree.
    pub(super) fn open_beside(&mut self, zone: Zone, window: &mut Window, cx: &mut Context<Self>) {
        let Some(beside) = self.selected().cloned() else {
            return;
        };
        if self.is_covered() || self.keys_are_for_side() {
            return;
        }
        let place = self.place.clone();
        self.open_tab(&place, &Runs::Terminal, window, cx);
        if matches!(self.selection, Selection::Starting(..)) {
            self.starting_beside = Some((beside, zone));
            cx.notify();
        }
    }

    /// Gives the keys to the terminal next to the one that has them, on
    /// its page, towards `zone`. Returns whether there was one.
    pub(super) fn select_towards(
        &mut self,
        zone: Zone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(selected) = self.selected() else {
            return false;
        };
        let next = self
            .pages
            .page_of(selected)
            .and_then(|page| page.neighbour(selected, zone));
        match next.cloned() {
            Some(next) => {
                self.select(next, window, cx);
                true
            }
            None => false,
        }
    }

    /// Shows a place whose line was clicked: where it came to its end, what
    /// is to be read of it first. This is when it matters that its
    /// directory is still where it was, which nothing else tells: the
    /// daemon is asked again.
    pub(crate) fn visit(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let computer = self.computer_of(&place.repository);
        match self.to_read(&place) {
            Some(session) => self.select(session, window, cx),
            None => self.select_place(place, window, cx),
        }
        self.list_worktrees_of(computer, window, cx);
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
        self.leave_pages();
        self.others.awaited = None;
        self.selection = self.tab_to_show(&place);
        self.place = place;
        self.show_selection(window, cx);
        self.take_shown(cx);
    }

    /// What to show of a place: the tab that was last looked at there, or
    /// else the one started last, or nothing where there is no tab.
    pub(super) fn tab_to_show(&self, place: &Place) -> Selection {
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
        let Some(session) = self.stopped_shown(cx) else {
            return;
        };
        if !self.answers(session.as_str()) {
            self.reach_again(session.as_str(), window, cx);
            return;
        }
        let open = Open::Start(session.clone());
        self.show_in_a_new_view(session, open, window, cx);
    }

    /// Whether the agent of a session can go on without its terminal, and
    /// with it: what its computer says of it. The one that reviews the work
    /// of another has its terminal.
    pub(super) fn converses(&self, session: &SessionInfo) -> bool {
        let agents = self.agents_of(&session.repository);
        let can = |agent: &AgentInfo| agent.name == session.agent && agent.converses;
        !session.is_reviewer() && agents.iter().any(can)
    }

    /// What its menu offers of it, when it can.
    pub(super) fn to_switch(&self, session: &SessionInfo) -> Option<Action> {
        let can = session.exit.is_none() && !session.stopped && self.converses(session);
        can.then(|| Action::Switch {
            session: session.id.clone(),
            conversation: !session.conversation,
        })
    }

    /// Has the agent of a session go on in its terminal, or without it. Its
    /// program ends, and is started again with the same conversation.
    pub(crate) fn switch_session(
        &mut self,
        session: &SessionId,
        conversation: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.answers(session.as_str()) {
            return;
        }
        let open = Open::Switch {
            session: session.clone(),
            conversation,
            trusted: false,
        };
        self.select(session.clone(), window, cx);
        self.show_in_a_new_view(session.clone(), open, window, cx);
    }

    /// Shows a session in a view that is not attached to it yet.
    pub(super) fn show_in_a_new_view(
        &mut self,
        session: SessionId,
        open: Open,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.new_view(open, window, cx);
        self.views.insert(session, shown);
        self.show_selection(window, cx);
    }

    /// What to show when what was shown is gone: the most recent session.
    pub(super) fn latest(&self) -> Selection {
        match places::latest(&self.sessions) {
            Some(latest) => Selection::Session(latest.id.clone()),
            None => Selection::Nothing,
        }
    }

    /// What to show in the place that is shown when what was shown there
    /// is gone: its most recent tab.
    pub(super) fn latest_here(&self) -> Selection {
        match places::latest_in(&self.sessions, &self.place) {
            Some(latest) => Selection::Session(latest.id.clone()),
            None => Selection::Nothing,
        }
    }

    /// Moves to the page `step` tabs further in the place that is shown,
    /// around its ends: to the terminal that has the keys there. The
    /// terminals of one page are gone through with the arrows.
    pub(super) fn select_neighbour(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pages = self.pages.of(&self.place);
        let current = self
            .selected()
            .and_then(|selected| pages.iter().position(|page| page.holds(selected)));
        let Some(next) = neighbour(pages.len(), current, step) else {
            return;
        };
        let Some(session) = self.focus_of(&pages[next]).cloned() else {
            return;
        };
        self.select(session, window, cx);
    }

    /// Moves to the place `step` lines further in the list, around its
    /// ends.
    pub(super) fn select_neighbour_place(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let places = places::places(&self.rows_shown());
        let current = places.iter().position(|place| *place == self.place);
        if let Some(next) = neighbour(places.len(), current, step) {
            self.select_place(places[next].clone(), window, cx);
        }
    }

    /// Closes a session whose program has ended, and asks first for one
    /// whose program still runs: closing ends it.
    pub(super) fn ask_to_close(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.session(&session).map(|known| known.exit.is_some()) {
            Some(true) => self.close(&session, cx),
            Some(false) => self.say(Said::Closing(session), window, cx),
            None => {}
        }
    }

    /// Ends a session. It leaves the list when the daemon says it is gone.
    pub(super) fn close(&mut self, session: &SessionId, cx: &mut Context<Self>) {
        let daemons = self.daemons();
        let session = session.clone();
        cx.background_spawn(async move {
            if let Err(error) = daemons.close_session(&session) {
                log::warn!("cannot close session {session}: {}", describe(&error));
            }
        })
        .detach();
    }

    pub(super) fn close_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    /// The terminals on the screen: that of the tab that is selected, and
    /// those that share its page.
    fn on_screen(&self) -> Vec<SessionId> {
        let mut on_screen: Vec<SessionId> = self.selected().into_iter().cloned().collect();
        on_screen.extend(self.panes().into_iter().map(|pane| pane.id.clone()));
        on_screen
    }

    /// The user acts in this window: the terminals it shows have the size of
    /// this window from here on, if they had that of another (ADR 0068).
    pub(super) fn take_shown(&self, cx: &mut Context<Self>) {
        if self.is_covered() {
            return;
        }
        for session in self.on_screen() {
            if let Some(shown) = self.views.get(&session) {
                shown.view.update(cx, |view, cx| {
                    if view.take() {
                        cx.notify();
                    }
                });
            }
        }
    }

    /// The user pressed a key or a button in this window.
    pub(super) fn note_an_act(&mut self) {
        self.acted = Some(Instant::now());
    }

    /// The user went to another room long ago.
    #[cfg(test)]
    pub(crate) fn forget_acts(&mut self) {
        self.acted = None;
    }

    /// Whether it is in this window that the user is, rather than at another
    /// computer: one that is left open there goes on showing sessions.
    fn has_its_user(&self, window: &Window) -> bool {
        window.is_window_active() && self.acted.is_some_and(|at| at.elapsed() < PRESENCE)
    }

    /// Makes the window show what is selected: its view, created if this is
    /// the first look at the session, with the focus and the title.
    pub(super) fn show_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_about_pushes(cx);
        self.follow();
        for session in self.on_screen() {
            self.attach(session, window, cx);
        }
        self.attend(window, cx);
        // Another terminal comes on the screen, since the one before it is
        // gone or what was over it was closed: it is taken if that comes
        // from the user, and not from what they do at another computer.
        let shown = self.selected().filter(|_| !self.is_covered()).cloned();
        if self.last_shown != shown {
            self.last_shown = shown;
            if self.has_its_user(window) {
                self.take_shown(cx);
            }
        }
        // What is typed goes to what is shown, unless the window is asking
        // something: the answer has the keys until it is given.
        if self.keep_what_is_told(window, cx) {
            return;
        }
        let shown = || {
            if self.in_page() {
                return self.focus_on_page(cx);
            }
            let terminal = || Some(self.shown_view()?.focus_handle(cx));
            self.focus_of_side(cx).or_else(terminal)
        };
        let focus = (!self.is_asking())
            .then(shown)
            .flatten()
            .unwrap_or_else(|| self.focus_handle.clone());
        window.focus(&focus, cx);
        self.show_title(window);
        cx.notify();
    }

    /// Whether the window asks something, or has a menu open: what is typed is
    /// for that.
    pub(super) fn is_asking(&self) -> bool {
        self.prompt.is_some()
            || self.naming.is_some()
            || self.renaming.is_some()
            || (self.said.is_some() && !self.leaves_the_keys())
            || self.menu.is_some()
    }

    /// Opens the view of a session that runs, if it has none yet.
    pub(super) fn attach(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What a computer that does not answer has is shown as it was last
        // known, without its terminal. A stopped session has none to attach
        // to: it is shown as stopped until it is started again.
        if !self.answers(session.as_str())
            || self.views.contains_key(&session)
            || self.session(&session).is_some_and(|known| known.stopped)
        {
            return;
        }
        let shown = self.new_view(Open::Attach(session.clone()), window, cx);
        self.views.insert(session, shown);
    }

    /// A view that the window listens to.
    pub(super) fn new_view(
        &self,
        open: Open,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Shown {
        let (daemons, drawn) = (self.daemons(), (self.metrics.clone(), self.drawn.clone()));
        let view = cx.new(|cx| TerminalView::new(daemons, open, None, drawn, window, cx));
        let subscription = cx.subscribe_in(&view, window, Self::on_view_event);
        Shown {
            view,
            _subscription: subscription,
        }
    }

    pub(super) fn show_title(&self, window: &mut Window) {
        if self.home_open() {
            window.set_window_title(&format!("{ALL_PROJECTS} — {WINDOW_TITLE}"));
            return;
        }
        if let Some(project) = self.project_open() {
            let project = self.heading_of(&Place::new(project, ""));
            window.set_window_title(&format!("{project} — {WINDOW_TITLE}"));
            return;
        }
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
}
