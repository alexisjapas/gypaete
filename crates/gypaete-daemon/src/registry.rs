//! The state of the daemon, and the one thread that owns it.

mod together;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver as Inbox, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_agents::{Agent, Start};
use gypaete_host::{Asked, HostConfig};
use gypaete_proto::local::{
    REPOSITORY_VARIABLE, RUNTIME_DIR_VARIABLE, RuntimeDir, SESSION_VARIABLE, WORKTREE_VARIABLE,
};
use gypaete_proto::{
    AgentChoice, AgentEvent, AgentEventKind, AgentInfo, ClientMessage, ClientRequest,
    CreateSession, ErrorCode, ErrorReply, HostMessage, HostRequest, InWorktree, Input, Proposal,
    QuestionRequest, ReadLines, ServerEvent, ServerMessage, ServerReply, SessionId, SessionInfo,
    StartSession, Status, Usage, WorktreeInfo,
};
use gypaete_term::pty::Command;
use gypaete_term::{EmulatorConfig, Palette};

use crate::agents::Agents;
use crate::connection::{ClientLink, HostLink, HostReader, connect_host};
use crate::environment::About;
use crate::handovers::{Handovers, can_be_handed_one};
use crate::launcher::{HostLauncher, Launch, Report};
use crate::messages::{Messages, Topic};
use crate::proposals::{Proposals, Waiting, checked_choice, choose};
use crate::questions::Questions;
use crate::records::{Record, Records};
use crate::repositories::{Closing, Pending, Relocated, Removal, Repositories, Running, moved};
use crate::updates::{Merged, Updates};
use crate::usage::Usages;

pub(crate) use self::together::Done;
use self::together::Merges;

/// How long a daemon that stops gives what it queued for its clients and
/// its hosts to be written. One that does not read is not waited for
/// longer.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// The longest message an agent is handed, in bytes. Claude Code took one of
/// 110 KiB in whole; far more than a user writes.
const LONGEST_MESSAGE: usize = 256 << 10;

/// What reaches the thread that owns the state.
pub(crate) enum Event {
    ClientConnected(ClientLink),
    ClientRequest {
        client: u64,
        message: ClientMessage,
    },
    ClientGone {
        client: u64,
    },
    /// The host of a session a client asked for is running: a new session,
    /// or one that was stopped. `record` is what to keep of it.
    HostReady {
        host: HostLink,
        creator: Request,
        record: Box<Record>,
    },
    LaunchFailed {
        creator: Request,
        error: ErrorReply,
    },
    /// What a thread found for a request it was given to work on.
    Answer {
        request: Request,
        reply: ServerReply,
    },
    /// A thread added or forgot a repository, or made or removed a
    /// worktree: whoever lists them is to be told.
    WorktreesChanged,
    /// A thread listed the worktrees of a repository, for the line of those
    /// to update there.
    Listed {
        /// As it was asked for.
        repository: String,
        ticket: u64,
        worktrees: Result<Vec<WorktreeInfo>, ErrorReply>,
        about: Listing,
    },
    /// A thread did something for the worktrees of a repository that are
    /// merged at once.
    Together {
        repository: String,
        done: Done,
    },
    /// A thread kept another choice of agents: whoever lists them is to be
    /// told.
    AgentsChanged,
    /// A thread looked up what a proposal is to be checked with.
    Proposed(Box<Proposed>),
    /// A thread asks what runs, before it removes a worktree.
    Running {
        reply: mpsc::SyncSender<Running>,
    },
    /// A thread that is about to remove a worktree has its sessions closed.
    /// It is told once none of them is left.
    CloseSessions {
        sessions: Vec<SessionId>,
        closed: SyncSender<()>,
    },
    /// A thread took note that the directory of a repository was moved:
    /// what is kept of the sessions follows it.
    Relocated(Relocated),
    /// What agents ask was written to disk, or could not be: what came of it
    /// is there to be taken.
    QuestionsWritten,
    HostMessage {
        link: u64,
        session: SessionId,
        message: HostMessage,
    },
    HostGone {
        link: u64,
        session: SessionId,
    },
    Stop,
}

/// A session as its host describes it, with what only the daemon can say of
/// it: whether that host, which told `host_build` of itself, is another
/// build than the daemon, which is `daemon_build`. A host that told none is
/// too old to tell, and is another build. A daemon that has none of its own
/// has nothing to compare with, and says it of no session.
///
/// And with what is kept of it: a session was created when it first was,
/// whichever host runs it now, which only knows when it started itself.
fn described(
    mut info: SessionInfo,
    host_build: &str,
    daemon_build: &str,
    kept: Option<&Record>,
) -> SessionInfo {
    info.host_is_another_build = !daemon_build.is_empty() && host_build != daemon_build;
    if let Some(kept) = kept {
        info.created_unix_ms = kept.created_unix_ms;
    }
    info
}

/// Removes a worktree, merged first if it is to be. It is not removed under
/// a session, unless the user agreed to close it. What runs is asked for by
/// the thread that removes, at the moment it is about to: what ran when the
/// request came may be out of date by then.
fn remove_worktree(
    all: &Repositories,
    removal: Removal<'_>,
    events: &SyncSender<Event>,
) -> Result<ServerReply, ErrorReply> {
    all.remove_worktree(
        removal,
        || what_runs(events),
        |sessions| close_and_wait(events, sessions),
    )
    .map(|()| ServerReply::Ok)
}

/// Asks what runs, from another thread than the one that owns the state.
/// `None` when that one is no more.
fn what_runs(events: &SyncSender<Event>) -> Option<Running> {
    let (reply, answer) = mpsc::sync_channel(1);
    events.send(Event::Running { reply }).ok()?;
    answer.recv().ok()
}

/// Has sessions closed, from another thread too, and waits until they are.
fn close_and_wait(events: &SyncSender<Event>, sessions: Vec<SessionId>) -> Option<()> {
    let (closed, answer) = mpsc::sync_channel(1);
    events
        .send(Event::CloseSessions { sessions, closed })
        .ok()?;
    answer.recv().ok()
}

/// The environment a client gives, as a program is given it. `None` for that
/// of the daemon, when it gives none.
fn environ(env: Vec<(String, String)>) -> Option<Vec<(OsString, OsString)>> {
    let env = env.into_iter();
    let env: Vec<_> = env
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    (!env.is_empty()).then_some(env)
}

/// Why the worktrees of a repository were listed for the line of those to
/// update.
pub(crate) enum Listing {
    /// Something changed there.
    Changed,
    /// A merge was asked for, of this one.
    Merged(String),
    /// Several were merged at once.
    MergedTogether,
    /// The user wants the agent of this one asked.
    Asked { request: Request, name: String },
}

/// What an agent proposes, with what it takes to say whether it can be: the
/// agents, and the worktrees of the repository when it is in one of them.
pub(crate) struct Proposed {
    request: Request,
    session: SessionId,
    proposal: Proposal,
    agents: Result<Vec<AgentInfo>, ErrorReply>,
    worktrees: Result<Vec<WorktreeInfo>, ErrorReply>,
}

/// What a request about repositories does to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    /// Nothing: it only reads.
    Reads,
    /// It changes the repositories or their worktrees, when it succeeds:
    /// the clients that subscribed are told.
    Changes,
    /// It changes which agents are offered, when it succeeds: the clients
    /// that subscribed are told.
    ChangesAgents,
    /// Changes them in several steps, of which the first can be done when
    /// another fails: they are looked at again either way.
    Merges,
}

/// A request waiting for its reply: who asked, and under which identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) client: u64,
    pub(crate) id: u64,
}

struct Client {
    link: ClientLink,
    /// Wants to hear about sessions that appear, change and go away.
    subscribed: bool,
    /// The sessions it is attached to, with its subscription at each host.
    attached: HashMap<SessionId, u64>,
}

struct Session {
    info: SessionInfo,
    host: HostLink,
    /// The clients attached to the session, by subscription.
    subscriptions: HashMap<u64, Subscription>,
    /// Its host was asked to end for good: nothing is kept of the session
    /// once that is done. Otherwise a session whose host ends is stopped.
    closing: bool,
    /// The clients that asked to close the session and wait for it to end.
    waiting: Vec<Request>,
}

impl Session {
    /// The clients attached to the session, each of them once.
    fn attached(&self) -> Vec<u64> {
        let mut clients: Vec<u64> = self
            .subscriptions
            .values()
            .map(|subscription| subscription.client)
            .collect();
        clients.sort_unstable();
        clients.dedup();
        clients
    }
}

struct Subscription {
    client: u64,
    /// The request for a frame that the host has not answered yet.
    waiting: Option<u64>,
    /// The requests for lines that it has not answered yet, which it does
    /// in the order they came.
    reading: VecDeque<u64>,
}

impl Subscription {
    /// The requests of the client that the host has not answered.
    fn unanswered(&self) -> impl Iterator<Item = Request> + use<> {
        let client = self.client;
        let requests: Vec<u64> = self.waiting.iter().chain(&self.reading).copied().collect();
        requests.into_iter().map(move |id| Request { client, id })
    }
}

pub(crate) struct Registry {
    directory: RuntimeDir,
    launcher: Arc<dyn HostLauncher>,
    /// The `gypaete` program: what the hooks of agents run, and what sets a
    /// new worktree up before the program of its session.
    program: PathBuf,
    /// Which build of that program this daemon is; empty when it could not
    /// look at it. The host of a session that told another one, or none,
    /// is said to be another build.
    build: String,
    repositories: Arc<Repositories>,
    /// The agents that can be started by their name, and which of them the
    /// user wants offered.
    agents: Arc<Agents>,
    /// What is kept of every session, for it to be started again once its
    /// host is gone. A session that is kept and has no host is stopped.
    records: Records,
    events: SyncSender<Event>,
    /// Told when a client asks the daemon to stop: stopping is for whoever
    /// owns the daemon, which first stops taking new clients in.
    stop_asked: SyncSender<()>,
    clients: HashMap<u64, Client>,
    /// The sessions that run: those that have a host.
    sessions: BTreeMap<SessionId, Session>,
    /// The sessions that are being started: asked for, and not yet among
    /// `sessions` or known to have failed. Each with the request it
    /// answers.
    starting: Vec<(Request, SessionId, Pending)>,
    /// What the agents of those sessions reported already: the program of
    /// a session runs before this thread hears of its host. Each report is
    /// taken in, and answered, once the session is there.
    early: Vec<(SessionId, Request, AgentEvent)>,
    /// The stopped sessions among those, with the requests that wait for
    /// each to run: the one it is started for first, which `starting` has
    /// too, then those that asked meanwhile.
    resuming: Vec<(SessionId, Vec<Request>)>,
    /// What agents proposed to start, and the user has not answered.
    proposals: Proposals,
    handovers: Handovers,
    /// What agents ask the user, and what the user follows.
    questions: Questions,
    /// What the agents said of the limits of their accounts.
    usages: Usages,
    /// Those that are being started, each with the request for it.
    accepted: Vec<(Request, u64)>,
    /// What is to be written to the agents that run.
    messages: Messages,
    /// The worktrees whose agents are asked to take in what was merged.
    updates: Updates,
    /// The worktrees that are merged at once.
    merges: Merges,
    /// Numbers the listings made for them, in the order they are begun.
    next_ticket: Arc<AtomicU64>,
    /// `Some` once the daemon was asked to stop every session and to stop,
    /// with the requests for it that wait for the last host to be gone.
    /// From then on no session is started: the daemon is on its way out.
    quitting: Option<Vec<Request>>,
    /// The sessions that are closed for a worktree to be removed, with the
    /// thread that waits for the last of them to be gone.
    clearing: Vec<(Vec<SessionId>, SyncSender<()>)>,
    /// Shared with the threads that start hosts: each connection to a host
    /// has a number, so that what a replaced connection still sends can be
    /// told apart.
    next_link: Arc<AtomicU64>,
    next_subscription: u64,
    /// Peers found gone or stuck while handling an event, forgotten once the
    /// event is handled.
    lost_clients: Vec<u64>,
    lost_sessions: Vec<SessionId>,
}

/// What a registry is made with.
pub(crate) struct Parts {
    pub(crate) directory: RuntimeDir,
    pub(crate) launcher: Arc<dyn HostLauncher>,
    /// The `gypaete` program, and which build of it this daemon is.
    pub(crate) program: PathBuf,
    pub(crate) build: String,
    pub(crate) records: Records,
    pub(crate) questions: Questions,
    pub(crate) repositories: Repositories,
    pub(crate) agents: Agents,
    pub(crate) events: SyncSender<Event>,
    pub(crate) stop_asked: SyncSender<()>,
}

impl Registry {
    pub(crate) fn new(parts: Parts) -> Self {
        let Parts {
            directory,
            launcher,
            program,
            build,
            records,
            questions,
            repositories,
            agents,
            events,
            stop_asked,
        } = parts;
        let merges = Merges::open(records.directory());
        Self {
            directory,
            launcher,
            program,
            build,
            repositories: Arc::new(repositories),
            agents: Arc::new(agents),
            records,
            events,
            stop_asked,
            clients: HashMap::new(),
            sessions: BTreeMap::new(),
            starting: Vec::new(),
            early: Vec::new(),
            resuming: Vec::new(),
            proposals: Proposals::new(now_ms()),
            handovers: Handovers::new(now_ms()),
            questions,
            usages: Usages::default(),
            accepted: Vec::new(),
            messages: Messages::default(),
            updates: Updates::default(),
            merges,
            next_ticket: Arc::new(AtomicU64::new(1)),
            quitting: None,
            clearing: Vec::new(),
            next_link: Arc::new(AtomicU64::new(1)),
            next_subscription: 1,
            lost_clients: Vec::new(),
            lost_sessions: Vec::new(),
        }
    }

    pub(crate) fn next_link(&self) -> u64 {
        self.next_link.fetch_add(1, Ordering::Relaxed)
    }

    /// Takes charge of a session whose host was found running.
    pub(crate) fn adopt(&mut self, host: HostLink) {
        log::info!("found session {} running", host.info.id);
        // A session of a daemon from before sessions were kept: it is kept
        // from now on, as its host describes it.
        if self.records.get(&host.info.id).is_none() {
            let shell = std::env::var("SHELL").ok();
            self.records
                .put(Record::of_host(&host.info, shell.as_deref()));
        }
        let info = self.insert(host);
        // Its shell may have ended while there was no daemon.
        self.close_if_left(&info.id);
    }

    fn insert(&mut self, host: HostLink) -> SessionInfo {
        let mut info = described(
            host.info.clone(),
            &host.build,
            &self.build,
            self.records.get(&host.info.id),
        );
        // One that was stopped may still wait to be given something.
        info.handovers = self.handovers.of(&info.id);
        let session = Session {
            info: info.clone(),
            host,
            subscriptions: HashMap::new(),
            closing: false,
            waiting: Vec::new(),
        };
        if let Some(replaced) = self.sessions.insert(info.id.clone(), session) {
            replaced.host.close();
        }
        info
    }

    pub(crate) fn run(mut self, inbox: &Inbox<Event>) {
        self.take_merges_up();
        while let Ok(event) = inbox.recv() {
            match event {
                Event::ClientConnected(link) => {
                    let client = Client {
                        link,
                        subscribed: false,
                        attached: HashMap::new(),
                    };
                    self.clients.insert(client.link.id, client);
                }
                Event::ClientRequest { client, message } => {
                    let request = Request {
                        client,
                        id: message.id,
                    };
                    self.handle(request, message.request);
                }
                Event::ClientGone { client } => self.lost_clients.push(client),
                Event::HostReady {
                    host,
                    creator,
                    record,
                } => {
                    let resumed = self.resumed(|session, _| *session == host.info.id);
                    self.records.put(*record);
                    // In this order: whoever asks what runs sees the
                    // session either as being started or as there.
                    let info = self.insert(host);
                    self.started(creator);
                    let accepted = self.answered(creator);
                    match resumed {
                        // It was listed, as stopped: it is the same
                        // session, which has changed.
                        Some(waiting) => {
                            for request in waiting {
                                self.reply(request, ServerReply::Session(Box::new(info.clone())));
                            }
                            self.announce(
                                &ServerEvent::SessionChanged(Box::new(info.clone())),
                                Vec::new(),
                            );
                        }
                        None => {
                            self.reply(creator, ServerReply::Session(Box::new(info.clone())));
                            self.announce(
                                &ServerEvent::SessionAdded(Box::new(info.clone())),
                                Vec::new(),
                            );
                        }
                    }
                    if let Some(proposal) = accepted {
                        self.forget_proposal(proposal);
                    }
                    // What its agent reported before it was there.
                    for (request, event) in self.take_early(&info.id) {
                        self.agent_said(request, &info.id, event, false);
                    }
                    // It was being started when everything was asked to
                    // stop: it stops as the others do.
                    if self.quitting.is_some() {
                        self.send_to_host(&info.id, HostRequest::Close);
                    }
                    // Its shell may have ended already.
                    self.close_if_left(&info.id);
                }
                Event::LaunchFailed { creator, error } => {
                    // What was proposed is still there to be started.
                    self.answered(creator);
                    if let Some(id) = self.started(creator) {
                        self.merge_session_failed(&id, &error.message);
                        for (request, _) in self.take_early(&id) {
                            self.not_running(request, &id);
                        }
                    }
                    // A session that could not be started again is still
                    // stopped, and everyone who waited for it is told why.
                    match self.resumed(|_, waiting| waiting.first() == Some(&creator)) {
                        Some(waiting) => {
                            for request in waiting {
                                self.reply(request, ServerReply::Error(error.clone()));
                            }
                        }
                        None => self.reply(creator, ServerReply::Error(error)),
                    }
                }
                Event::Answer { request, mut reply } => {
                    let mut to_look_at = Vec::new();
                    if let ServerReply::Worktrees(worktrees) = &mut reply {
                        for worktree in worktrees.iter_mut() {
                            worktree.update = self.updates.of(&worktree.repository, &worktree.name);
                        }
                        self.merges.describe(worktrees);
                        // What a client is shown can be the first sign that
                        // a main working tree moved on, by git alone.
                        to_look_at = self.updates.seen_by_a_client(worktrees);
                    }
                    self.reply(request, reply);
                    for repository in to_look_at {
                        self.list_to_update(repository, Listing::Changed);
                    }
                }
                Event::WorktreesChanged => {
                    self.announce(&ServerEvent::WorktreesChanged, Vec::new());
                    for repository in self.updates.repositories() {
                        self.list_to_update(repository, Listing::Changed);
                    }
                }
                Event::Listed {
                    repository,
                    ticket,
                    worktrees,
                    about,
                } => self.take_listing(&repository, ticket, worktrees, about),
                Event::Together { repository, done } => self.take_together(&repository, done),
                Event::AgentsChanged => {
                    self.announce(&ServerEvent::AgentsChanged, Vec::new());
                }
                Event::Proposed(proposed) => self.take_proposal(*proposed),
                Event::Running { reply } => {
                    // Whoever asked may have given up: nothing to do then.
                    let _ = reply.try_send(Running {
                        // With those that are stopped: they are told apart
                        // by what they say of themselves.
                        sessions: self.listed(),
                        starting: self
                            .starting
                            .iter()
                            .map(|(_, _, pending)| pending.clone())
                            .collect(),
                    });
                }
                Event::CloseSessions { sessions, closed } => {
                    for session in &sessions {
                        self.close(session);
                    }
                    self.clearing.push((sessions, closed));
                }
                Event::Relocated(relocated) => self.follow(&relocated),
                // Looked at after each event: see `answer_what_is_written`.
                Event::QuestionsWritten => {}
                Event::HostMessage {
                    link,
                    session,
                    message,
                } => {
                    if self.is_current(&session, link) {
                        self.handle_host(&session, message);
                    }
                }
                Event::HostGone { link, session } => {
                    if self.is_current(&session, link) {
                        self.lost_sessions.push(session);
                    }
                }
                Event::Stop => break,
            }
            self.answer_what_is_written();
            self.forget_the_lost();
            self.look_at_merges();
            self.go_on_with_updates();
            self.go_on_with_sets();
            self.tell_what_is_cleared();
            self.quit_once_nothing_runs();
        }

        // What each program calls its session is kept with the rest: the
        // hosts may be told to end at the same moment as this daemon, as
        // when the machine shuts down, and a stopped session is told from
        // another by its title.
        let sessions = &self.sessions;
        self.records.change_each(|record| {
            if let Some(session) = sessions.get(&record.id) {
                record.title.clone_from(&session.info.title);
            }
        });

        // Clients are hung up on, and hosts are let go of: their sessions
        // keep running, for the next daemon to find. Each connection is
        // closed by the thread that writes to it, once it has written what
        // was already queued: the answer to a request to stop is among
        // that, and so are what became of each session and what was typed
        // just before. That is waited for: the process of a daemon ends
        // when this thread does, whatever its other threads still hold.
        let written: Vec<_> = std::mem::take(&mut self.clients)
            .into_values()
            .map(|client| client.link.finish())
            .chain(
                std::mem::take(&mut self.sessions)
                    .into_values()
                    .map(|session| session.host.finish()),
            )
            .collect();
        let deadline = Instant::now() + LAST_WORDS;
        for written in written {
            written.wait(deadline);
        }
    }

    fn is_current(&self, session: &SessionId, link: u64) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|session| session.host.id() == link)
    }

    // ------------------------------------------------------------ Clients

    fn handle(&mut self, request: Request, body: ClientRequest) {
        match body {
            ClientRequest::ListSessions => {
                let mut sessions = self.listed();
                sessions.sort_by_key(|info| info.created_unix_ms);
                self.reply(request, ServerReply::Sessions(sessions));
            }
            ClientRequest::Subscribe => {
                if let Some(client) = self.clients.get_mut(&request.client) {
                    client.subscribed = true;
                }
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::CreateSession(_) | ClientRequest::StartSession { .. }
                if self.quitting.is_some() =>
            {
                self.fail(
                    request,
                    ErrorCode::Failed,
                    "the daemon was asked to stop every session and to stop",
                );
            }
            ClientRequest::CreateSession(create) if create.proposal != 0 => {
                self.create_proposed(request, create);
            }
            ClientRequest::CreateSession(create) => {
                self.create(request, create, false);
            }
            ClientRequest::StartSession { session, start } => {
                self.start_again(request, &session, start);
            }
            ClientRequest::Attach(id) => self.attach(request, &id),
            ClientRequest::Detach(id) => {
                self.detach(request.client, &id);
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::NextFrame(id) => self.next_frame(request, &id),
            ClientRequest::Input { session, input } => {
                // A client that is not attached has no view to bring back.
                // The host must hear of nobody rather than of everybody,
                // which is what no subscription would mean to it.
                let subscription = self.subscription(request.client, &session);
                if !input.report
                    && let Some(known) = self.sessions.get(&session)
                {
                    let status = known.info.status;
                    self.messages.typed(&session, &input.bytes, status);
                }
                let input = Input {
                    report: input.report || subscription.is_none(),
                    ..input
                };
                let subscription = subscription.unwrap_or(0);
                self.send_to_host(
                    &session,
                    HostRequest::Input {
                        subscription,
                        input,
                    },
                );
            }
            ClientRequest::Resize { session, resize } => {
                self.send_to_host(&session, HostRequest::Resize(resize));
            }
            ClientRequest::Scroll { session, lines } => {
                // The view that scrolls is that of the client: one that is
                // not attached has none.
                if let Some(subscription) = self.subscription(request.client, &session) {
                    self.send_to_host(
                        &session,
                        HostRequest::Scroll {
                            subscription,
                            lines,
                        },
                    );
                }
            }
            ClientRequest::SetPalette { session, palette } => {
                // As for scrolling: the colors are those of what the client
                // sees, and one that is not attached sees nothing.
                if let Some(subscription) = self.subscription(request.client, &session) {
                    self.send_to_host(
                        &session,
                        HostRequest::SetPalette {
                            subscription,
                            palette,
                        },
                    );
                }
            }
            ClientRequest::ReadLines { session, read } => {
                self.read_lines(request, &session, read);
            }
            ClientRequest::CloseSession(id) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    // Answered when the host is gone, so that whoever asked
                    // knows the session no longer exists.
                    session.waiting.push(request);
                    self.close(&id);
                } else if self.resuming.iter().any(|(resumed, _)| *resumed == id) {
                    self.fail(
                        request,
                        ErrorCode::Failed,
                        format!("session {id} is being started: ask again in a moment"),
                    );
                } else if self.records.get(&id).is_some() {
                    self.reply(request, ServerReply::Ok);
                    self.close(&id);
                } else {
                    self.no_such_session(request, &id);
                }
            }
            ClientRequest::AgentEvent {
                session,
                event,
                takes_note,
            } => {
                if self.sessions.contains_key(&session) {
                    self.agent_said(request, &session, event, takes_note);
                } else if self.starting.iter().any(|(_, id, _)| *id == session) {
                    // Its program runs already, and this thread has not
                    // heard of its host yet: the report waits for it,
                    // rather than being refused as one of no session.
                    self.early.push((session, request, event));
                } else {
                    self.not_running(request, &session);
                }
            }
            ClientRequest::TellAgent {
                session,
                words,
                besides,
            } => self.tell_agent(request, &session, &words, &besides),
            ClientRequest::ReportUsage { session, usage } => {
                self.usage_said(request, &session, usage);
            }
            ClientRequest::ListUsage => {
                let usage = self.usages.list();
                self.reply(request, ServerReply::Usage(usage));
            }
            ClientRequest::AddRepository { path, name } => {
                self.work(request, Work::Changes, move |all| {
                    all.add(&path, &name).map(ServerReply::Repository)
                });
            }
            ClientRequest::RemoveRepository { name } => {
                self.work(request, Work::Changes, move |all| {
                    all.remove(&name).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::RelocateRepository { name, path } => {
                let events = self.events.clone();
                self.work(request, Work::Changes, move |all| {
                    let relocated = all.relocate(&name, &path)?;
                    let repository = relocated.repository.clone();
                    // Before the answer: whoever has it can start again
                    // what was stopped there.
                    let _ = events.send(Event::Relocated(relocated));
                    Ok(ServerReply::Repository(repository))
                });
            }
            ClientRequest::MoveRepository { name, before } => {
                self.work(request, Work::Changes, move |all| {
                    all.reorder(&name, &before).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::MoveWorktree {
                repository,
                name,
                before,
            } => {
                self.work(request, Work::Changes, move |all| {
                    all.reorder_worktree(&repository, &name, &before)
                        .map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::ListRepositories => {
                self.work(request, Work::Reads, |all| {
                    all.list().map(ServerReply::Repositories)
                });
            }
            ClientRequest::ListWorktrees { repository } => {
                self.work(request, Work::Reads, move |all| {
                    all.worktrees(&repository).map(ServerReply::Worktrees)
                });
            }
            ClientRequest::RemoveWorktree {
                repository,
                name,
                force,
                close,
                delete_branch,
            } => {
                let events = self.events.clone();
                // With its branch it is done in two steps.
                let work = if delete_branch {
                    Work::Merges
                } else {
                    Work::Changes
                };
                self.work(request, work, move |all| {
                    let removal = Removal {
                        repository: &repository,
                        name: &name,
                        merge: None,
                        was_merged: false,
                        force,
                        close: Closing::These(&close),
                        delete_branch,
                    };
                    remove_worktree(all, removal, &events)
                });
            }
            ClientRequest::MergeWorktree {
                repository,
                name,
                head,
                close,
                delete_branch,
            } => {
                // Something else is merged: what went on by itself is over.
                let in_the_set = (self.merges.carried().into_iter())
                    .any(|(of, names)| of == repository && names.contains(&name));
                if !in_the_set {
                    self.end_the_set(&repository);
                }
                if self.merges.has(&repository) {
                    let why = format!(
                        "worktrees of {repository} are being merged together: ask again once \
                         they are"
                    );
                    self.fail(request, ErrorCode::Failed, why);
                    return;
                }
                let events = self.events.clone();
                let next_ticket = Arc::clone(&self.next_ticket);
                self.work(request, Work::Merges, move |all| {
                    let removal = Removal {
                        repository: &repository,
                        name: &name,
                        merge: Some(&head),
                        was_merged: false,
                        force: false,
                        close: Closing::These(&close),
                        delete_branch,
                    };
                    let done = remove_worktree(all, removal, &events);
                    // Also when a step failed: it can be merged all the same.
                    let not_there = |error: &ErrorReply| error.code == ErrorCode::NotFound;
                    if !done.as_ref().is_err_and(not_there) {
                        let ticket = next_ticket.fetch_add(1, Ordering::Relaxed);
                        let _ = events.send(Event::Listed {
                            ticket,
                            worktrees: all.worktrees(&repository),
                            repository,
                            about: Listing::Merged(name),
                        });
                    }
                    done
                });
            }
            ClientRequest::UpdateWorktree { repository, name } => {
                self.list_to_update(repository, Listing::Asked { request, name });
            }
            ClientRequest::LeaveWorktree { repository, name } => {
                self.updates.leave(&repository, &name);
                self.reply(request, ServerReply::Ok);
            }
            ClientRequest::ProposeWorktree { repository } => {
                self.work(request, Work::Reads, move |all| {
                    all.propose(&repository).map(ServerReply::ProposedName)
                });
            }
            ClientRequest::CompareWorktree { repository, name } => {
                self.work(request, Work::Reads, move |all| {
                    all.compare(&repository, &name).map(ServerReply::Comparison)
                });
            }
            ClientRequest::ListChanges { repository, name } => {
                let since = self.merges.read_from(&repository, &name);
                self.work(request, Work::Reads, move |all| {
                    all.list_changes(&repository, &name, since)
                        .map(ServerReply::Changes)
                });
            }
            ClientRequest::PushBranch { repository, name } => {
                self.work(request, Work::Changes, move |all| {
                    all.push(&repository, &name).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::PullBranch { repository, name } => {
                self.work(request, Work::Changes, move |all| {
                    all.pull(&repository, &name).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::FetchRemotes {
                repository,
                unless_within_seconds,
            } => {
                let events = self.events.clone();
                self.work(request, Work::Reads, move |all| {
                    let age = Duration::from_secs(unless_within_seconds);
                    let (news, done) = all.fetch(&repository, (!age.is_zero()).then_some(age));
                    // Some can have answered when another did not.
                    if news {
                        let _ = events.send(Event::WorktreesChanged);
                    }
                    done.map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::ReadChange(read) => {
                self.work(request, Work::Reads, move |all| {
                    all.read_change(&read).map(ServerReply::ChangedLines)
                });
            }
            ClientRequest::MarkReady {
                directory,
                summary,
                session,
            } => {
                if self.said_repaired(request, &directory) {
                    return;
                }
                self.work(request, Work::Changes, move |all| {
                    all.mark_ready(&directory, &summary, session)
                        .map(ServerReply::Comparison)
                });
            }
            ClientRequest::Together {
                repository,
                request: asked,
            } => self.together(request, repository, asked),
            ClientRequest::HandOver {
                from,
                to,
                summary,
                message,
            } => {
                let handed = self.hand_over(&from, &to, &summary, &message);
                let reply = handed.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
                self.reply(request, reply);
            }
            ClientRequest::EndHandover { id, withdraw } => {
                match self.handovers.end(id, withdraw, &mut self.messages) {
                    Ok(changed) => {
                        self.reply(request, ServerReply::Ok);
                        self.tell_handovers(changed);
                    }
                    Err(error) => self.reply(request, ServerReply::Error(error)),
                }
            }
            ClientRequest::Questions(about) => {
                if let Err(error) = self.about_questions(request, about) {
                    self.reply(request, ServerReply::Error(error));
                }
            }
            ClientRequest::Propose { session, proposal } => {
                self.look_up_proposal(request, session, proposal);
            }
            ClientRequest::DismissProposal { id, reason } => {
                let reply = self.dismiss_proposal(id, &reason);
                self.reply(
                    request,
                    reply.map_or_else(ServerReply::Error, |()| ServerReply::Ok),
                );
            }
            ClientRequest::UnmarkReady { directory } => {
                self.work(request, Work::Changes, move |all| {
                    all.unmark_ready(&directory).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::RenameBranch {
                repository,
                worktree,
                branch,
            } => {
                self.work(request, Work::Changes, move |all| {
                    all.rename_branch(&repository, &worktree, &branch)
                        .map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::ListAgents { path } => {
                let agents = Arc::clone(&self.agents);
                self.away(request, Work::Reads, move || {
                    agents.list(&path).map(ServerReply::Agents)
                });
            }
            ClientRequest::SetAgents { offered, preferred } => {
                let agents = Arc::clone(&self.agents);
                self.away(request, Work::ChangesAgents, move || {
                    agents.set(&offered, &preferred).map(|()| ServerReply::Ok)
                });
            }
            ClientRequest::StopDaemon => {
                log::info!("asked to stop");
                self.reply(request, ServerReply::Ok);
                // Asked twice, it is told once: fails only when it already
                // was.
                let _ = self.stop_asked.try_send(());
            }
            ClientRequest::Quit => {
                log::info!("asked to stop every session and to stop");
                // First, for the clients that would start a daemon when
                // this one hangs up: they are told before any of it shows.
                if self.quitting.is_none() {
                    self.announce(&ServerEvent::Quitting, Vec::new());
                    let sessions: Vec<SessionId> = self.sessions.keys().cloned().collect();
                    for session in &sessions {
                        self.send_to_host(session, HostRequest::Close);
                    }
                }
                // Answered when the hosts are gone: see
                // `quit_once_nothing_runs`.
                self.quitting.get_or_insert_default().push(request);
            }
            // Taken where a connection starts, and from nowhere else: see
            // `connection::serve_client`.
            ClientRequest::ComesFrom { .. } => {}
            ClientRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", crate::SOFTWARE),
            ),
        }
    }

    /// Does what is asked about what waits for the user. What changes it is
    /// answered once it is on disk.
    fn about_questions(
        &mut self,
        request: Request,
        about: QuestionRequest,
    ) -> Result<(), ErrorReply> {
        let now = now_ms();
        let named = |id: &SessionId, why: &str| {
            let known = self.listed().into_iter().find(|known| known.id == *id);
            known.ok_or_else(|| ErrorReply::new(ErrorCode::NotFound, why))
        };
        let not_a_session = "this is not typed in a session";
        match about {
            QuestionRequest::List => {
                let list = self.questions.list();
                self.reply(request, ServerReply::Questions(list));
                Ok(())
            }
            QuestionRequest::ReadDocument(id) => {
                let document = self.questions.document(id)?;
                self.reply(request, ServerReply::Document(document));
                Ok(())
            }
            QuestionRequest::Ask { session, ask } => {
                let from = named(&session, not_a_session)?;
                self.questions.ask(request, &from, ask, now)
            }
            QuestionRequest::Answer { id, answers, to } => {
                let gone = "the session that was to be given the answer is closed";
                let to = to.map(|to| named(&to, gone)).transpose()?;
                self.questions
                    .answer(request, id, answers, to.as_ref(), now)
            }
            QuestionRequest::AnsweredInTerminal {
                session,
                id,
                answer,
            } => self
                .questions
                .answered_in_terminal(request, &session, id, &answer, now),
            QuestionRequest::Change { id, change } => {
                self.questions.change_step(request, id, change, now)
            }
            QuestionRequest::Follow {
                session,
                repository,
                text,
            } => {
                let from = session.map(|session| named(&session, not_a_session));
                let from = from.transpose()?;
                self.questions
                    .follow(request, from.as_ref(), &repository, &text, now)
            }
            QuestionRequest::TickFollowUp { id, done } => {
                self.questions.tick(request, id, done, now)
            }
            QuestionRequest::Tell { session, tell } => {
                let from = named(&session, not_a_session)?;
                self.questions.tell(request, &from, tell, now)
            }
            QuestionRequest::Seen(ids) => {
                self.questions.seen(request, &ids, now);
                Ok(())
            }
            QuestionRequest::Withdraw {
                session,
                id,
                reason,
            } => self.questions.withdraw(request, &session, id, &reason, now),
        }
    }

    /// Answers those whose change to what is asked is on disk by now, or
    /// could not be written, and tells what changed.
    fn answer_what_is_written(&mut self) {
        let answers = self.questions.take_written();
        if answers.is_empty() {
            return;
        }
        for (request, reply) in answers {
            self.reply(request, reply);
        }
        self.announce(&ServerEvent::QuestionsChanged, Vec::new());
    }

    /// Takes in a request that the agent of a session passes on to that of
    /// another one.
    fn hand_over(
        &mut self,
        from: &SessionId,
        to: &SessionId,
        summary: &str,
        message: &str,
    ) -> Result<(), ErrorReply> {
        let sessions = self.listed();
        let named = |id: &SessionId, why: String| {
            let known = sessions.iter().find(|session| session.id == *id);
            known.ok_or_else(|| ErrorReply::new(ErrorCode::NotFound, why))
        };
        let from = named(from, "this is not typed in a session".to_owned())?;
        let to = named(to, format!("there is no session {to}"))?;
        self.handovers
            .add(from, to, summary, message, &mut self.messages)
    }

    /// Tells what became of the requests that were passed on from these
    /// sessions, or to them.
    fn tell_handovers(&mut self, mut sessions: Vec<SessionId>) {
        sessions.sort_unstable();
        sessions.dedup();
        for id in sessions {
            let handovers = self.handovers.of(&id);
            let (info, attached) = if let Some(session) = self.sessions.get_mut(&id) {
                session.info.handovers = handovers;
                (session.info.clone(), session.attached())
            } else if let Some(record) = self.records.get(&id) {
                (self.stopped(record), Vec::new())
            } else {
                continue;
            };
            self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
        }
    }

    /// Looks up on a thread what a proposal is to be checked with: which
    /// agents the user keeps is on the disk, and git knows the worktrees.
    fn look_up_proposal(&mut self, request: Request, session: SessionId, proposal: Proposal) {
        let known = self.sessions.get(&session);
        let repository = known.map(|known| known.info.repository.clone());
        let Some(repository) = repository.filter(|repository| !repository.is_empty()) else {
            let why = "this is not typed in a session of a repository Gypaete knows";
            self.fail(request, ErrorCode::NotFound, why);
            return;
        };
        let events = self.events.clone();
        let agents = Arc::clone(&self.agents);
        let repositories = Arc::clone(&self.repositories);
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let worktrees = if proposal.worktree.is_empty() {
                    Ok(Vec::new())
                } else {
                    repositories.worktrees(&repository)
                };
                let _ = events.send(Event::Proposed(Box::new(Proposed {
                    request,
                    session,
                    proposal,
                    agents: agents.to_propose(),
                    worktrees,
                })));
            });
        if let Err(error) = spawned {
            let why = format!("failed to start a thread for the request: {error}");
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    /// Takes in what an agent proposes, or says why it cannot be.
    fn take_proposal(&mut self, proposed: Proposed) {
        let Proposed {
            request,
            session,
            mut proposal,
            agents,
            worktrees,
        } = proposed;
        let taken = agents.and_then(|agents| {
            let worktrees = worktrees?;
            // It may have ended meanwhile.
            let by = self.sessions.get(&session).map(|by| by.info.agent.as_str());
            let Some(by) = by else {
                return Err(ErrorReply::new(
                    ErrorCode::NotFound,
                    "this is not typed in a session",
                ));
            };
            choose(&mut proposal, by, &agents)?;
            if proposal.worktree.is_empty() {
                self.propose(&session, proposal, "")
            } else {
                self.propose_there(&session, proposal, &worktrees)
            }
        });
        let reply = taken.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
        self.reply(request, reply);
    }

    /// Takes in that the agent of a session proposes to start another in a
    /// worktree that is there, given those of its repository.
    fn propose_there(
        &mut self,
        session: &SessionId,
        proposal: Proposal,
        worktrees: &[WorktreeInfo],
    ) -> Result<(), ErrorReply> {
        let name = &proposal.worktree;
        let worktree = worktrees
            .iter()
            .find(|worktree| worktree.name == *name && !worktree.missing);
        let Some(worktree) = worktree else {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                format!("there is no worktree {name}"),
            ));
        };
        // Two agents in one worktree change the same files.
        let there = self.listed().into_iter().find(|known| {
            known.repository == worktree.repository
                && known.worktree == *name
                && known.exit.is_none()
                && !known.agent.is_empty()
        });
        if let Some(there) = there {
            let what_to_do = if can_be_handed_one(&there) {
                format!("hand it over with --to {}", there.id)
            } else {
                "it cannot be handed a request yet: tell the user to ask it there".to_owned()
            };
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                format!("an agent is in {name} already: {what_to_do}"),
            ));
        }
        self.propose(session, proposal, &worktree.path)
    }

    /// Takes in what the agent of a session proposes to start, in the
    /// `directory` of a worktree that is there or in a new one.
    fn propose(
        &mut self,
        session: &SessionId,
        proposal: Proposal,
        directory: &str,
    ) -> Result<(), ErrorReply> {
        self.proposals.add(session, proposal, directory)?;
        self.tell_proposals(session);
        Ok(())
    }

    /// Forgets what the user dismissed, and has its agent told so.
    fn dismiss_proposal(&mut self, id: u64, reason: &str) -> Result<(), ErrorReply> {
        let by = self.proposals.get(id).map(|known| known.by.clone());
        let info = by
            .and_then(|by| self.sessions.get(&by))
            .map(|session| &session.info);
        if let Some(session) = self
            .proposals
            .dismiss(id, reason, info, &mut self.messages)?
        {
            self.tell_proposals(&session);
        }
        Ok(())
    }

    /// Forgets what was proposed: it was started.
    fn forget_proposal(&mut self, id: u64) {
        if let Some(session) = self.proposals.take(id) {
            self.tell_proposals(&session);
        }
    }

    /// Tells what is proposed from a session now.
    fn tell_proposals(&mut self, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        session.info.proposals = self.proposals.of(id);
        let (info, attached) = (session.info.clone(), session.attached());
        self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
    }

    /// Notes that a request is over that could be to start what was
    /// proposed. Returns which proposal, if it was.
    fn answered(&mut self, request: Request) -> Option<u64> {
        let index = self.accepted.iter().position(|(by, _)| *by == request)?;
        Some(self.accepted.remove(index).1)
    }

    /// Starts what an agent proposed: the user said so. It is started once,
    /// whatever the number of windows that show it.
    fn create_proposed(&mut self, request: Request, mut create: CreateSession) {
        let id = std::mem::take(&mut create.proposal);
        let choice = create.choice.take();
        if self.accepted.iter().any(|(_, known)| *known == id) {
            self.fail(request, ErrorCode::Failed, "it is being started already");
            return;
        }
        let proposed = self.proposals.get(id).and_then(|known| {
            let Waiting {
                by,
                proposal,
                directory,
            } = known;
            let repository = &self.sessions.get(by)?.info.repository;
            Some((repository.clone(), proposal.clone(), directory.clone()))
        });
        let Some((repository, proposal, directory)) = proposed else {
            self.fail(
                request,
                ErrorCode::NotFound,
                "it is not proposed any more: it was started, dismissed, or said again otherwise",
            );
            return;
        };
        // What the user chose instead, or what was proposed.
        let choice = choice.unwrap_or_else(|| AgentChoice {
            agent: proposal.agent.clone(),
            model: proposal.model.clone(),
            effort: proposal.effort.clone(),
        });
        let agent = match checked_choice(&choice) {
            Ok(agent) => agent,
            Err(error) => {
                self.reply(request, ServerReply::Error(error));
                return;
            }
        };
        let is_new = directory.is_empty();
        let create = CreateSession {
            args: agent.first_request(&choice.model, &choice.effort, &proposal.message),
            cwd: directory,
            agent: agent.name().to_owned(),
            worktree: is_new.then(|| InWorktree {
                repository,
                branch: proposal.name,
                // What the main working tree has checked out: work that has
                // nothing to do with that of a worktree does not go with it.
                base: String::new(),
            }),
            ..create
        };
        self.accepted.push((request, id));
        if !self.create(request, create, is_new) {
            self.answered(request);
        }
    }

    /// Starts a session. With `fresh`, never in a worktree that is there
    /// already: a new one gets a name nothing has. Returns whether it is on
    /// its way: when it is not, whoever asked was told.
    fn create(&mut self, request: Request, create: CreateSession, fresh: bool) -> bool {
        let cwd = if create.cwd.is_empty() {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| OsString::from("/")))
        } else {
            PathBuf::from(&create.cwd)
        };
        if !cwd.is_absolute() {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("{:?} is not an absolute path", create.cwd),
            );
            return false;
        }
        let agent = match Agent::resolve(&create.agent, &create.program) {
            Ok(agent) => agent,
            Err(name) => {
                let known: Vec<&str> = Agent::ALL.iter().map(|agent| agent.name()).collect();
                self.fail(
                    request,
                    ErrorCode::Invalid,
                    format!(
                        "{name:?} is not an agent this daemon knows: it knows {}",
                        known.join(", ")
                    ),
                );
                return false;
            }
        };
        // An agent that is named without a program is started under its own
        // name.
        let program = match agent {
            Some(agent) if create.program.is_empty() => agent.name().to_owned(),
            _ => create.program,
        };

        let id = match self.allocate_id() {
            Ok(id) => id,
            Err(message) => {
                self.fail(request, ErrorCode::Failed, message);
                return false;
            }
        };
        // What a worktree is not to be removed under, until the session is
        // there to tell where it runs.
        let pending = Pending {
            cwd: cwd.to_string_lossy().into_owned(),
            branch: create.worktree.as_ref().map(|asked| asked.branch.clone()),
        };
        let (Some(socket), Some(agent_dir)) = (
            self.directory.host_socket(&id),
            self.directory.agent_dir(&id),
        ) else {
            return false;
        };
        // Its terminal starts with nothing: not with what a session that
        // had the identifier before a restart of the machine left there.
        self.records.forget_terminal(&id);
        let terminal_file = self.records.terminal_file(&id);
        let session_env = self.session_env(&id);
        let starting = Starting {
            launch: Launch {
                config: HostConfig {
                    socket,
                    id,
                    name: create.name,
                    agent: String::new(),
                    asked: None,
                    repository: String::new(),
                    worktree: String::new(),
                    command: Command {
                        program: (!program.is_empty()).then(|| program.into()),
                        args: create.args.into_iter().map(OsString::from).collect(),
                        cwd: Some(cwd),
                        env: session_env,
                    },
                    size: create.size,
                    cell_pixels: create.cell_pixels,
                    emulator: emulator(create.palette),
                    // The host says which build it is: it can be
                    // another than this daemon.
                    build: String::new(),
                    terminal_file,
                },
                env: environ(create.env),
            },
            agent,
            agent_dir,
            worktree: create.worktree,
            setup: None,
            fresh,
            again: None,
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            program: self.program.clone(),
        };
        self.launch(request, pending, starting)
    }

    /// What runs in a session finds its way back with these: the hooks of
    /// an agent first of all.
    fn session_env(&self, id: &SessionId) -> Vec<(OsString, OsString)> {
        vec![
            (SESSION_VARIABLE.into(), id.as_str().into()),
            (
                RUNTIME_DIR_VARIABLE.into(),
                self.directory.path().as_os_str().to_owned(),
            ),
        ]
    }

    /// Starts a session that is stopped: a new host for it, which shows
    /// what its terminal showed, and in it what the session ran.
    ///
    /// An agent goes on with its conversation and a shell is a new shell,
    /// both at once. Any other program, which would do again whatever it
    /// did, waits in the terminal for the user to say so.
    fn start_again(&mut self, request: Request, id: &SessionId, start: StartSession) {
        // Asked of a session that runs, by whoever did not see it start:
        // it is started, which is what was wanted.
        if let Some(session) = self.sessions.get(id) {
            let info = session.info.clone();
            self.reply(request, ServerReply::Session(Box::new(info)));
            return;
        }
        // Asked twice: one host is started, and both are answered.
        if let Some((_, waiting)) = self.resuming.iter_mut().find(|(resumed, _)| resumed == id) {
            waiting.push(request);
            return;
        }
        let Some(record) = self.records.get(id).cloned() else {
            self.no_such_session(request, id);
            return;
        };
        let (Some(socket), Some(agent_dir)) =
            (self.directory.host_socket(id), self.directory.agent_dir(id))
        else {
            self.no_such_session(request, id);
            return;
        };

        // Whether a worktree could be set up is of the run before: what
        // runs now is the program.
        if let Some(noted) = self.directory.setup_failed(id) {
            let _ = std::fs::remove_file(noted);
        }

        // An agent this version does not know is a program like another.
        let agent = (!record.agent.is_empty())
            .then(|| Agent::resolve(&record.agent, "").ok().flatten())
            .flatten();
        // An agent that never said which conversation it is in is started
        // as it was asked: with its first request, if it was given one.
        let at_once = record.shell
            || (agent.is_some() && (!record.conversation.is_empty() || record.args.is_empty()));
        let program =
            (!record.shell && !record.program.is_empty()).then(|| (&record.program).into());
        let pending = Pending {
            cwd: record.cwd.clone(),
            branch: None,
        };
        let starting = Starting {
            launch: Launch {
                config: HostConfig {
                    socket,
                    id: id.clone(),
                    name: record.name.clone(),
                    agent: String::new(),
                    asked: None,
                    repository: String::new(),
                    worktree: String::new(),
                    command: Command {
                        program,
                        args: record.args.iter().map(OsString::from).collect(),
                        cwd: Some(PathBuf::from(&record.cwd)),
                        env: self.session_env(id),
                    },
                    size: start.size,
                    cell_pixels: start.cell_pixels,
                    emulator: emulator(start.palette),
                    build: String::new(),
                    terminal_file: self.records.terminal_file(id),
                },
                // The environment is that of whoever starts the session
                // now: the one it first had is not kept.
                env: environ(start.env),
            },
            agent,
            agent_dir,
            // Where it runs is there already, set up as it was.
            worktree: None,
            setup: None,
            fresh: false,
            again: Some(Again {
                record,
                wait: !at_once,
            }),
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            program: self.program.clone(),
        };
        self.resuming.push((id.clone(), vec![request]));
        if !self.launch(request, pending, starting) {
            self.resumed(|session, _| session == id);
        }
    }

    /// The requests that wait for a stopped session to run, which is then
    /// no longer being started: the first one that `is_it` holds for.
    fn resumed(&mut self, is_it: impl Fn(&SessionId, &[Request]) -> bool) -> Option<Vec<Request>> {
        let index = self
            .resuming
            .iter()
            .position(|(session, waiting)| is_it(session, waiting))?;
        Some(self.resuming.remove(index).1)
    }

    /// Every session: those that run, and those that are stopped.
    fn listed(&self) -> Vec<SessionInfo> {
        let running = self.sessions.values().map(|session| session.info.clone());
        let stopped = self
            .records
            .all()
            .filter(|record| !self.sessions.contains_key(&record.id))
            .map(|record| self.stopped(record));
        running.chain(stopped).collect()
    }

    /// A session that is stopped, with what only the daemon can say of it.
    fn stopped(&self, record: &Record) -> SessionInfo {
        SessionInfo {
            handovers: self.handovers.of(&record.id),
            ..record.stopped()
        }
    }

    /// Starts a host away from this thread, which hears how it went with
    /// an event. Returns whether it is on its way: when it is not, whoever
    /// asked was told.
    fn launch(&mut self, request: Request, pending: Pending, starting: Starting) -> bool {
        // Starting a program takes time the other sessions must not wait
        // for, and creating a worktree for it even more: it happens on a
        // thread, which reports back with an event.
        let events = self.events.clone();
        let id = starting.launch.config.id.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-launch".to_owned())
            .spawn(move || {
                // A worktree that was made for the session is there whether
                // the session then starts or not.
                let made = || {
                    let _ = events.send(Event::WorktreesChanged);
                };
                match starting.start(made) {
                    Ok((host, reader, record)) => {
                        // The session first, then what its host says of it.
                        let ready = Event::HostReady {
                            host,
                            creator: request,
                            record: Box::new(record),
                        };
                        if events.send(ready).is_ok() {
                            reader.start(&events);
                        }
                    }
                    Err(error) => {
                        let _ = events.send(Event::LaunchFailed {
                            creator: request,
                            error,
                        });
                    }
                }
            });
        match spawned {
            // Until that thread says how it went.
            Ok(_) => {
                self.starting.push((request, id, pending));
                true
            }
            Err(error) => {
                self.fail(
                    request,
                    ErrorCode::Failed,
                    format!("failed to start a thread for the session: {error}"),
                );
                false
            }
        }
    }

    /// Notes that the session a request asked for is no longer being
    /// started: it runs, or it never will. Returns which session it is.
    fn started(&mut self, creator: Request) -> Option<SessionId> {
        let index = self
            .starting
            .iter()
            .position(|(request, _, _)| *request == creator)?;
        Some(self.starting.remove(index).1)
    }

    /// What the agent of a session reported while the session was being
    /// started, in the order it did.
    fn take_early(&mut self, id: &SessionId) -> Vec<(Request, AgentEvent)> {
        let (of_it, others) = std::mem::take(&mut self.early)
            .into_iter()
            .partition(|(session, _, _)| session == id);
        self.early = others;
        of_it
            .into_iter()
            .map(|(_, request, event)| (request, event))
            .collect()
    }

    /// Takes in what the agent of a session that runs said of the limits of
    /// its account. Only the agent the session was started as speaks for
    /// one: a program run in a terminal cannot speak for another.
    fn usage_said(&mut self, request: Request, session: &SessionId, usage: Usage) {
        let Some(running) = self.sessions.get(session) else {
            self.not_running(request, session);
            return;
        };
        if running.info.agent != usage.agent || Agent::from_name(&usage.agent).is_none() {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("session {session} does not run {}", usage.agent),
            );
            return;
        }
        log::debug!(
            "session {session} said what is left of the account of {}",
            usage.agent
        );
        let changed = self.usages.report(session, usage, now_s());
        self.reply(request, ServerReply::Ok);
        if changed {
            self.announce(&ServerEvent::UsageChanged, Vec::new());
        }
    }

    /// Takes in what the agent of a session that runs reports. A hook that
    /// `takes_note` is answered with what the agent is to be told as its
    /// turn starts, if anything.
    fn agent_said(
        &mut self,
        request: Request,
        session: &SessionId,
        event: AgentEvent,
        takes_note: bool,
    ) {
        // Which conversation the agent is in is what the session is
        // started again with: it is kept as soon as it is told, and every
        // time it is another.
        if !event.conversation.is_empty() {
            self.records.change(session, |record| {
                record.conversation.clone_from(&event.conversation);
            });
        }
        // The host keeps the status: it is told, and it says what the
        // session has become. Answered at once, so that the hook that
        // reports does not hold its agent up.
        let turn_ended = event.kind == AgentEventKind::TurnEnded;
        self.messages.reported(session, event.kind);
        if event.kind == AgentEventKind::TurnStarted && self.questions.begun(session, now_ms()) {
            self.announce(&ServerEvent::QuestionsChanged, Vec::new());
        }
        let note = match event.kind {
            AgentEventKind::TurnStarted if takes_note => {
                self.proposals.at_turn(session, &mut self.messages)
            }
            // What it asked about may have changed in its turn: it is told
            // before the user reads what is no longer so.
            // The question says so for every agent; only one that can be
            // told is.
            AgentEventKind::TurnEnded => {
                let note = self.questions.at_turn_end(session);
                if note.is_some() {
                    self.announce(&ServerEvent::QuestionsChanged, Vec::new());
                }
                note.filter(|_| takes_note)
            }
            _ => None,
        };
        self.send_to_host(session, HostRequest::AgentEvent(event));
        self.reply(request, note.map_or(ServerReply::Ok, ServerReply::Note));
        // Nothing watches the repositories, and what an agent did there in
        // its turn can change what is said of its worktree: another commit,
        // another branch, work that is no longer ready to be merged.
        let repository = self
            .sessions
            .get(session)
            .map(|session| session.info.repository.clone())
            .filter(|repository| !repository.is_empty());
        if let Some(repository) = repository.filter(|_| turn_ended) {
            self.announce(&ServerEvent::WorktreesChanged, Vec::new());
            // Also where no worktree waits for its turn: the agent may have
            // moved the main working tree on, from it or with git.
            self.list_to_update(repository, Listing::Changed);
        }
    }

    // ------------------------------------------------------------ Updates

    /// Lists the worktrees of a repository on a thread, for the line of
    /// those to update there.
    fn list_to_update(&mut self, repository: String, about: Listing) {
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        // Taken here: what this thread knows by now is in the listing.
        let ticket = self.next_ticket.fetch_add(1, Ordering::Relaxed);
        let request = match &about {
            Listing::Asked { request, .. } => Some(*request),
            _ => None,
        };
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let _ = events.send(Event::Listed {
                    ticket,
                    worktrees: repositories.worktrees(&repository),
                    repository,
                    about,
                });
            });
        if let Err(error) = spawned {
            let message = format!("failed to start a thread to list worktrees: {error}");
            log::error!("{message}");
            if let Some(request) = request {
                self.fail(request, ErrorCode::Failed, message);
            }
        }
    }

    fn take_listing(
        &mut self,
        repository: &str,
        ticket: u64,
        worktrees: Result<Vec<WorktreeInfo>, ErrorReply>,
        about: Listing,
    ) {
        // The main working tree moved on, whoever moved it: those it made
        // late join the line as after a merge made here (ADR 0057).
        let moved = worktrees
            .as_ref()
            .is_ok_and(|worktrees| self.updates.has_main_moved(ticket, worktrees));
        if let Ok(worktrees) = &worktrees {
            self.follow_the_set(repository, ticket, worktrees);
        }
        match (worktrees, about) {
            (Ok(worktrees), Listing::Changed | Listing::Merged(_)) if moved => {
                self.updates.listed(ticket, worktrees, Merged::Yes);
            }
            (Ok(worktrees), Listing::Changed) => self.updates.listed(ticket, worktrees, Merged::No),
            (Ok(worktrees), Listing::Merged(name)) => {
                self.updates
                    .listed(ticket, worktrees, Merged::IfGone(&name));
            }
            (Ok(worktrees), Listing::MergedTogether) => {
                self.updates.listed(ticket, worktrees, Merged::Yes);
            }
            (Ok(worktrees), Listing::Asked { request, name }) => {
                if moved {
                    self.updates.listed(ticket, worktrees.clone(), Merged::Yes);
                }
                let asked = self.updates.ask(ticket, worktrees, &name);
                let reply = asked.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
                self.reply(request, reply);
            }
            (Err(error), Listing::Asked { request, .. }) => {
                self.reply(request, ServerReply::Error(error));
            }
            (Err(error), _) if error.code == ErrorCode::NotFound => {
                self.updates.forget(repository);
                self.end_the_set(repository);
            }
            (Err(error), _) => log::warn!("{repository}: {}", error.message),
        }
    }

    /// Goes as far as it can with the worktrees to update and with what is
    /// to be written to agents, after something happened.
    fn go_on_with_updates(&mut self) {
        let to_write = self.messages.sessions();
        self.updates.hold(self.merges.repositories());
        let is_nothing =
            self.updates.is_empty() && to_write.is_empty() && !self.questions.has_held();
        if is_nothing || self.quitting.is_some() {
            return;
        }
        let sessions = self.listed();
        self.questions.settle(&sessions, &mut self.messages);
        let next_ticket = self.next_ticket.load(Ordering::Relaxed);
        let to_list =
            self.updates
                .settle(&sessions, &mut self.messages, &self.program, next_ticket);
        for repository in to_list {
            self.list_to_update(repository, Listing::Changed);
        }
        let mut changed = Vec::new();
        let mut answered = false;
        for id in self.messages.sessions() {
            let info = self.sessions.get(&id).map(|session| &session.info);
            let advance = self
                .messages
                .advance(&id, info, &mut self.next_subscription);
            for request in advance.requests {
                self.send_to_host(&id, request);
            }
            match advance.written {
                Some(Topic::Update) => self.updates.written(&id),
                Some(Topic::Repair) => {}
                Some(Topic::Dismissed) => self.proposals.told(&id),
                Some(Topic::Handover(number)) => changed.extend(self.handovers.written(number)),
                Some(Topic::Answer(number)) => {
                    self.questions.written(number, now_ms());
                    answered = true;
                }
                None => {}
            }
        }
        changed.extend(self.handovers.describe(&sessions, &self.messages));
        self.tell_handovers(changed);
        if self.questions.describe(&sessions, &self.messages) || answered {
            self.announce(&ServerEvent::QuestionsChanged, Vec::new());
        }
        if self.updates.describe(&sessions, &self.messages) {
            self.announce(&ServerEvent::WorktreesChanged, Vec::new());
        }
    }

    /// Hands a message of the user to an agent that is at rest, be it with
    /// tasks in the background: it takes what it is told meanwhile. One that
    /// works would mix it with what it does, and one that waits would take
    /// it for the answer: nothing is kept for later, whoever asks is told.
    fn tell_agent(&mut self, request: Request, id: &SessionId, words: &str, besides: &str) {
        let Some(session) = self.sessions.get(id) else {
            self.not_running(request, id);
            return;
        };
        let info = &session.info;
        let refusal = match info.status {
            _ if info.exit.is_some() => Some("its program has ended"),
            _ if info.is_at_rest() => None,
            Status::Idle | Status::Done | Status::Working => Some("it is at work"),
            Status::Waiting => Some("it waits for an answer"),
            Status::None => Some("nothing is known of what it does"),
        };
        if let Some(refusal) = refusal {
            let message = format!("the agent of session {id} cannot be told anything: {refusal}");
            self.fail(request, ErrorCode::Failed, message);
            return;
        }
        if words.len() + besides.len() > LONGEST_MESSAGE {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("the message is longer than {} KiB", LONGEST_MESSAGE >> 10),
            );
            return;
        }
        let told = Agent::from_name(&info.agent).and_then(|agent| agent.told(words, besides));
        let Some(bytes) = told else {
            let message = format!("the program of session {id} cannot be handed a message yet");
            self.fail(request, ErrorCode::Failed, message);
            return;
        };
        // What waits for the line of this agent waits for this first.
        self.messages.typed(id, &bytes, info.status);
        let input = Input {
            bytes,
            report: true,
        };
        self.send_to_host(
            id,
            HostRequest::Input {
                subscription: 0,
                input,
            },
        );
        self.reply(request, ServerReply::Ok);
    }

    /// Does what takes time for a request about repositories on a thread of
    /// its own, which answers with an event.
    fn work(
        &mut self,
        request: Request,
        work: Work,
        job: impl FnOnce(&Repositories) -> Result<ServerReply, ErrorReply> + Send + 'static,
    ) {
        let repositories = Arc::clone(&self.repositories);
        self.away(request, work, move || job(&repositories));
    }

    /// Does what takes time for a request on a thread of its own, which
    /// answers with an event: what runs git, or touches the disk.
    fn away(
        &mut self,
        request: Request,
        work: Work,
        job: impl FnOnce() -> Result<ServerReply, ErrorReply> + Send + 'static,
    ) {
        let events = self.events.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let reply = job().unwrap_or_else(ServerReply::Error);
                let done = !matches!(reply, ServerReply::Error(_));
                // Whoever asked has its answer before the news it made.
                let _ = events.send(Event::Answer { request, reply });
                match work {
                    Work::Merges => {
                        let _ = events.send(Event::WorktreesChanged);
                    }
                    Work::Changes if done => {
                        let _ = events.send(Event::WorktreesChanged);
                    }
                    Work::ChangesAgents if done => {
                        let _ = events.send(Event::AgentsChanged);
                    }
                    _ => {}
                }
            });
        if let Err(error) = spawned {
            self.fail(
                request,
                ErrorCode::Failed,
                format!("failed to start a thread for the request: {error}"),
            );
        }
    }

    /// Returns an identifier that no session of this directory ever had.
    ///
    /// Identifiers are small numbers, convenient to type. The next one is
    /// kept in a file, so that a restarted daemon does not hand out again the
    /// identifier of a session that was closed under its predecessor.
    fn allocate_id(&mut self) -> Result<SessionId, String> {
        let path = self.directory.session_counter();
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(1);
        // Never below a session that is running, whatever the file says,
        // nor below one that is stopped: the file goes when the machine is
        // restarted, and what is kept of the sessions does not. Nor below
        // one that asked something, which its answer still goes to.
        let highest = self
            .sessions
            .keys()
            .filter_map(|id| id.as_str().parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            .max(self.records.highest())
            .max(self.questions.highest_session());
        let next = stored.max(highest + 1);
        std::fs::write(&path, (next + 1).to_string())
            .map_err(|error| format!("failed to write {}: {error}", path.display()))?;
        Ok(SessionId::new(next.to_string()))
    }

    /// The subscription of a client to a session it is attached to.
    fn subscription(&self, client: u64, session: &SessionId) -> Option<u64> {
        self.clients.get(&client)?.attached.get(session).copied()
    }

    fn attach(&mut self, request: Request, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        let Some(client) = self.clients.get_mut(&request.client) else {
            return;
        };
        // Attaching again starts over: the next frame will be a whole screen.
        let subscription = self.next_subscription;
        self.next_subscription += 1;
        let previous = client.attached.insert(id.clone(), subscription);
        session.subscriptions.insert(
            subscription,
            Subscription {
                client: request.client,
                waiting: None,
                reading: VecDeque::new(),
            },
        );
        let info = session.info.clone();
        if let Some(previous) = previous {
            self.unsubscribe(id, previous);
        }
        self.reply(request, ServerReply::Session(Box::new(info)));
    }

    fn detach(&mut self, client: u64, id: &SessionId) {
        let subscription = self
            .clients
            .get_mut(&client)
            .and_then(|client| client.attached.remove(id));
        if let Some(subscription) = subscription {
            self.unsubscribe(id, subscription);
        }
    }

    /// Forgets a subscription, at the host too. The requests that were
    /// waiting on it will not be answered by the host: they are answered
    /// here.
    fn unsubscribe(&mut self, id: &SessionId, subscription: u64) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let removed = session.subscriptions.remove(&subscription);
        self.send_to_host(id, HostRequest::Unsubscribe { subscription });
        for request in removed.iter().flat_map(Subscription::unanswered) {
            self.fail(
                request,
                ErrorCode::Invalid,
                "no longer attached to the session",
            );
        }
    }

    /// Asks the host for the text of lines, for a client that is attached
    /// to the session.
    fn read_lines(&mut self, request: Request, id: &SessionId, read: ReadLines) {
        let subscription = self.subscription(request.client, id);
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        let Some((subscription, state)) = subscription.and_then(|subscription| {
            Some((subscription, session.subscriptions.get_mut(&subscription)?))
        }) else {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("not attached to session {id}"),
            );
            return;
        };
        state.reading.push_back(request.id);
        self.send_to_host(id, HostRequest::ReadLines { subscription, read });
    }

    fn next_frame(&mut self, request: Request, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            self.not_running(request, id);
            return;
        };
        let subscription = self
            .clients
            .get(&request.client)
            .and_then(|client| client.attached.get(id).copied());
        let Some((subscription, state)) = subscription.and_then(|subscription| {
            Some((subscription, session.subscriptions.get_mut(&subscription)?))
        }) else {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("not attached to session {id}"),
            );
            return;
        };

        // One request at a time: a second one takes the place of the first.
        let replaced = state.waiting.replace(request.id);
        self.send_to_host(id, HostRequest::NextFrame { subscription });
        if let Some(replaced) = replaced {
            self.fail(
                Request {
                    client: request.client,
                    id: replaced,
                },
                ErrorCode::Invalid,
                "replaced by a newer request for a frame",
            );
        }
    }

    fn no_such_session(&mut self, request: Request, id: &SessionId) {
        self.fail(
            request,
            ErrorCode::NotFound,
            format!("there is no session {id}"),
        );
    }

    /// Answers what was asked of a session that has no host: one that is
    /// stopped, or none at all.
    fn not_running(&mut self, request: Request, id: &SessionId) {
        if self.records.get(id).is_some() {
            self.fail(
                request,
                ErrorCode::Failed,
                format!("session {id} is stopped: it is to be started again first"),
            );
        } else {
            self.no_such_session(request, id);
        }
    }

    fn fail(&mut self, request: Request, code: ErrorCode, message: impl Into<String>) {
        self.reply(request, ServerReply::Error(ErrorReply::new(code, message)));
    }

    /// Answers a request, unless it did not ask for an answer.
    fn reply(&mut self, request: Request, reply: ServerReply) {
        if request.id == 0 {
            return;
        }
        self.send_to_client(
            request.client,
            ServerMessage::Reply {
                to: request.id,
                reply,
            },
        );
    }

    fn send_to_client(&mut self, client: u64, message: ServerMessage) {
        if let Some(found) = self.clients.get(&client)
            && !found.link.send(message)
        {
            self.lost_clients.push(client);
        }
    }

    /// Tells every client that subscribed, and the clients in `attached`,
    /// each of them once: whoever follows a session hears what happens to
    /// it, subscribed or not.
    fn announce(&mut self, event: &ServerEvent, attached: Vec<u64>) {
        let mut clients = attached;
        clients.extend(
            self.clients
                .values()
                .filter(|client| client.subscribed)
                .map(|client| client.link.id),
        );
        clients.sort_unstable();
        clients.dedup();
        for client in clients {
            self.send_to_client(client, ServerMessage::Event(event.clone()));
        }
    }

    // -------------------------------------------------------------- Hosts

    fn send_to_host(&mut self, id: &SessionId, request: HostRequest) {
        if let Some(session) = self.sessions.get(id)
            && !session.host.send(request)
        {
            self.lost_sessions.push(id.clone());
        }
    }

    fn handle_host(&mut self, id: &SessionId, message: HostMessage) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        match message {
            HostMessage::Info(info) => {
                // A host speaks for its own session and no other.
                if info.id != *id {
                    return;
                }
                let mut info = described(
                    *info,
                    &session.host.build,
                    &self.build,
                    self.records.get(id),
                );
                info.proposals = self.proposals.of(id);
                info.handovers = self.handovers.of(id);
                session.info = info.clone();
                // A shell or an agent that was left takes its session along:
                // that it is gone is all there is to tell.
                if self.close_if_left(id) {
                    return;
                }
                let Some(session) = self.sessions.get(id) else {
                    return;
                };
                let attached = session.attached();
                self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
            }
            HostMessage::Frame {
                subscription,
                frame,
            } => {
                self.messages.frame(id, subscription, &frame);
                let waiting = session
                    .subscriptions
                    .get_mut(&subscription)
                    .and_then(|state| Some((state.client, state.waiting.take()?)));
                if let Some((client, request)) = waiting {
                    self.reply(
                        Request {
                            client,
                            id: request,
                        },
                        ServerReply::Frame(frame),
                    );
                } else {
                    self.frame_of_tests(id, subscription, &frame);
                }
            }
            HostMessage::Lines {
                subscription,
                lines,
            } => {
                let reading = session
                    .subscriptions
                    .get_mut(&subscription)
                    .and_then(|state| Some((state.client, state.reading.pop_front()?)));
                if let Some((client, id)) = reading {
                    self.reply(Request { client, id }, ServerReply::Lines(lines));
                } else {
                    self.lines_of_tests(subscription, &lines);
                }
            }
            HostMessage::Bell => self.tell_attached(id, ServerEvent::Bell),
            HostMessage::ClipboardStore(text) => {
                self.tell_attached(id, |session| ServerEvent::ClipboardStore {
                    session,
                    text: text.clone(),
                });
            }
            // From a newer host: nothing this version can do with it.
            HostMessage::Unknown => {}
        }
    }

    /// Tells the clients attached to a session.
    fn tell_attached(&mut self, id: &SessionId, event: impl Fn(SessionId) -> ServerEvent) {
        let Some(session) = self.sessions.get(id) else {
            return;
        };
        for client in session.attached() {
            self.send_to_client(client, ServerMessage::Event(event(id.clone())));
        }
    }

    // ------------------------------------------------------------ Closing

    /// Ends a session for good. One that runs is gone once its host is: see
    /// `forget_session`. Of one that is stopped, what was kept is all there
    /// is to remove; one that is being started again is left alone.
    fn close(&mut self, id: &SessionId) {
        if let Some(session) = self.sessions.get_mut(id) {
            session.closing = true;
            self.send_to_host(id, HostRequest::Close);
        } else if self.records.get(id).is_some()
            && !self.resuming.iter().any(|(resumed, _)| resumed == id)
        {
            self.records.forget(id);
            self.messages.forget(id);
            let changed = self.handovers.closed(id);
            self.announce(&ServerEvent::SessionRemoved(id.clone()), Vec::new());
            self.tell_handovers(changed);
        }
    }

    /// Closes a session whose shell or whose agent was left, by `exit` or
    /// by the end of its input, and returns whether it was: a terminal goes
    /// away with what it was opened for. Any other program that ends leaves
    /// its last screen to read, and its session stays until it is closed.
    ///
    /// Not so for one that a signal ended, as when the machine shuts down:
    /// the user did not leave it, and it is to come back. An agent can turn
    /// that signal into an exit code, and says why when it fails: it was
    /// left when it ends with 0, and only then. Nor for one that never ran,
    /// because its worktree could not be set up.
    fn close_if_left(&mut self, id: &SessionId) -> bool {
        // Everything was asked to stop, which is not to be forgotten.
        if self.quitting.is_some() {
            return false;
        }
        let code = self
            .sessions
            .get(id)
            .and_then(|session| session.info.exit)
            .and_then(|exit| exit.code);
        let left = code
            .zip(self.records.get(id))
            .is_some_and(|(code, record)| {
                record.shell
                    || code == 0
                        && Agent::from_name(&record.agent)
                            .is_some_and(|agent| agent.talks_until_left(&record.args))
            })
            && !self
                .directory
                .setup_failed(id)
                .is_some_and(|noted| noted.exists());
        if left {
            self.close(id);
        }
        left
    }

    /// Tells the threads that wait for sessions to be closed when none of
    /// them is left.
    fn tell_what_is_cleared(&mut self) {
        let sessions = &self.sessions;
        self.clearing.retain(|(closing, closed)| {
            let left = closing.iter().any(|id| sessions.contains_key(id));
            if !left {
                // Fails only when nobody waits any more.
                let _ = closed.try_send(());
            }
            left
        });
    }

    /// Has the sessions that were in a directory that was moved start again
    /// where it is now. What runs there goes on, and is followed too: it is
    /// started again one day.
    fn follow(&mut self, relocated: &Relocated) {
        let Relocated {
            repository,
            from,
            to,
        } = relocated;
        self.merges.follow(&repository.name, to);
        let mut changed = Vec::new();
        self.records.change_each(|record| {
            if let Some(cwd) = moved(Path::new(&record.cwd), from, to) {
                record.cwd = cwd.to_string_lossy().into_owned();
                changed.push(record.id.clone());
            }
        });
        for id in changed {
            if !self.sessions.contains_key(&id)
                && let Some(stopped) = self.records.get(&id).map(|record| self.stopped(record))
            {
                self.announce(&ServerEvent::SessionChanged(Box::new(stopped)), Vec::new());
            }
        }
    }

    // ------------------------------------------------------------ Cleanup

    /// When everything was asked to stop and the last host is gone:
    /// answers whoever asked, and has the daemon stopped as a request to
    /// stop does.
    fn quit_once_nothing_runs(&mut self) {
        if !self.sessions.is_empty() || !self.starting.is_empty() {
            return;
        }
        let Some(waiting) = self.quitting.as_mut().map(std::mem::take) else {
            return;
        };
        for request in waiting {
            self.reply(request, ServerReply::Ok);
        }
        // Asked twice, it is told once: fails only when it already was.
        let _ = self.stop_asked.try_send(());
    }

    /// Forgets the clients and the sessions that were found gone. Forgetting
    /// one can reveal that another is gone too, hence the loop.
    fn forget_the_lost(&mut self) {
        loop {
            if let Some(client) = self.lost_clients.pop() {
                self.forget_client(client);
            } else if let Some(session) = self.lost_sessions.pop() {
                self.forget_session(&session);
            } else {
                return;
            }
        }
    }

    fn forget_client(&mut self, id: u64) {
        let Some(client) = self.clients.remove(&id) else {
            return;
        };
        client.link.close();
        for (session, subscription) in client.attached {
            self.unsubscribe(&session, subscription);
        }
    }

    /// The host of a session is gone. The session goes with it when it was
    /// asked to close. Otherwise it is stopped: when everything was asked
    /// to stop, and when a host ends on its own, or is lost.
    fn forget_session(&mut self, id: &SessionId) {
        let Some(session) = self.sessions.remove(id) else {
            return;
        };
        session.host.close();
        self.proposals.forget(id, &mut self.messages);
        self.usages.forget(id);
        let attached = session.attached();
        let closed = session.closing;
        let mut changed = Vec::new();
        if closed {
            self.messages.forget(id);
            changed = self.handovers.closed(id);
        } else {
            self.messages.lost(id);
        }
        if !closed {
            // What its program last called it is how it is told from the
            // other stopped sessions.
            self.records.change(id, |record| {
                record.title.clone_from(&session.info.title);
            });
        }
        let stopped = self
            .records
            .get(id)
            .filter(|_| !closed)
            .map(|record| self.stopped(record));
        // Its socket is not touched: a host removes it when it ends, and if
        // this one is still alive behind a connection that broke, the socket
        // is how the next daemon finds it. What a killed host leaves behind
        // is removed when a daemon starts and finds nobody listening.

        for (_, subscription) in session.subscriptions {
            if let Some(client) = self.clients.get_mut(&subscription.client) {
                client.attached.remove(id);
            }
            for request in subscription.unanswered() {
                if closed {
                    self.no_such_session(request, id);
                } else {
                    self.not_running(request, id);
                }
            }
        }
        // What its agent was started with is only removed when the session
        // was asked to close: behind a connection that broke, the agent may
        // still be running. The rest is removed when a daemon starts.
        if closed {
            if let Some(agent_dir) = self.directory.agent_dir(id) {
                let _ = std::fs::remove_dir_all(agent_dir);
            }
            // After the host, which wrote what its terminal showed before
            // it went: nothing is left of a session that was closed.
            self.records.forget(id);
        }
        for request in session.waiting {
            self.reply(request, ServerReply::Ok);
        }
        match stopped {
            Some(info) => self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached),
            None => self.announce(&ServerEvent::SessionRemoved(id.clone()), attached),
        }
        self.tell_handovers(changed);
    }
}

/// A session about to start, with what it takes to start it away from the
/// thread that owns the state.
struct Starting {
    /// `config.command` holds what was asked for: the program, its
    /// arguments, and the directory the request came with.
    launch: Launch,
    agent: Option<Agent>,
    /// Where what the agent is started with is written.
    agent_dir: PathBuf,
    worktree: Option<InWorktree>,
    /// The script that sets up the directory it starts in, when that was just
    /// made for it.
    setup: Option<PathBuf>,
    /// That worktree is to be a new one: it gets another name than the one
    /// that is asked for when something has it.
    fresh: bool,
    /// For a session that was stopped: what it is started again from.
    again: Option<Again>,
    /// The number of the connection to the host.
    link: u64,
    launcher: Arc<dyn HostLauncher>,
    repositories: Arc<Repositories>,
    /// The `gypaete` program.
    program: PathBuf,
}

/// What a session that was stopped is started again from.
struct Again {
    /// What was kept of it.
    record: Record,
    /// Its program is not run again before the user says so, in the
    /// terminal of the session: `gypaete run-again` asks, then becomes the
    /// program.
    wait: bool,
}

impl Starting {
    /// Starts the host of the session and connects to it. `made` is called
    /// if a worktree had to be created for it. Returns what to keep of the
    /// session with the host.
    fn start(self, made: impl FnOnce()) -> Result<(HostLink, HostReader, Record), ErrorReply> {
        let Self {
            mut launch,
            agent,
            agent_dir,
            worktree,
            mut setup,
            fresh,
            again,
            link,
            launcher,
            repositories,
            program,
        } = self;
        let failed = |message: String| ErrorReply::new(ErrorCode::Failed, message);
        // A session can be stopped as far as the daemon knows and have a
        // host all the same: one the daemon lost its connection to. That
        // host is the session, and is found again rather than doubled.
        if let Some(again) = &again {
            let socket = &launch.config.socket;
            match connect_host(socket, link) {
                Ok((host, reader)) if host.info.id == launch.config.id => {
                    return Ok((host, reader, again.record.clone()));
                }
                Ok((host, _)) => {
                    let other = host.info.id.clone();
                    host.close();
                    return Err(failed(format!(
                        "the host on {} says it runs session {other}",
                        socket.display()
                    )));
                }
                // Nobody listens: what a host that was killed left behind.
                Err(error) if error.is_stale() => {
                    let _ = std::fs::remove_file(socket);
                }
                Err(error) => {
                    return Err(failed(format!(
                        "the host of the session still runs, and cannot be reached: {}",
                        Report(&error)
                    )));
                }
            }
        }
        let command = &mut launch.config.command;
        let asked = Asked {
            program: command.program.clone(),
            args: command.args.clone(),
        };
        let shell = asked.program.is_none();
        let directory = command.cwd.clone().unwrap_or_default();

        // Where the session works: the worktree that was asked for, which
        // is created if need be, or wherever its directory happens to be.
        let place = match &worktree {
            Some(wanted) => {
                let entered = if fresh {
                    repositories.enter_new(wanted, &directory)?
                } else {
                    repositories.enter(wanted, &directory)?
                };
                if entered.created {
                    made();
                }
                setup = entered.setup;
                command.cwd = Some(entered.place.path.clone());
                Some(entered.place)
            }
            None => repositories.locate(&directory),
        };
        // Said here: of a directory that is not there, the system only says
        // that something is missing, and that would be told of the host.
        if let Some(cwd) = &command.cwd
            && !cwd.is_dir()
        {
            return Err(ErrorReply::new(
                ErrorCode::Invalid,
                format!("{} is not a directory", cwd.display()),
            ));
        }
        // Whoever asked for the session may itself run in a session, and
        // have been told where that one is: this is said anew for each
        // session, or not at all.
        if let Some(env) = &mut launch.env {
            env.retain(|(name, _)| name != REPOSITORY_VARIABLE && name != WORKTREE_VARIABLE);
        }
        let attached = place.as_ref().is_some_and(|place| place.root != place.path);
        let command = &mut launch.config.command;
        if let Some(place) = place {
            command.env.extend([
                (REPOSITORY_VARIABLE.into(), place.root.into_os_string()),
                (WORKTREE_VARIABLE.into(), place.path.into_os_string()),
            ]);
            launch.config.repository = place.repository;
            launch.config.worktree = place.worktree;
        }
        let command = &mut launch.config.command;

        // An agent is started with what makes it report its status.
        if let Some(agent) = agent {
            let args: Vec<String> = command
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let prepared = agent
                .prepare(Start {
                    args: &args,
                    cwd: command.cwd.as_deref().unwrap_or(&directory),
                    dir: &agent_dir,
                    hook_program: &program,
                    // The one a session that is started again was in: the
                    // agent goes on with it instead of starting another.
                    conversation: again
                        .as_ref()
                        .map_or("", |again| again.record.conversation.as_str()),
                })
                .map_err(|error| failed(Report(&error).to_string()))?;
            command.args = prepared.into_iter().map(OsString::from).collect();
            launch.config.agent = agent.name().to_owned();
        }
        let command = &mut launch.config.command;

        // What it is started with when whoever asked says nothing of it.
        let own_env: Vec<(OsString, OsString)> = match &launch.env {
            Some(_) => Vec::new(),
            None => std::env::vars_os().collect(),
        };
        let needs_environment = About {
            directory: command.cwd.as_deref().unwrap_or(&directory),
            env: launch.env.as_deref().unwrap_or(&own_env),
            shell,
            attached,
        }
        .has_an_environment_to_load();

        // A worktree that was just created is set up before anything runs
        // in it: `gypaete after-setup` runs the script of its repository in
        // the terminal of the session, then becomes the program.
        if let Some(setup) = setup {
            let mut args: Vec<OsString> =
                vec!["after-setup".into(), setup.into_os_string(), "--".into()];
            args.extend(command.program.take());
            args.append(&mut command.args);
            command.program = Some(program.into_os_string());
            command.args = args;
        } else if again.as_ref().is_some_and(|again| again.wait) {
            // A program that is run again does again whatever it did: not
            // before the user says so. `gypaete run-again` asks in the
            // terminal of the session, then becomes the program.
            let mut args: Vec<OsString> = vec!["run-again".into(), "--".into()];
            args.extend(command.program.take());
            args.append(&mut command.args);
            command.program = Some(program.into_os_string());
            command.args = args;
        } else if needs_environment {
            // What the project is worked on with is not in the environment
            // of whoever asked for the session: `gypaete with-environment`
            // loads it in the terminal of the session, then becomes the
            // program. The two above do it too, after what they are for.
            let mut args: Vec<OsString> = vec!["with-environment".into(), "--".into()];
            args.extend(command.program.take());
            args.append(&mut command.args);
            command.program = Some(program.into_os_string());
            command.args = args;
        }
        // The session is described by what was asked for.
        if command.program != asked.program || command.args != asked.args {
            launch.config.asked = Some(asked);
        }

        let socket = launch.config.socket.clone();
        launcher.launch(launch).map_err(failed)?;
        let (host, reader) =
            connect_host(&socket, link).map_err(|error| failed(Report(&error).to_string()))?;
        // What the host says of the session is what was asked for, and
        // where it ended up running.
        let info = &host.info;
        let record = Record {
            id: info.id.clone(),
            name: info.name.clone(),
            program: info.program.clone(),
            args: info.args.clone(),
            shell,
            // Its program has not said yet: the one a session that is
            // started again had is that of what ran before.
            title: info.title.clone(),
            agent: info.agent.clone(),
            conversation: again
                .as_ref()
                .map(|again| again.record.conversation.clone())
                .unwrap_or_default(),
            cwd: info.cwd.clone(),
            repository: info.repository.clone(),
            worktree: info.worktree.clone(),
            // A session was created when it first was.
            created_unix_ms: again
                .map_or(info.created_unix_ms, |again| again.record.created_unix_ms),
        };
        Ok((host, reader, record))
    }
}

/// The time, in seconds since the Unix epoch.
fn now_s() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
}

/// The time, in milliseconds since the Unix epoch.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The settings of the terminal of a session that is started by a client
/// with these colors.
fn emulator(palette: Option<Palette>) -> EmulatorConfig {
    let settings = EmulatorConfig::default();
    EmulatorConfig {
        palette: palette.unwrap_or_else(|| settings.palette.clone()),
        ..settings
    }
}
