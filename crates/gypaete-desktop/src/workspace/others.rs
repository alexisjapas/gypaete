//! The other computers (ADR 0050, ADR 0052): what the link says of them,
//! one connection to the daemon of each, and what each tells, named by it.
//!
//! The link says which computers are paired, whether this one is open to
//! them, and which are connected. The window connects to the daemon of
//! each through the link, when it opens and then on an event: when the link
//! hears the computer on the local network, when the computer connects to
//! this one, and when the user clicks on something of a computer that does
//! not answer. Nothing is tried again on a timer.
//!
//! What a computer that no longer answers told is kept, and shown grayed,
//! as it was last known.

use std::collections::HashMap;

use gpui::{AppContext as _, Context, Task, Window};
use gypaete_client::software::Release;
use gypaete_client::{
    AgentInfo, Client, ClientError, ClientEvent, ComputerStatus, LinkStatus, Listing,
    PairedComputer, QuestionList, RepositoryInfo, SessionId, SessionInfo, WorktreeInfo, ask_link,
    link_is_running, link_program, reach_computer, start_link, watch_link,
};

use super::Workspace;
use super::connection::SOFTWARE;
use crate::computers::{Computer, Daemons, bare, computer_of};
use crate::{describe, places, theme};

/// A paired computer, as far as the window knows it.
pub(crate) struct Other {
    pub(crate) computer: Computer,
    /// `None` while it is not connected.
    client: Option<Client>,
    /// What the link last said of it.
    pub(crate) status: ComputerStatus,
    connecting: bool,
    /// The link lost it since the window began to connect: a client the
    /// window has of it is about to say so.
    dropped: bool,
    /// The link connected to it since then, as the window's own dial does.
    dialed: bool,
    /// The link said that it can be reached while the window was trying, or
    /// still had that client: it is tried once more when that fails.
    again: bool,
    /// Its daemon answered since the window opened: what it told is shown,
    /// grayed while it does not answer.
    pub(crate) reached: bool,
    /// Why it could not be reached, or was lost, the last time.
    pub(crate) trouble: Option<String>,
    /// What its daemon listed, named by it.
    pub(crate) repositories: Vec<RepositoryInfo>,
    pub(crate) agents: Vec<AgentInfo>,
    pub(crate) questions: QuestionList,
    listing: Listing,
    listing_questions: Listing,
    listing_agents: Listing,
    events: Option<Task<()>>,
    /// How its daemon named itself when it last answered.
    pub(crate) software: Option<String>,
    /// Its daemon did not tell its worktrees the last time it answered: when
    /// the connection is lost with that, the two most likely do not
    /// understand each other.
    unlisted: bool,
}

impl Other {
    fn new(computer: Computer, status: ComputerStatus) -> Self {
        Self {
            computer,
            client: None,
            status,
            connecting: false,
            dropped: false,
            dialed: false,
            again: false,
            reached: false,
            trouble: None,
            repositories: Vec::new(),
            agents: Vec::new(),
            questions: QuestionList::default(),
            listing: Listing::default(),
            listing_questions: Listing::default(),
            listing_agents: Listing::default(),
            events: None,
            software: None,
            unlisted: false,
        }
    }

    /// Whether it hung up when it was asked what it has, rather than not
    /// being there.
    pub(crate) fn hung_up(&self) -> bool {
        self.unlisted && !self.answers()
    }

    /// The version of Gypaete its daemon had when it last answered.
    pub(crate) fn release(&self) -> Option<Release> {
        Release::of(self.software.as_deref()?)
    }

    /// Whether its daemon told which repositories it has.
    pub(crate) fn told_its_projects(&self) -> bool {
        !self.unlisted
    }

    /// Whether its daemon can be asked now.
    pub(crate) fn answers(&self) -> bool {
        self.client.is_some()
    }
}

/// Whether the link has a connection to a computer that did not refuse it
/// the last time: it says so until that computer answers.
fn lets_in(status: &ComputerStatus) -> bool {
    status.is_connected() && status.refused.is_none()
}

/// What the window knows of the other computers.
#[derive(Default)]
pub(crate) struct Others {
    /// What the link last said of itself; `None` while no link runs.
    pub(crate) link: Option<LinkStatus>,
    /// The paired computers, in the order of their list.
    pub(crate) computers: Vec<Other>,
    /// The repositories of other computers that are those of this one,
    /// from the name the window gives them to the one this computer gives.
    pub(crate) same: HashMap<String, String>,
    /// What this computer lists of its repositories.
    pub(crate) here: Vec<RepositoryInfo>,
    /// What follows what the link says.
    watching: Option<Task<()>>,
    /// Which build the link of this window is, to tell from the one that
    /// runs (ADR 0062).
    pub(crate) link_build: Option<String>,
    /// The page of the computers is the one in the place of the terminal,
    /// when a page is.
    pub(crate) shown: bool,
    /// The pairing asked for in this window, or by another computer.
    pub(crate) pairing: Option<super::computers_page::PairingShown>,
    /// What has the others see this computer while the page is shown.
    pub(super) seen: Option<super::computers_page::Seen>,
    /// The session of a computer that does not answer yet, which the user
    /// asked to see: it is shown once it is there, unless they go elsewhere
    /// before.
    pub(super) awaited: Option<SessionId>,
}

impl Others {
    pub(crate) fn of(&self, name: &str) -> Option<&Other> {
        self.computers
            .iter()
            .find(|other| other.computer.name() == Some(name))
    }

    fn of_mut(&mut self, name: &str) -> Option<&mut Other> {
        self.computers
            .iter_mut()
            .find(|other| other.computer.name() == Some(name))
    }

    /// Where a computer comes in the list: this one first, then the others
    /// in the order of theirs. One that is not paired any more comes last.
    pub(crate) fn rank(&self, name: Option<&str>) -> usize {
        let Some(name) = name else {
            return 0;
        };
        let at = self
            .computers
            .iter()
            .position(|other| other.computer.name() == Some(name));
        at.map_or(usize::MAX, |at| at + 1)
    }

    /// Whether what the window calls `name` is of a computer that does not
    /// answer now.
    pub(crate) fn is_away(&self, name: &str) -> bool {
        computer_of(name).is_some_and(|computer| !self.of(computer).is_some_and(Other::answers))
    }

    /// The repository under which the window shows one: the one of this
    /// computer that has the same first commit, or itself.
    pub(crate) fn shown_as<'a>(&'a self, repository: &'a str) -> &'a str {
        self.same.get(repository).map_or(repository, String::as_str)
    }
}

/// The repositories of other computers that are those of this one (ADR
/// 0052): those that have a first commit in common. When several could be,
/// as a fork and its origin, each goes with the one of the same name, and
/// what is left with the first that is left.
pub(crate) fn same_repositories(
    here: &[RepositoryInfo],
    others: &[RepositoryInfo],
) -> HashMap<String, String> {
    let shares = |one: &RepositoryInfo, other: &RepositoryInfo| {
        one.first_commits
            .iter()
            .any(|commit| other.first_commits.contains(commit))
    };
    let mut same = HashMap::new();
    // One of this computer goes with one repository of each other computer.
    let mut taken: Vec<(Option<&str>, &str)> = Vec::new();
    for by_name in [true, false] {
        for other in others {
            if same.contains_key(&other.name) {
                continue;
            }
            let computer = computer_of(&other.name);
            let found = here.iter().find(|mine| {
                shares(mine, other)
                    && (!by_name || mine.name == bare(&other.name))
                    && !taken.contains(&(computer, mine.name.as_str()))
            });
            if let Some(mine) = found {
                taken.push((computer, &mine.name));
                same.insert(other.name.clone(), mine.name.clone());
            }
        }
    }
    same
}

/// A computer that answered, with what it told first.
pub(super) struct Reached {
    computer: Computer,
    client: Client,
    events: async_channel::Receiver<ClientEvent>,
    sessions: Vec<SessionInfo>,
    /// Its worktrees and its repositories, unless it did not tell them.
    listed: Option<(Vec<WorktreeInfo>, Vec<RepositoryInfo>)>,
    questions: QuestionList,
    agents: Vec<AgentInfo>,
}

/// Connects to the daemon of another computer through the link, and asks
/// what it has. This waits for the computer: not on the UI thread.
fn reach(connector: &super::Connector, computer: Computer) -> Result<Reached, ClientError> {
    let (sender, events) = async_channel::unbounded();
    let on_event = move |event| {
        // Fails only when the window is gone.
        let _ = sender.try_send(event);
    };
    let (client, sessions) = reach_computer(
        &connector.runtime_dir,
        &computer,
        &SOFTWARE,
        false,
        on_event,
    )?;
    let daemons = Daemons::new(None, vec![(computer.clone(), Some(client.clone()))]);
    let listed = daemons.list(&computer).map_err(|error| {
        let name = computer.name().unwrap_or_default();
        log::warn!("{name} did not tell its worktrees: {}", describe(&error));
    });
    let questions = daemons.list_questions(&computer).unwrap_or_default();
    let agents = daemons.list_agents(&computer, "").unwrap_or_default();
    Ok(Reached {
        computer,
        client,
        events,
        sessions,
        listed: listed.ok(),
        questions,
        agents,
    })
}

impl Workspace {
    /// The daemons of every computer, as they are connected now.
    pub(crate) fn daemons(&self) -> Daemons {
        let others = self.others.computers.iter();
        Daemons::new(
            self.client.clone(),
            others
                .map(|other| (other.computer.clone(), other.client.clone()))
                .collect(),
        )
    }

    /// The computer a name of the window is of.
    pub(crate) fn computer_of(&self, name: &str) -> Computer {
        match computer_of(name) {
            None => Computer::here(),
            Some(name) => self
                .others
                .of(name)
                .map(|other| other.computer.clone())
                .unwrap_or_else(|| self.daemons().computer(Some(name))),
        }
    }

    /// Whether the daemon of the computer of a name can be asked now.
    pub(crate) fn answers(&self, name: &str) -> bool {
        match computer_of(name) {
            None => self.client.is_some(),
            Some(_) => !self.others.is_away(name),
        }
    }

    /// Follows what the link says, from when the window opens. A window
    /// that is not a trial starts the link when a computer is paired and
    /// none runs, as it starts the icon.
    pub(super) fn watch_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.others.link_build = gypaete_client::build_of(&link_program());
        let directory = self.connector.runtime_dir.clone();
        if self.connector.starts_daemon
            && gypaete_client::data_dir_from_env()
                .join("computers.json")
                .exists()
        {
            let directory = directory.clone();
            cx.background_spawn(async move {
                if !link_is_running(&directory)
                    && let Err(error) = start_link(&link_program(), &directory)
                {
                    log::warn!("the link was not started: {}", describe(&error));
                }
            })
            .detach();
        }
        let (sender, told) = async_channel::unbounded();
        if let Err(error) = watch_link(&directory, move |status| {
            let _ = sender.try_send(status);
        }) {
            log::warn!("what the link says is not followed: {error}");
            return;
        }
        self.others.watching = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(status) = told.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.link_said(status, window, cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// Takes in what the link says: the computers that are paired, and
    /// whether to try one again.
    fn link_said(
        &mut self,
        status: Option<LinkStatus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(status) = status else {
            // Its connections hang up as it stops: each says so.
            self.others.link = None;
            if let Some(seen) = &mut self.others.seen {
                seen.is_over();
            }
            cx.notify();
            return;
        };
        let mut computers = Vec::new();
        let mut to_reach = Vec::new();
        for paired in status.paired_since(self.others.link.as_ref()) {
            let PairedComputer {
                computer,
                status: told,
                worth_trying,
            } = paired;
            let mut known = self.others.computers.iter();
            let other = match known.position(|other| other.computer == computer) {
                Some(at) => {
                    let mut other = self.others.computers.remove(at);
                    // What tells that it can be reached now. The window's own
                    // dial connects for an instant to a computer that refuses
                    // it: that is no news of it.
                    let is_own = other.connecting && !other.dropped;
                    let connects = lets_in(&told) && !lets_in(&other.status);
                    other.dialed |= connects && is_own;
                    let comes = worth_trying || connects && !is_own;
                    other.dropped |= other.status.is_connected() && !told.is_connected();
                    if other.answers() {
                        other.again |= comes && other.dropped;
                    } else if other.connecting {
                        other.again |= comes;
                    } else if comes {
                        to_reach.push(computer);
                    }
                    other.status = told;
                    other
                }
                None => {
                    to_reach.push(computer.clone());
                    Other::new(computer, told)
                }
            };
            computers.push(other);
        }
        // Those that were forgotten, or are named otherwise, go with what
        // they told.
        let gone: Vec<Other> = std::mem::replace(&mut self.others.computers, computers);
        self.others.link = Some(status);
        // Asked of the link that runs now, as the window is drawn.
        self.others.seen.take_if(|seen| seen.over);
        for other in gone {
            self.forget_computer(&other.computer, window, cx);
        }
        for computer in to_reach {
            self.reach(computer, window, cx);
        }
        cx.notify();
    }

    /// Connects to the daemon of another computer, away from the UI thread,
    /// unless it is connected or being connected to.
    pub(super) fn reach(
        &mut self,
        computer: Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = computer.name().map(str::to_owned) else {
            return;
        };
        // Not tried: the link would refuse at once (ADR 0062).
        let link = self.others.link.as_ref();
        let not_tried = link.and_then(|link| link.why_not_tried(&name));
        let Some(other) = self.others.of_mut(&name) else {
            return;
        };
        if other.answers() || other.connecting {
            return;
        }
        if let Some(why) = not_tried {
            other.trouble = Some(why.to_owned());
            cx.notify();
            return;
        }
        other.connecting = true;
        other.again = false;
        other.dropped = false;
        other.dialed = false;
        let connector = self.connector.clone();
        let reaching = cx.background_spawn(async move { reach(&connector, computer) });
        cx.spawn_in(window, async move |this, cx| {
            let reached = reaching.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(other) = this.others.of_mut(&name) else {
                    return;
                };
                other.connecting = false;
                let again = std::mem::take(&mut other.again);
                match reached {
                    Ok(reached) if reached.computer == other.computer => {
                        this.adopt_other(reached, window, cx);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        other.trouble = Some(describe(&error));
                        let dialed = std::mem::take(&mut other.dialed);
                        let computer = other.computer.clone();
                        if again {
                            this.reach(computer, window, cx);
                        } else if dialed {
                            this.reach_if_let_in(computer, window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Tries once more to reach a computer the link connected to while the
    /// window failed to: the connection may have been replaced under it, and
    /// not refused. The link knows by now which it was.
    fn reach_if_let_in(&mut self, computer: Computer, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.connector.runtime_dir.clone();
        let asked = cx.background_spawn(async move {
            let status = ask_link(&directory, serde_json::json!({"ask": "status"})).ok()??;
            LinkStatus::from_json(&status)
        });
        cx.spawn_in(window, async move |this, cx| {
            let is_let_in = asked.await.is_some_and(|link| {
                let mut computers = link.computers.iter();
                computers.any(|it| Some(it.name.as_str()) == computer.name() && lets_in(it))
            });
            if is_let_in {
                let _ = this.update_in(cx, |this, window, cx| this.reach(computer, window, cx));
            }
        })
        .detach();
    }

    /// Tries again to reach the computer of a name of the window, if it does
    /// not answer: the user clicked on something of it.
    pub(crate) fn reach_again(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.others.is_away(name) {
            let computer = self.computer_of(name);
            self.reach(computer, window, cx);
        }
    }

    /// The user asked to see a session of another computer, from the icon:
    /// when it is not known yet, its computer is tried, and it is shown once
    /// that one answers.
    pub(super) fn await_session(
        &mut self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if computer_of(session.as_str()).is_none() || self.session(&session).is_some() {
            return;
        }
        self.reach_again(session.as_str(), window, cx);
        self.others.awaited = Some(session);
    }

    /// Takes in what a computer that answered has.
    fn adopt_other(&mut self, reached: Reached, window: &mut Window, cx: &mut Context<Self>) {
        let Reached {
            computer,
            client,
            events,
            sessions,
            listed,
            questions,
            agents,
        } = reached;
        let Some(name) = computer.name().map(str::to_owned) else {
            return;
        };
        client.set_palette(theme::current(cx).palette());
        if let Some(other) = self.others.of_mut(&name) {
            other.software = Some(client.daemon().to_owned());
            other.client = Some(client);
            other.dropped = false;
            other.reached = true;
            other.trouble = None;
            other.unlisted = listed.is_none();
            other.agents = agents;
            other.questions = questions;
        }
        let is_there = |id: &str| sessions.iter().any(|known| known.id.as_str() == id);
        // Those that ended while it did not answer are gone.
        let gone: Vec<_> = self
            .sessions
            .iter()
            .filter(|known| computer_of(known.id.as_str()) == Some(&name))
            .filter(|known| !is_there(known.id.as_str()))
            .map(|known| known.id.clone())
            .collect();
        for session in gone {
            self.forget(&session);
        }
        self.sessions
            .retain(|known| computer_of(known.id.as_str()) != Some(&name));
        self.sessions.extend(sessions);
        // Each has its tab from here on, whether anything happens in it or not.
        places::arrange(&mut self.sessions, &self.worktrees);
        self.tidy_pages();
        // What it listed before is still the best that is known, when it does
        // not tell.
        if let Some((worktrees, repositories)) = listed {
            self.take_worktrees(&computer, worktrees, repositories, window, cx);
        }
        self.refresh_home_of(computer.name(), window, cx);
        self.read_decisions_on(computer.name(), window, cx);
        self.reconnect_views(&computer, window, cx);
        self.gather_questions(window, cx);
        let awaited = &mut self.others.awaited;
        if let Some(session) =
            awaited.take_if(|awaited| computer_of(awaited.as_str()) == Some(&name))
        {
            self.select(session.clone(), window, cx);
            self.open_question_of(&session, window, cx);
        }
        let other = self.others.of_mut(&name);
        if let Some(other) = other {
            other.events = Some(cx.spawn_in(window, async move |this, cx| {
                while let Ok(event) = events.recv().await {
                    let alive = this.update_in(cx, |this, window, cx| {
                        this.handle_event(&computer, event, window, cx);
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Has the views of the sessions of a computer follow them through its
    /// new connection.
    pub(super) fn reconnect_views(
        &mut self,
        computer: &Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        for (session, shown) in &self.views {
            if computer_of(session.as_str()) == computer.name() {
                let daemons = daemons.clone();
                shown
                    .view
                    .update(cx, |view, cx| view.reconnect(daemons, window, cx));
            }
        }
    }

    /// The connection to another computer was lost. What it told stays, as
    /// it was last known, until it answers again.
    pub(super) fn lost(
        &mut self,
        computer: &Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.doing.forget(computer);
        let mut again = false;
        if let Some(other) = computer.name().and_then(|name| self.others.of_mut(name)) {
            again = std::mem::take(&mut other.again);
            other.client = None;
            other.events = None;
            other.listing = Listing::default();
            other.listing_questions = Listing::default();
            other.listing_agents = Listing::default();
            let name = computer.name().unwrap_or_default();
            other.trouble = Some(if other.hung_up() {
                format!("{name} hung up when it was asked what it has")
            } else {
                format!("{name} does not answer")
            });
        }
        if again {
            self.reach(computer.clone(), window, cx);
        }
        cx.notify();
    }

    /// A computer that is no longer paired: nothing of it is shown.
    fn forget_computer(
        &mut self,
        computer: &Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = computer.name() else {
            return;
        };
        let of_it = |id: &str| computer_of(id) == Some(name);
        let sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|known| of_it(known.id.as_str()))
            .map(|known| known.id.clone())
            .collect();
        for session in sessions {
            self.forget(&session);
        }
        self.worktrees
            .retain(|worktree| computer_of(&worktree.repository) != Some(name));
        self.match_repositories();
        self.gather_questions(window, cx);
        if self.leave_what_is_gone() {
            self.show_selection(window, cx);
        }
    }

    /// Puts what a computer lists of its worktrees in the place of what it
    /// listed before: those of this computer first, then those of each other
    /// one together, in the order of the paired computers.
    pub(super) fn set_worktrees(&mut self, computer: &Computer, mut worktrees: Vec<WorktreeInfo>) {
        places::merges_first(&mut worktrees);
        self.worktrees
            .retain(|known| computer_of(&known.repository) != computer.name());
        self.worktrees.extend(worktrees);
        let others = &self.others;
        self.worktrees
            .sort_by_key(|known| others.rank(computer_of(&known.repository)));
    }

    /// Notes what a computer lists of its repositories, and which are those
    /// of this one.
    pub(super) fn set_repositories(
        &mut self,
        computer: &Computer,
        repositories: Vec<RepositoryInfo>,
    ) {
        match computer.name() {
            None => self.others.here = repositories,
            Some(name) => {
                if let Some(other) = self.others.of_mut(name) {
                    other.repositories = repositories;
                }
            }
        }
        self.match_repositories();
    }

    fn match_repositories(&mut self) {
        let others: Vec<RepositoryInfo> = self
            .others
            .computers
            .iter()
            .flat_map(|other| other.repositories.iter().cloned())
            .collect();
        self.others.same = same_repositories(&self.others.here, &others);
    }

    /// Asks another computer again for its worktrees and repositories.
    pub(crate) fn list_worktrees_of(
        &mut self,
        computer: Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = computer.name().map(str::to_owned) else {
            self.list_worktrees(window, cx);
            return;
        };
        let daemons = self.daemons();
        let Some(other) = self.others.of_mut(&name) else {
            return;
        };
        if !other.answers() || !other.listing.begins() {
            return;
        }
        let asked = computer.clone();
        let listing = cx.background_spawn(async move { daemons.list(&asked) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let again = this
                    .others
                    .of_mut(&name)
                    .is_some_and(|other| other.listing.ends());
                match listed {
                    Ok((worktrees, repositories)) => {
                        if let Some(other) = this.others.of_mut(&name) {
                            other.unlisted = false;
                        }
                        this.take_worktrees(&computer, worktrees, repositories, window, cx);
                    }
                    Err(error) => {
                        log::warn!("cannot list the worktrees of {name}: {}", describe(&error));
                    }
                }
                if again {
                    this.list_worktrees_of(computer, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks a computer again for what waits there.
    pub(super) fn list_questions_of(
        &mut self,
        computer: Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = computer.name().map(str::to_owned) else {
            self.list_questions(window, cx);
            return;
        };
        let daemons = self.daemons();
        let Some(other) = self.others.of_mut(&name) else {
            return;
        };
        if !other.answers() || !other.listing_questions.begins() {
            return;
        }
        let asked = computer.clone();
        let listing = cx.background_spawn(async move { daemons.list_questions(&asked) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(other) = this.others.of_mut(&name) else {
                    return;
                };
                let again = other.listing_questions.ends();
                match listed {
                    Ok(list) => {
                        other.questions = list;
                        this.gather_questions(window, cx);
                    }
                    // A daemon older than this window, for one: what waits
                    // there is not shown here.
                    Err(error) => {
                        log::warn!("cannot list what waits on {name}: {}", describe(&error));
                    }
                }
                if again {
                    this.list_questions_of(computer, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks a computer again for the agents it offers.
    pub(super) fn list_agents_of(
        &mut self,
        computer: Computer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = computer.name().map(str::to_owned) else {
            self.list_agents(window, cx);
            return;
        };
        let daemons = self.daemons();
        let Some(other) = self.others.of_mut(&name) else {
            return;
        };
        if !other.answers() || !other.listing_agents.begins() {
            return;
        }
        let asked = computer.clone();
        let listing = cx.background_spawn(async move { daemons.list_agents(&asked, "") });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(other) = this.others.of_mut(&name) else {
                    return;
                };
                let again = other.listing_agents.ends();
                match listed {
                    Ok(agents) => other.agents = agents,
                    Err(error) => {
                        log::warn!("cannot list the agents of {name}: {}", describe(&error));
                    }
                }
                if again {
                    this.list_agents_of(computer, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The agents the computer of a name of the window offers.
    pub(crate) fn agents_of(&self, name: &str) -> &[AgentInfo] {
        self.agents_on(computer_of(name))
    }

    /// The same, by the name of the computer: none for this one.
    pub(super) fn agents_on(&self, computer: Option<&str>) -> &[AgentInfo] {
        match computer {
            None => &self.agents,
            Some(computer) => self
                .others
                .of(computer)
                .map_or(&[], |other| other.agents.as_slice()),
        }
    }

    /// The computers that have a repository the window shows, as the names
    /// they give it: this computer first. What is shown under a repository
    /// of this computer is on every computer that has the same.
    pub(crate) fn computers_with(&self, repository: &str) -> Vec<String> {
        let shown = self.others.shown_as(repository);
        let mut names: Vec<String> = Vec::new();
        if computer_of(shown).is_none() && self.others.here.iter().any(|mine| mine.name == shown) {
            names.push(shown.to_owned());
        }
        for other in &self.others.computers {
            for theirs in &other.repositories {
                if self.others.shown_as(&theirs.name) == shown {
                    names.push(theirs.name.clone());
                }
            }
        }
        if names.is_empty() {
            names.push(repository.to_owned());
        }
        names
    }

    /// The lines of the list, with the repositories of every computer.
    pub(crate) fn rows(&self) -> Vec<places::Row> {
        places::rows_with(&self.sessions, &self.worktrees, &self.others.same)
    }

    /// Which Gypaete does not know what this window asked, and what to do
    /// about it: another computer with its version, or the daemon of this one.
    pub(crate) fn older_gypaete(&self, computer: Option<&str>) -> String {
        let Some(name) = computer else {
            return "The daemon of this computer is older than this window: \u{201c}gypaete \
                    daemon restart\u{201d} replaces it, and the sessions keep running."
                .to_owned();
        };
        let there = self.others.of(name).and_then(Other::release);
        let here = Release::here();
        let Some(there) = there else {
            return format!(
                "{name} has a Gypaete older than this window, which is {here}: update it there."
            );
        };
        let update = there.what_to_update(here.version);
        let than = if there.version > here.version {
            "newer"
        } else {
            "older"
        };
        format!("{name} has Gypaete {there}, {than} than this window, which is {here}: {update}.")
    }

    /// The computer of what the window calls `name`, in words, when it is
    /// not this one: the label at the end of a line.
    pub(crate) fn computer_label(&self, name: &str) -> Option<String> {
        computer_of(name).map(str::to_owned)
    }
}

/// What the indicator of the list says of the other computers (ADR 0051):
/// whether this computer is open to them, and to how many it is connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Indicator {
    /// Whether this computer accepts connections, as the link says.
    pub(crate) open: bool,
    /// How many paired computers are connected now, in either direction.
    pub(crate) connected: usize,
    /// How many computers are paired with this one.
    pub(crate) paired: usize,
    /// No link runs, though computers are paired.
    pub(crate) no_link: bool,
    /// This computer is offline (ADR 0062).
    pub(crate) offline: bool,
}

impl Indicator {
    /// What the indicator says, in a few words.
    pub(crate) fn in_words(&self) -> String {
        if self.offline {
            return "Offline".to_owned();
        }
        if self.paired == 0 {
            return "No computer paired".to_owned();
        }
        if self.no_link {
            return "Not linked".to_owned();
        }
        let open = if self.open { "Open" } else { "Closed" };
        format!("{open} · {} of {} connected", self.connected, self.paired)
    }

    /// The same, in a sentence, for its tip.
    pub(crate) fn in_a_sentence(&self) -> String {
        if self.offline {
            return "This computer is offline: no connection either way. A click here changes it."
                .to_owned();
        }
        if self.paired == 0 {
            return "No other computer is paired with this one. A click here pairs one.".to_owned();
        }
        if self.no_link {
            return "The link to the other computers does not run.".to_owned();
        }
        let open = if self.open {
            "This computer accepts connections"
        } else {
            "This computer does not accept connections"
        };
        let computers = |count: usize| match count {
            1 => "1 computer".to_owned(),
            count => format!("{count} computers"),
        };
        format!(
            "{open}. {} of the {} paired with it {} connected now.",
            self.connected,
            computers(self.paired),
            if self.connected == 1 { "is" } else { "are" },
        )
    }
}

impl Others {
    /// What the indicator says. It is always there, for it opens the page of
    /// the computers (ADR 0062).
    pub(crate) fn indicator(&self) -> Option<Indicator> {
        match &self.link {
            Some(link) => Some(Indicator {
                open: link.accepting,
                connected: link.connected(),
                paired: link.computers.len(),
                no_link: false,
                offline: link.offline,
            }),
            None => Some(Indicator {
                open: false,
                connected: 0,
                paired: self.computers.len(),
                no_link: true,
                offline: false,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(name: &str, commits: &[&str]) -> RepositoryInfo {
        RepositoryInfo {
            name: name.to_owned(),
            path: String::new(),
            first_commits: commits.iter().map(|commit| (*commit).to_owned()).collect(),
            review: true,
            pull_requests: false,
        }
    }

    #[test]
    fn a_repository_is_the_same_on_two_computers_when_it_has_the_same_first_commit() {
        let here = [
            repository("gypaete", &["a"]),
            repository("fork", &["a"]),
            repository("site", &["s"]),
            repository("empty", &[]),
        ];
        let others = [
            // Another name in another folder: the same all the same.
            repository("desktop/gyp", &["a"]),
            // A history that merged another has both.
            repository("desktop/site", &["z", "s"]),
            repository("desktop/other", &["o"]),
            repository("desktop/empty", &[]),
            repository("laptop/gypaete", &["a"]),
        ];
        let same = same_repositories(&here, &others);
        assert_eq!(same.get("desktop/gyp").map(String::as_str), Some("gypaete"));
        assert_eq!(same.get("desktop/site").map(String::as_str), Some("site"));
        assert_eq!(
            same.get("laptop/gypaete").map(String::as_str),
            Some("gypaete")
        );
        assert_eq!(same.get("desktop/other"), None);
        assert_eq!(same.get("desktop/empty"), None);

        // A fork and its origin: each with the one of its name, and what is
        // left apart.
        let others = [
            repository("desktop/fork", &["a"]),
            repository("desktop/gypaete", &["a"]),
            repository("desktop/third", &["a"]),
        ];
        let same = same_repositories(&here, &others);
        assert_eq!(same.get("desktop/fork").map(String::as_str), Some("fork"));
        assert_eq!(
            same.get("desktop/gypaete").map(String::as_str),
            Some("gypaete")
        );
        assert_eq!(same.get("desktop/third"), None);
    }
}
