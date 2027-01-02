//! The computers the phone is paired with, each followed on a thread of its
//! own: connected to, listed, and listed again when its daemon says that
//! something changed.
//!
//! A computer that does not answer is tried again when something makes it
//! worth it: the application is looked at again, the network changed, the
//! link heard of it, the user asked. Besides, and only while the application
//! is on the screen, after waits that double up to a minute: nothing else
//! would say that a computer woke up.

use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_client::names::{Computer, marks};
use gypaete_client::{
    Client, ClientError, ClientEvent, LinkStatus, RuntimeDir, SessionId, SessionInfo, Status,
};
use gypaete_term::Palette;
use parking_lot::{Condvar, Mutex};

use crate::screen::Attached;
use crate::view::{ComputerState, Known, Now, Shown};

/// The first wait before a computer that does not answer is tried again, and
/// the longest.
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// How long what a daemon says is gathered before it is asked again: several
/// things often change at once.
const GATHER: Duration = Duration::from_millis(30);

/// What the phone knows, shared by what follows the computers and what
/// shows them.
pub(crate) struct Hub {
    directory: RuntimeDir,
    state: Mutex<State>,
    /// Told when something in `state` is for a follower to act on.
    poked: Condvar,
    changed: Box<dyn Fn() + Send + Sync>,
}

struct State {
    computers: Vec<Followed>,
    link: Option<LinkStatus>,
    resting: bool,
    palette: Palette,
    /// The terminals that are open, attached again once their computer
    /// answers again.
    screens: Vec<Weak<Attached>>,
}

struct Followed {
    computer: Computer,
    client: Option<Client>,
    state: ComputerState,
    known: Known,
    /// The connection there is or that is tried: what another one still
    /// reports is left.
    number: u64,
    /// What came between the connection and the first list.
    early: Vec<ClientEvent>,
    /// The daemon said that what it listed is no longer so.
    stale: bool,
    /// Those that were started again since, by the names their daemon gives.
    started: Vec<SessionId>,
    /// It is worth trying now.
    worth_trying: bool,
    /// Everything was stopped there on purpose: it is left alone until the
    /// user asks for it, for being connected to starts it again.
    quit: bool,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub").finish_non_exhaustive()
    }
}

/// What a follower is to do next.
enum Next {
    Try(u64),
    List(Client),
    /// Sessions that run again, or another way.
    Attach(Client, Vec<SessionId>),
    Gone,
}

impl Hub {
    pub(crate) fn new(
        directory: RuntimeDir,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            directory,
            state: Mutex::new(State {
                computers: Vec::new(),
                link: None,
                resting: false,
                palette: Palette::marble(),
                screens: Vec::new(),
            }),
            poked: Condvar::new(),
            changed: Box::new(changed),
        })
    }

    pub(crate) fn directory(&self) -> &RuntimeDir {
        &self.directory
    }

    fn tell(&self) {
        (self.changed)();
    }

    pub(crate) fn now(&self) -> Now {
        let state = self.state.lock();
        let shown: Vec<Shown<'_>> = state
            .computers
            .iter()
            .map(|one| Shown {
                computer: &one.computer,
                state: one.state_with(state.link.as_ref()),
                known: &one.known,
            })
            .collect();
        Now::of(&shown)
    }

    /// The link said which computers are paired, and how they are reached.
    pub(crate) fn link_said(self: &Arc<Self>, status: Option<LinkStatus>) {
        let Some(status) = status else { return };
        {
            let mut state = self.state.lock();
            let names: Vec<&str> = status
                .computers
                .iter()
                .map(|one| one.name.as_str())
                .collect();
            let mut before = std::mem::take(&mut state.computers);
            for (name, mark) in marks(names) {
                let computer = Computer::paired(name, mark);
                let known = before.iter().position(|one| one.computer == computer);
                let followed = match known {
                    Some(at) => before.remove(at),
                    None => {
                        self.follow(&computer);
                        Followed::new(computer)
                    }
                };
                state.computers.push(followed);
            }
            let worth_trying: Vec<String> = status
                .paired_since(state.link.as_ref())
                .into_iter()
                .filter(|one| one.worth_trying)
                .filter_map(|one| one.computer.name().map(str::to_owned))
                .collect();
            for one in &mut state.computers {
                let name = one.computer.name().unwrap_or_default();
                one.worth_trying |= !one.quit && worth_trying.iter().any(|worth| worth == name);
            }
            state.link = Some(status);
        }
        self.poked.notify_all();
        self.tell();
    }

    /// The application went out of sight, or came back.
    pub(crate) fn rest(&self, rests: bool) {
        self.state.lock().resting = rests;
        if !rests {
            self.try_again();
        }
    }

    /// Has the computers that do not answer tried at once.
    pub(crate) fn try_again(&self) {
        for one in &mut self.state.lock().computers {
            one.worth_trying = true;
            one.quit = false;
        }
        self.poked.notify_all();
    }

    /// Ends what follows the computers.
    pub(crate) fn end(&self) {
        let computers = {
            let mut state = self.state.lock();
            state.screens.clear();
            std::mem::take(&mut state.computers)
        };
        // A client says that it is disconnected as it goes: not under the
        // lock that hearing it takes.
        drop(computers);
        self.poked.notify_all();
    }

    /// The colors of the terminals: those of the theme of the phone.
    pub(crate) fn set_palette(&self, palette: Palette) {
        let clients: Vec<Client> = {
            let mut state = self.state.lock();
            state.palette = palette.clone();
            let computers = state.computers.iter();
            computers.filter_map(|one| one.client.clone()).collect()
        };
        for client in clients {
            client.set_palette(palette.clone());
        }
    }

    /// The connection to a computer, by its name.
    pub(crate) fn client(&self, computer: &str) -> Result<Client, ClientError> {
        let state = self.state.lock();
        let mut computers = state.computers.iter();
        computers
            .find(|one| one.computer.name() == Some(computer))
            .and_then(|one| one.client.clone())
            .ok_or_else(|| ClientError::Away(computer.to_owned()))
    }

    /// The same for the computer whose number this is, which only that
    /// computer gave.
    pub(crate) fn client_of_number(&self, id: u64) -> Result<Client, ClientError> {
        let mark = gypaete_client::names::mark_in(id);
        let state = self.state.lock();
        let mut computers = state.computers.iter();
        computers
            .find(|one| one.computer.mark() == mark)
            .and_then(|one| one.client.clone())
            .ok_or_else(|| ClientError::Away("its computer".to_owned()))
    }

    /// What is known of a computer, for what is asked of it.
    pub(crate) fn with_known<T>(
        &self,
        computer: &str,
        read: impl FnOnce(&Known) -> T,
    ) -> Option<T> {
        let state = self.state.lock();
        let mut computers = state.computers.iter();
        computers
            .find(|one| one.computer.name() == Some(computer))
            .map(|one| read(&one.known))
    }

    /// Has a terminal attached each time its computer answers.
    pub(crate) fn keep_attached(&self, screen: &Arc<Attached>) {
        let mut state = self.state.lock();
        state.screens.retain(|one| one.strong_count() > 0);
        state.screens.push(Arc::downgrade(screen));
    }

    fn follow(self: &Arc<Self>, computer: &Computer) {
        let (hub, name) = (
            Arc::downgrade(self),
            computer.name().unwrap_or_default().to_owned(),
        );
        let started = thread::Builder::new()
            .name("gypaete-follow".to_owned())
            .spawn(move || {
                let mut wait = FIRST_WAIT;
                while let Some(hub) = hub.upgrade() {
                    match hub.next(&name, wait) {
                        Next::Gone => return,
                        Next::List(client) => {
                            thread::sleep(GATHER);
                            hub.list(&name, &client);
                        }
                        Next::Attach(client, sessions) => hub.attach(&name, &client, &sessions),
                        Next::Try(number) => {
                            wait = if hub.reach(&name, number) {
                                FIRST_WAIT
                            } else {
                                (wait * 2).min(LONGEST_WAIT)
                            };
                        }
                    }
                }
            });
        if let Err(error) = started {
            log::error!("a computer cannot be followed: {error}");
        }
    }

    /// Waits until there is something to do about a computer. One that does
    /// not answer is tried again once `wait` passed, unless the application
    /// is out of sight.
    fn next(&self, name: &str, wait: Duration) -> Next {
        let until = Instant::now() + wait;
        let mut state = self.state.lock();
        loop {
            let resting = state.resting;
            let Some(one) = state.named(name) else {
                return Next::Gone;
            };
            if let Some(client) = &one.client {
                if !one.started.is_empty() {
                    let started = std::mem::take(&mut one.started);
                    return Next::Attach(client.clone(), started);
                }
                if std::mem::take(&mut one.stale) {
                    return Next::List(client.clone());
                }
                self.poked.wait(&mut state);
                continue;
            }
            if resting || one.quit {
                self.poked.wait(&mut state);
                continue;
            }
            if std::mem::take(&mut one.worth_trying) || Instant::now() >= until {
                one.number += 1;
                one.early.clear();
                one.state = ComputerState::Reaching;
                return Next::Try(one.number);
            }
            self.poked.wait_until(&mut state, until);
        }
    }

    /// Connects to a computer, and takes in what it has. Returns whether it
    /// answered.
    fn reach(self: &Arc<Self>, name: &str, number: u64) -> bool {
        self.tell();
        let hub = Arc::downgrade(self);
        let of = name.to_owned();
        let on_event = move |event| {
            if let Some(hub) = hub.upgrade() {
                hub.heard(&of, number, event);
            }
        };
        let reached = self.connect(name, on_event).and_then(|client| {
            client.subscribe()?;
            let known = listed(&client, self.computer(name).as_ref())?;
            Ok((client, known))
        });
        let (client, known) = match reached {
            Ok(reached) => reached,
            Err(error) => {
                log::info!("{name} does not answer: {error}");
                if let Some(one) = self.state.lock().named(name) {
                    one.state = ComputerState::Away {
                        why: in_words(&error),
                    };
                }
                self.tell();
                return false;
            }
        };
        let (early, screens, palette) = {
            let mut state = self.state.lock();
            let palette = state.palette.clone();
            let screens: Vec<Arc<Attached>> =
                state.screens.iter().filter_map(Weak::upgrade).collect();
            let Some(one) = state.named(name) else {
                return true;
            };
            one.known = known;
            one.client = Some(client.clone());
            one.state = ComputerState::Connected {
                through_relay: false,
            };
            (std::mem::take(&mut one.early), screens, palette)
        };
        client.set_palette(palette);
        for event in early {
            self.heard(name, number, event);
        }
        for screen in screens {
            if screen.computer() == name {
                screen.attach(&client);
            }
        }
        self.tell();
        true
    }

    /// Connects to the daemon of a computer, which is started if none runs,
    /// as by a window there: the phone may be far from it.
    fn connect(
        &self,
        name: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let socket = self
            .directory
            .computer_socket(name)
            .ok_or_else(|| ClientError::NoSuchComputer(name.to_owned()))?;
        Client::connect_through(&socket, name, &crate::phone::SOFTWARE, on_event)
    }

    fn computer(&self, name: &str) -> Option<Computer> {
        self.state
            .lock()
            .named(name)
            .map(|one| one.computer.clone())
    }

    /// Attaches again to those of the sessions that are open on the phone:
    /// what was attached to them went with the program they ran.
    fn attach(&self, name: &str, client: &Client, sessions: &[SessionId]) {
        let screens = self.state.lock().screens.clone();
        for screen in screens.iter().filter_map(Weak::upgrade) {
            if screen.computer() == name && sessions.contains(screen.session()) {
                screen.attach(client);
            }
        }
    }

    fn list(&self, name: &str, client: &Client) {
        match listed(client, self.computer(name).as_ref()) {
            Ok(known) => {
                if let Some(one) = self.state.lock().named(name) {
                    one.known = known;
                }
                self.tell();
            }
            // When it is lost, that is said on its own.
            Err(error) => log::info!("{name} did not say what it has: {error}"),
        }
    }

    /// What the daemon of a computer reported.
    fn heard(&self, name: &str, number: u64, event: ClientEvent) {
        let lost = {
            let mut state = self.state.lock();
            let Some(one) = state.named(name).filter(|one| one.number == number) else {
                return;
            };
            if one.client.is_none() {
                one.early.push(event);
                return;
            }
            match event {
                ClientEvent::SessionAdded(mut info) | ClientEvent::SessionChanged(mut info) => {
                    let id = info.id.clone();
                    one.computer.name_session(&mut info);
                    if one.known.starts_again(&info) {
                        one.started.push(id);
                        self.poked.notify_all();
                    }
                    one.known.take_session(info);
                    None
                }
                ClientEvent::SessionRemoved(id) => {
                    let id = one.computer.session(&id);
                    one.known.sessions.retain(|session| session.id != id);
                    None
                }
                ClientEvent::WorktreesChanged | ClientEvent::QuestionsChanged => {
                    one.stale = true;
                    self.poked.notify_all();
                    return;
                }
                ClientEvent::Quitting => {
                    one.quit = true;
                    return;
                }
                ClientEvent::Disconnected => {
                    one.state = if one.quit {
                        ComputerState::Away {
                            why: "Gypaete was quit there".to_owned(),
                        }
                    } else {
                        ComputerState::Reaching
                    };
                    one.worth_trying = !one.quit;
                    self.poked.notify_all();
                    one.client.take()
                }
                ClientEvent::Activity(_)
                | ClientEvent::AgentsChanged
                | ClientEvent::MergedTogether(_)
                | ClientEvent::UsageChanged
                | ClientEvent::MainsChanged(_) => return,
            }
        };
        drop(lost);
        self.tell();
    }
}

impl State {
    fn named(&mut self, name: &str) -> Option<&mut Followed> {
        let mut computers = self.computers.iter_mut();
        computers.find(|one| one.computer.name() == Some(name))
    }
}

impl Followed {
    fn new(computer: Computer) -> Self {
        Self {
            computer,
            client: None,
            state: ComputerState::Reaching,
            known: Known::default(),
            number: 0,
            early: Vec::new(),
            stale: false,
            started: Vec::new(),
            worth_trying: true,
            quit: false,
        }
    }

    /// Its state, with the way it is reached as the link last said it.
    fn state_with(&self, link: Option<&LinkStatus>) -> ComputerState {
        if !matches!(self.state, ComputerState::Connected { .. }) {
            return self.state.clone();
        }
        let said = link.and_then(|link| {
            let mut computers = link.computers.iter();
            computers.find(|one| Some(one.name.as_str()) == self.computer.name())
        });
        ComputerState::Connected {
            through_relay: said.and_then(|one| one.through_relay) == Some(true),
        }
    }
}

impl Known {
    /// Whether a session runs that was stopped, as it also is when its agent
    /// goes from its terminal to a conversation, or back.
    fn starts_again(&self, info: &SessionInfo) -> bool {
        let mut sessions = self.sessions.iter();
        let before = sessions.find(|known| known.id == info.id);
        !info.stopped
            && before.is_some_and(|known| known.stopped || known.conversation != info.conversation)
    }

    fn take_session(&mut self, info: SessionInfo) {
        match self.sessions.iter_mut().find(|known| known.id == info.id) {
            Some(known) => *known = info,
            None => self.sessions.push(info),
        }
    }
}

/// All that a computer has, in the names of the phone.
fn listed(client: &Client, computer: Option<&Computer>) -> Result<Known, ClientError> {
    let Some(computer) = computer else {
        return Err(ClientError::Disconnected);
    };
    let mut sessions = client.list_sessions()?;
    for session in &mut sessions {
        computer.name_session(session);
    }
    let mut questions = client.list_questions()?;
    computer.name_questions(&mut questions);
    questions.questions.retain(|question| question.is_open());
    let mut repositories = client.list_repositories()?;
    let mut worktrees = Vec::new();
    for repository in &mut repositories {
        // One that cannot be read hides nothing of the others.
        match client.list_worktrees(&repository.name) {
            Ok(list) => worktrees.extend(list),
            Err(error @ ClientError::Disconnected) => return Err(error),
            Err(error) => log::info!("the worktrees of a repository are not known: {error}"),
        }
        computer.name_repository(repository);
    }
    for worktree in &mut worktrees {
        computer.name_worktree(worktree);
    }
    Ok(Known {
        sessions,
        questions: questions.questions,
        repositories,
        worktrees,
    })
}

/// An error with what it came from, for the user.
pub(crate) fn in_words(error: &ClientError) -> String {
    let mut words = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(error) = source {
        let more = error.to_string();
        if !words.contains(&more) {
            words.push_str(": ");
            words.push_str(&more);
        }
        source = error.source();
    }
    words
}

impl Hub {
    /// The session whose agent is given the answer to a question: the one
    /// that asked, by the name its daemon gives it, if it is still there. One
    /// that is stopped is given it once it is started again.
    pub(crate) fn session_to_answer(&self, question: u64) -> Option<SessionId> {
        let state = self.state.lock();
        state.computers.iter().find_map(|one| {
            let mut questions = one.known.questions.iter();
            let asked = questions.find(|known| known.id == question)?;
            let id = asked.session.as_ref()?;
            let mut sessions = one.known.sessions.iter();
            sessions
                .any(|session| {
                    session.id == *id && session.exit.is_none() && !session.agent.is_empty()
                })
                .then(|| SessionId::new(gypaete_client::names::bare(id.as_str())))
        })
    }

    /// Whether the agent of a session takes what it is told for its next
    /// request.
    pub(crate) fn is_at_rest(&self, session: &str) -> bool {
        self.is(session, SessionInfo::is_at_rest)
    }

    /// Whether the agent of a session cannot go on without an answer.
    pub(crate) fn waits_for_an_answer(&self, session: &str) -> bool {
        self.is(session, |one| one.status == Status::Waiting)
    }

    fn is(&self, session: &str, so: impl Fn(&SessionInfo) -> bool) -> bool {
        let state = self.state.lock();
        let mut sessions = state.computers.iter().flat_map(|one| &one.known.sessions);
        sessions.any(|one| one.id.as_str() == session && so(one))
    }
}
