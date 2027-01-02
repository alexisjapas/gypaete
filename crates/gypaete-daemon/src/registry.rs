//! The state of the daemon, and the one thread that owns it.

mod agents;
mod auto;
mod closing;
mod forge;
mod handovers;
mod hosts;
mod mains;
mod on_topic;
mod proposals;
mod questions;
mod requests;
mod reviews;
mod starting;
mod terminal;
mod together;
mod updates;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver as Inbox, SyncSender};
use std::time::{Duration, Instant};

use gypaete_proto::local::RuntimeDir;
use gypaete_proto::{
    AgentEvent, ClientMessage, DecisionList, ErrorCode, ErrorReply, HostMessage, HostRequest,
    MainBranch, ServerEvent, ServerMessage, ServerReply, SessionId, SessionInfo, StartSession,
    WorktreeInfo,
};

use crate::activity::Activities;
use crate::agents::Agents;
use crate::asked::Asked;
use crate::combine::Joining;
use crate::connection::{ClientLink, HostLink};
use crate::forge::ToTell;
use crate::handovers::Handovers;
use crate::launcher::HostLauncher;
use crate::messages::Messages;
use crate::others::{OtherComputers, PairedComputer};
use crate::proposals::Proposals;
use crate::questions::{Questions, ToRead};
use crate::records::{Record, Records};
use crate::repositories::{Pending, Relocated, Repositories, Running};
use crate::trust::Trust;
use crate::updates::Updates;
use crate::usage::Usages;
use forge::HeldFailure;

pub(crate) use self::auto::AutoDone;
use self::auto::Autos;
use self::mains::Mains;
use self::on_topic::Looked;
use self::proposals::Proposed;
pub(crate) use self::reviews::ReviewDone;
use self::reviews::Reviews;
pub(crate) use self::together::Done;
use self::together::Merges;
use self::updates::Listing;

/// How long a daemon that stops gives what it queued for its clients and
/// its hosts to be written. One that does not read is not waited for
/// longer.
const LAST_WORDS: Duration = Duration::from_secs(1);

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
    /// The paired computers, or something of them, changed; `None` when no
    /// link runs.
    Computers(Option<Vec<PairedComputer>>),
    /// The daemon of this paired computer asked for the main branches here.
    FollowedBy(String),
    /// A thread looked at the main branches here; `None` when it could not.
    Mains(Option<Vec<MainBranch>>),
    /// Something is to be said otherwise of the main branches of the paired
    /// computers.
    OtherMains,
    /// The main branch of a repository was brought forward to the one of a
    /// paired computer.
    BroughtForward {
        repository: String,
    },
    /// A thread joined the main branch of a paired computer to the one of a
    /// repository, as far as it goes by itself.
    Joined {
        request: Request,
        repository: String,
        computer: String,
        start: StartSession,
        joining: Result<Joining, ErrorReply>,
    },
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
    /// A thread did something for the review of a worktree (ADR 0058).
    Review(Box<ReviewDone>),
    /// A thread did something for the auto-mode of a repository (ADR 0070).
    Auto {
        repository: String,
        /// The number of the auto-mode it was done for, if it was for one.
        run: Option<u64>,
        done: Box<AutoDone>,
    },
    /// A thread asked the forge what the agent of a worktree is to be told:
    /// for a request, or because a check failed.
    ToTell {
        request: Option<Request>,
        to_tell: Box<Result<ToTell, ErrorReply>>,
    },
    /// A thread looked up what a proposal is to be checked with.
    Proposed(Box<Proposed>),
    /// A thread looked up who can be on the topics of a repository.
    TopicsLookedAt {
        repository: String,
        looked: Box<Looked>,
    },
    /// An agent appeared on a paired computer or is gone from it, or may have.
    AgentsElsewhere,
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
    /// A thread read what is to be decided in a repository again, for an
    /// answer that is about to be given.
    ReadAgain {
        read: ToRead,
        found: Result<DecisionList, ErrorReply>,
    },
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
    /// Wants to hear where the main branches are when one moves.
    follows: bool,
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
    /// Those about its conversation, which it answers in any order.
    talking: Vec<u64>,
}

impl Subscription {
    /// The requests of the client that the host has not answered.
    fn unanswered(&self) -> impl Iterator<Item = Request> + use<> {
        let client = self.client;
        let requests: Vec<u64> = (self.waiting.iter())
            .chain(&self.reading)
            .chain(&self.talking)
            .copied()
            .collect();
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
    /// Those whose agent is to go on with or without its terminal: they are
    /// started again once their host is gone.
    switching: Vec<(SessionId, Request, StartSession)>,
    /// Where the user trusts what an agent finds (ADR 0072).
    trust: Arc<Trust>,
    /// What agents proposed to start, and the user has not answered.
    proposals: Proposals,
    handovers: Handovers,
    /// What agents ask the user, and what the user follows.
    questions: Questions,
    /// What the agents said of the limits of their accounts.
    usages: Usages,
    /// What they are doing, and who waits to be told.
    activities: Activities,
    /// Those that are being started, each with the request for it.
    accepted: Vec<(Request, u64)>,
    /// Those that are being started on another computer, each with the client
    /// that does it.
    held: Vec<(u64, u64)>,
    /// What is to be written to the agents that run.
    messages: Messages,
    /// The worktrees whose agents are asked to take in what was merged.
    updates: Updates,
    /// The worktrees that are merged at once.
    merges: Merges,
    /// Topics that are started in batches, and merged (ADR 0070).
    autos: Autos,
    /// The main branches here, and the computers that are followed.
    mains: Mains,
    /// The reviews of worktrees that are ready (ADR 0058).
    reviews: Reviews,
    /// The failures of pull requests that are to be written to agents.
    failures: Vec<HeldFailure>,
    /// What the users asked in the sessions of worktrees, for their
    /// reviewers.
    asked: Asked,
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
    pub(crate) trust: Trust,
    pub(crate) others: Option<Arc<dyn OtherComputers>>,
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
            trust,
            others,
            events,
            stop_asked,
        } = parts;
        let merges = Merges::open(records.directory());
        let autos = Autos::open(records.directory());
        let asked = Asked::open(records.directory());
        // What waited for the user, or for an agent, before this daemon.
        let mut messages = Messages::default();
        let is_known = |id: &SessionId| records.get(id).is_some();
        let mut proposals = Proposals::open(records.directory(), now_ms());
        proposals.resume(is_known, &mut messages);
        let mut handovers = Handovers::open(records.directory(), now_ms());
        handovers.resume(is_known, &mut messages);
        let repositories = Arc::new(repositories);
        let reviews = Reviews::open(&repositories, &events);
        Self {
            directory,
            launcher,
            program,
            build,
            repositories,
            agents: Arc::new(agents),
            records,
            events,
            stop_asked,
            clients: HashMap::new(),
            sessions: BTreeMap::new(),
            starting: Vec::new(),
            early: Vec::new(),
            resuming: Vec::new(),
            switching: Vec::new(),
            trust: Arc::new(trust),
            proposals,
            handovers,
            questions,
            usages: Usages::default(),
            activities: Activities::default(),
            accepted: Vec::new(),
            held: Vec::new(),
            messages,
            updates: Updates::default(),
            merges,
            autos,
            mains: Mains::new(others),
            reviews,
            failures: Vec::new(),
            asked,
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
        // One that was stopped may still wait to be given something, and
        // one of a daemon before this one has what it proposed.
        info.proposals = self.proposals.of(&info.id);
        info.handovers = self.handovers.of(&info.id);
        info.review = self.reviews.of(&info.id);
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
        self.watch_computers();
        self.look_at_topics();
        while let Ok(event) = inbox.recv() {
            // What a terminal shows says nothing of what comes next.
            let is_shown = matches!(
                &event,
                Event::HostMessage {
                    message: HostMessage::Frame { .. } | HostMessage::Lines { .. },
                    ..
                }
            );
            match event {
                Event::ClientConnected(link) => {
                    let client = Client {
                        link,
                        subscribed: false,
                        follows: false,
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
                    if Self::is_on_a_worktree(&info) {
                        self.look_at_topics();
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
                        self.reviewer_failed(&id, &error.message);
                        self.auto_session_failed(&id, &error.message);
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
                            // What closed sessions proposed waits in the
                            // main working tree.
                            if worktree.name.is_empty() && worktree.together.is_none() {
                                worktree.proposals =
                                    self.proposals.of_repository(&worktree.repository);
                            }
                        }
                        self.merges.describe(worktrees);
                        self.autos.describe(worktrees);
                        // What a client is shown can be the first sign that
                        // a main working tree moved on, by git alone.
                        to_look_at = self.updates.seen_by_a_client(worktrees);
                        self.mains_as_shown(worktrees);
                    }
                    self.reply(request, reply);
                    for repository in to_look_at {
                        self.list_to_update(repository, Listing::Changed);
                    }
                }
                Event::WorktreesChanged => self.worktrees_changed(),
                Event::Computers(computers) => self.take_computers(computers),
                Event::FollowedBy(computer) => self.followed_by(&computer),
                Event::Mains(mains) => self.take_mains(mains),
                Event::OtherMains => self.announce(&ServerEvent::WorktreesChanged, Vec::new()),
                Event::BroughtForward { repository } => self.brought_forward(repository),
                Event::Joined {
                    request,
                    repository,
                    computer,
                    start,
                    joining,
                } => self.take_joined(request, &repository, &computer, start, joining),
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
                Event::ToTell { request, to_tell } => {
                    self.tell_of_pull_request(request, *to_tell);
                }
                Event::Proposed(proposed) => self.take_proposal(*proposed),
                Event::TopicsLookedAt { repository, looked } => {
                    self.topics_looked_at(&repository, &looked);
                }
                Event::AgentsElsewhere => self.look_at_topics(),
                Event::Review(done) => self.take_review(*done),
                Event::Auto {
                    repository,
                    run,
                    done,
                } => self.take_auto(&repository, run, *done),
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
                Event::ReadAgain { read, found } => self.take_what_is_written(&read, &found),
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
            if !is_shown {
                self.go_on_with_autos();
            }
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

    fn worktrees_changed(&mut self) {
        self.announce(&ServerEvent::WorktreesChanged, Vec::new());
        let to_update = self.updates.repositories();
        self.worktrees_changed_for_auto(&to_update);
        for repository in to_update {
            self.list_to_update(repository, Listing::Changed);
        }
        self.mains_may_have_moved();
    }

    fn is_current(&self, session: &SessionId, link: u64) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|session| session.host.id() == link)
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
            proposals: self.proposals.of(&record.id),
            handovers: self.handovers.of(&record.id),
            review: self.reviews.of(&record.id),
            ..record.stopped()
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
}

/// The time, in seconds since the Unix epoch.
fn now_s() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
}

/// The time, in milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}
