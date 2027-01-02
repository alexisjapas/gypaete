//! The client side of Gypaete, shared by every client: the connection to a
//! daemon, the sessions it knows, and the terminal of a session.
//!
//! A [`Client`] is a connection to one daemon. Requests block the caller
//! until the daemon answers; what the daemon says on its own arrives as
//! [`ClientEvent`]s on a background thread. A [`RemoteTerminal`] is a session
//! one is attached to: it keeps a copy of the screen up to date, frame by
//! frame (ADR 0015), and offers what an in-process terminal offers.

mod computers;
mod conversation;
pub mod names;
mod notices;
mod qr;
mod report;
mod settings;
mod sizing;
mod start;
mod terminal;
mod voice;
mod windows;
pub mod words;

use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufReader};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::{
    ClientMessage, ClientRequest, ErrorReply, ProtocolError, PullRequestRequest, QuestionRequest,
    Receiver, Sender, ServerEvent, ServerMessage, ServerReply, SetupAbout, SetupRequest,
};
use gypaete_term::Palette;
use parking_lot::Mutex;

use crate::terminal::Shared;

pub use gypaete_proto::local::{
    MERGING_FOLDER, RUNTIME_DIR_VARIABLE, RuntimeDir, build_of, data_dir_from_env,
};
pub use gypaete_proto::software;
pub use gypaete_proto::{
    Activity, AgentChoice, AgentCommand, AgentEvent, AgentEventKind, AgentInfo, AgentModel,
    AgentRequest, AnswerDecision, AnswerStep, Apart, Approval, Ask, Asked, AskedChoice,
    AskedQuestion, AskedStep, Audience, Auto, AutoRequest, AutoRun, AutoState, AutoStep, AutoTopic,
    BackgroundTask, BeginAuto, BranchOverview, Candidate, Card, ChangedFile, ChangedLine,
    ChangedLines, ChangedScene, Check, CheckLog, CheckOutcome, ChosenAnswer, Combination,
    CombinedMember, CommitChanges, Comparison, Conflict, ConversationAbilities, ConversationState,
    CreateSession, Decision, DecisionAnswer, DecisionChoice, DecisionList, Discussion,
    DiscussionWords, Document, Entry, EntryKind, ErrorCode, Exit, FileChange, FileExtent, FollowUp,
    ForeseeTopics, ForeseenTopic, Foresight, Given, Handover, HandoverStep, InWorktree, Leak,
    LeakSettings, Leaks, LineChange, LookForLeaks, Looked, MAIN_WORKING_TREE, MOST_OF_A_BATCH,
    MainBranch, MergeTogether, MergedTogether, Mode, NamedTest, NoticeKind, OpenPullRequest,
    OtherMain, Outcome, Overview, Pictures, PicturesStep, Point, PointAnswer, ProgramThere,
    Proposal, PullRequest, PullRequestDraft, PullRequestState, Query, QueryAnswer, Question,
    QuestionChange, QuestionList, QuestionStep, ReadChange, ReadDecisionDocument, ReadPicture,
    Readiness, Readme, Remains, RemoteBranch, RepositoryInfo, RequestAnswer, RequestKind, Review,
    ReviewNews, ReviewStep, ReviewedTests, SaidByUser, SaidPicture, Say, SessionId, SessionInfo,
    SessionReview, Setup, SetupAgent, SetupDirect, SetupDone, SetupLine, SetupState, SetupWrite,
    Sheet, StartSession, Status, Step, StepChange, StepKind, StepState, SwitchSession, Tell,
    Together, TogetherMember, TogetherRequest, TogetherStep, TopicFile, TopicFiles, TopicForesight,
    TurnEnd, Update, UpdateStep, Usage, UsageLimit, Verdict, VersionMade, VersionName, VersionPlan,
    WorktreeChanges, WorktreeInfo,
};

pub use crate::computers::{
    Anywhere, AskedBy, ComputerStatus, LinkStatus, Listing, PageShown, Pairable, PairedComputer,
    Pairing, PairingNews, ask_link, fetch_through_link, link_is_running, link_program,
    reach_computer, replace_link, start_link, watch_link,
};
pub use crate::conversation::{Block, Conversation, OneStep, Steps, Talker, replaced};
pub use crate::notices::{
    Known, Notice, Subject, asks, notices, notices_missed, place_label, program_name,
    waits_for_an_answer, worktree_label,
};
pub use crate::qr::QrCode;
pub use crate::report::{report, report_usage, report_with_note};
pub use crate::settings::{animations_in, settings_file};
pub use crate::sizing::Holding;
pub use crate::start::{
    OwnProgram, PROGRAM_VARIABLE, REPLACE_OPTION, daemon_program, replace_daemon, start_daemon,
    start_tray, tray_program, voice_program, wait_for_starting_daemon, window_program,
};
pub use crate::terminal::{LineReader, RemoteEvent, RemoteTerminal};
pub use crate::voice::{
    Dictation, DictationNews, DownloadNews, VoiceCorrection, VoiceDownload, VoiceModel,
    forget_voice_corrections, language_of, learn_voice_corrections, remove_voice_model,
    voice_corrections, voice_models,
};
pub use crate::windows::{
    WindowLink, WindowRequest, WindowSocket, WindowWord, is_window_socket, window_sockets,
};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("failed to connect to the daemon on {path}")]
    Connect {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to start the daemon with {program}: {reason}")]
    Start { program: PathBuf, reason: String },
    /// The daemon that runs was to be replaced, and it does not know the
    /// request to stop: it is older than the request. Only ending its
    /// process stops it.
    #[error("the daemon that runs is too old to be asked to stop")]
    TooOldToStop,
    /// The connection to the daemon was lost, or closed with [`Client::close`].
    #[error("the connection to the daemon was lost")]
    Disconnected,
    /// The paired computer of this name is not connected now.
    #[error("{0} does not answer")]
    Away(String),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    /// The daemon answered that it could not do what was asked.
    #[error(transparent)]
    Refused(#[from] ErrorReply),
    /// Another computer does not know what it was asked: the Gypaete there
    /// is older than the request, or so much newer that it no longer has it
    /// (ADR 0050).
    #[error(
        "{computer} has Gypaete {there}, which does not know how to do this: {update}, \
         this computer has {}",
        software::Release::here()
    )]
    UnknownThere {
        computer: String,
        there: String,
        /// Which of the two is to be updated, in words.
        update: &'static str,
    },
    #[error("the daemon gave an answer that does not fit the question")]
    UnexpectedReply,
    /// No computer of that name is paired with this one (ADR 0051).
    #[error("no computer called {0} is paired with this one; `gypaete computer list` lists them")]
    NoSuchComputer(String),
    /// The link to the other computers could not be started (ADR 0050).
    #[error("failed to start the link to the other computers with {program}: {reason}")]
    StartLink { program: PathBuf, reason: String },
}

impl ClientError {
    /// No daemon listens on the socket: it has to be started.
    pub fn is_not_running(&self) -> bool {
        matches!(
            self,
            Self::Connect { source, .. } if matches!(
                source.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            )
        )
    }

    /// The daemon does not know what it was asked: it is older than the
    /// request.
    pub fn is_unsupported(&self) -> bool {
        match self {
            Self::Refused(reply) => reply.code == ErrorCode::Unsupported,
            Self::TooOldToStop | Self::UnknownThere { .. } => true,
            _ => false,
        }
    }
}

/// What came of [`Client::join_main`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinedMain {
    /// What was done, in words for the user.
    Said(String),
    /// The two are put together apart, and the main branch moves by itself
    /// once the tests passed there.
    UnderTest,
    /// The two conflict, and the agent of this session is to resolve it.
    ToAgent(Box<SessionInfo>),
}

/// Something the daemon reported without being asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    /// Only after [`Client::subscribe`].
    SessionAdded(SessionInfo),
    /// The title, the size, the exit or the status of a session changed. After
    /// [`Client::subscribe`] for every session, before it for the sessions
    /// this client is attached to.
    SessionChanged(SessionInfo),
    /// What was asked for with [`Client::next_activity`].
    Activity(Activity),
    /// A session no longer exists. For the same sessions as
    /// [`ClientEvent::SessionChanged`].
    SessionRemoved(SessionId),
    /// The repositories the daemon knows, or the worktrees it made or
    /// removed, are no longer what [`Client::list_repositories`] and
    /// [`Client::list_worktrees`] answered. Only after
    /// [`Client::subscribe`], and not for what git itself was asked behind
    /// the daemon.
    WorktreesChanged,
    /// The agents that are offered, or the one that is preferred, are no
    /// longer what [`Client::list_agents`] answered. Only after
    /// [`Client::subscribe`].
    AgentsChanged,
    /// What agents ask, or what the user follows, is no longer what
    /// [`Client::list_questions`] answered. Only after
    /// [`Client::subscribe`].
    QuestionsChanged,
    /// Worktrees were merged at once. Only after [`Client::subscribe`].
    MergedTogether(MergedTogether),
    /// An agent said something new of the limits of its account: they are no
    /// longer what [`Client::list_usage`] answered. Only after
    /// [`Client::subscribe`].
    UsageChanged,
    /// A main branch moved: where all of them are now. Only after
    /// [`Client::list_mains`] was asked to follow them.
    MainsChanged(Vec<MainBranch>),
    /// The daemon was asked to stop every session and to stop, and does it
    /// next: [`ClientEvent::Disconnected`] follows. Whoever starts a daemon
    /// when it finds none must not do it then. Only after
    /// [`Client::subscribe`].
    Quitting,
    /// The connection is gone. Nothing follows, and every request fails.
    Disconnected,
}

type EventCallback = Box<dyn Fn(ClientEvent) + Send + Sync>;

/// A connection through which the daemon of another computer is waited for,
/// as [`Client::connect_waiting`] does, that another thread can give up.
#[derive(Debug)]
pub struct Waiting {
    socket: PathBuf,
    computer: String,
    stream: UnixStream,
}

impl Waiting {
    /// Connects to `socket`, which the link of this computer listens on for
    /// the one called `computer`. This does not wait for it.
    pub fn on(socket: &Path, computer: &str) -> Result<Self, ClientError> {
        Ok(Self {
            socket: socket.to_owned(),
            computer: computer.to_owned(),
            stream: open(socket)?,
        })
    }

    /// Returns once a daemon runs there, or when the way to it is lost or
    /// given up. To be asked once: it is one connection.
    pub fn wait(
        &self,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let stream = self.stream.try_clone();
        let stream = stream.map_err(|source| cannot_connect(&self.socket, source))?;
        let greet = handshake::connect_waiting;
        let computer = Some(self.computer.clone());
        Client::greet(&self.socket, computer, stream, software, greet, on_event)
    }

    /// Hangs up: the wait ends at once, and so does the client that came of
    /// it, if one did.
    pub fn give_up(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

fn open(socket: &Path) -> Result<UnixStream, ClientError> {
    UnixStream::connect(socket).map_err(|source| cannot_connect(socket, source))
}

fn cannot_connect(socket: &Path, source: io::Error) -> ClientError {
    ClientError::Connect {
        path: socket.to_owned(),
        source,
    }
}

/// A connection to a daemon. Cloning it gives another handle on the same
/// connection, which closes when the last handle and the last terminal are
/// dropped.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("daemon", &self.inner.daemon)
            .finish_non_exhaustive()
    }
}

/// Something to do with a reply on the thread that reads the connection,
/// before the caller that waits for it is woken: it is done before anything
/// the daemon sent after the reply is looked at.
type ReplyHook = Box<dyn FnOnce(&Arc<Inner>, &ServerReply) + Send>;

/// Who waits for the reply to a request.
enum Waiter {
    /// A caller blocked in a request.
    Caller(
        SyncSender<Result<ServerReply, ClientError>>,
        Option<ReplyHook>,
    ),
    /// A terminal that asked for its next frame.
    Terminal(Weak<Shared>),
    /// One that asked for what is new in its conversation.
    Conversation(Weak<Shared>),
    /// Whoever is told what the agents are doing.
    Activity,
}

pub(crate) struct Inner {
    sender: Mutex<Sender<UnixStream, ClientMessage>>,
    stream: UnixStream,
    /// The paired computer the daemon is on; `None` for this one.
    computer: Option<String>,
    /// Name and version of the daemon, from the handshake.
    daemon: String,
    /// Which build of its program the daemon said it is; empty when it did
    /// not say.
    daemon_build: String,
    /// The builds whose place the daemon said it took.
    daemon_replaced: Vec<String>,
    next_id: AtomicU64,
    /// `None` once the connection is lost: nothing more can be waited for.
    waiting: Mutex<Option<HashMap<u64, Waiter>>>,
    terminals: Mutex<HashMap<SessionId, Weak<Shared>>>,
    /// The colors this client draws with, once it said so.
    palette: Mutex<Option<Palette>>,
    on_event: EventCallback,
}

impl Client {
    /// Connects to the daemon listening on `socket`. `software` names the
    /// connecting program in the daemon's logs. `on_event` is called on a
    /// background thread: it must return quickly.
    pub fn connect(
        socket: &Path,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let stream = open(socket)?;
        Self::greet(socket, None, stream, software, handshake::connect, on_event)
    }

    /// The same for the daemon of the paired computer called `computer`, on
    /// the socket the link gives it: what that daemon is too old to know is
    /// then said of that computer, as [`ClientError::UnknownThere`].
    pub fn connect_through(
        socket: &Path,
        computer: &str,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let (stream, computer) = (open(socket)?, Some(computer.to_owned()));
        let greet = handshake::connect;
        Self::greet(socket, computer, stream, software, greet, on_event)
    }

    /// The same without having a daemon started there: when none runs, this
    /// returns once one does, or when the way to it is lost. A link older
    /// than this starts one all the same.
    pub fn connect_waiting(
        socket: &Path,
        computer: &str,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        Waiting::on(socket, computer)?.wait(software, on_event)
    }

    fn greet(
        socket: &Path,
        computer: Option<String>,
        mut stream: UnixStream,
        software: &str,
        greet: fn(&mut UnixStream, Protocol, &str) -> Result<handshake::Peer, ProtocolError>,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let connect = |source| cannot_connect(socket, source);
        let daemon = greet(&mut stream, Protocol::Client, software)?;

        let reading = stream.try_clone().map_err(connect)?;
        let writing = stream.try_clone().map_err(connect)?;
        let inner = Arc::new(Inner {
            sender: Mutex::new(Sender::new(writing)),
            stream,
            computer,
            // Shown to the user, and said by a program that can be that of
            // another computer.
            daemon: software::printable(&daemon.software),
            daemon_build: daemon.build,
            daemon_replaced: daemon.replaced,
            next_id: AtomicU64::new(1),
            waiting: Mutex::new(Some(HashMap::new())),
            terminals: Mutex::new(HashMap::new()),
            palette: Mutex::new(None),
            on_event: Box::new(on_event),
        });

        // The reading thread must not keep the connection alive by itself:
        // it holds a weak reference, and ends when the socket is shut down.
        let weak = Arc::downgrade(&inner);
        thread::Builder::new()
            .name("gypaete-client-reader".to_owned())
            .spawn(move || read_loop(reading, &weak))
            .map_err(connect)?;
        Ok(Client { inner })
    }

    /// Connects to the daemon of `directory`, starting it with `program` if
    /// none is running.
    pub fn connect_or_start(
        directory: &RuntimeDir,
        program: &Path,
        software: &str,
        on_event: impl Fn(ClientEvent) + Send + Sync + 'static,
    ) -> Result<Client, ClientError> {
        let socket = directory.daemon_socket();
        // Probed with a throwaway connection, so that the callback is only
        // handed over once.
        match UnixStream::connect(&socket) {
            Ok(_) => {}
            Err(source) => {
                let error = ClientError::Connect {
                    path: socket.clone(),
                    source,
                };
                if !error.is_not_running() {
                    return Err(error);
                }
                start_daemon(program, directory)?;
            }
        }
        Client::connect(&socket, software, on_event)
    }

    /// Name and version of the daemon at the other end.
    pub fn daemon(&self) -> &str {
        &self.inner.daemon
    }

    /// Whether the daemon at the other end is the build of `program` that
    /// is there now, `program` being what this client would start a daemon
    /// with. `None` when that cannot be told: `program` is only a name to
    /// look for on the `PATH`, or is not there.
    ///
    /// A daemon that did not say which build it is, is another build: it is
    /// too old to say it, and this program is not.
    pub fn daemon_is_build_of(&self, program: &Path) -> Option<bool> {
        let build = build_of(program)?;
        Some(self.inner.daemon_build == build)
    }

    /// Whether the daemon at the other end took the place of the build of
    /// `program` that is there now: it was asked to replace a daemon of
    /// that build, or one that had replaced it. The program is then the
    /// one that is out of date, and a daemon started with it would bring
    /// back what was replaced. `None` when [`Client::daemon_is_build_of`]
    /// gives none.
    pub fn daemon_replaced_build_of(&self, program: &Path) -> Option<bool> {
        let build = build_of(program)?;
        Some(self.inner.daemon_replaced.contains(&build))
    }

    /// Stops the daemon. It hangs up on its clients, this one included, and
    /// its sessions go on: the next daemon finds them. Returns once the
    /// daemon agreed; [`ClientEvent::Disconnected`] follows when it no
    /// longer takes clients in.
    pub fn stop_daemon(&self) -> Result<(), ClientError> {
        match self.inner.request_ok(ClientRequest::StopDaemon) {
            // The daemon can be gone before its answer was read.
            Ok(()) | Err(ClientError::Disconnected) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Stops every session and the daemon: nothing is left running. The
    /// sessions are kept, each with what its terminal showed, and the next
    /// daemon lists them as stopped. The clients that subscribed hear
    /// [`ClientEvent::Quitting`] first, this one included. Returns once
    /// nothing runs, which is when the daemon stops.
    pub fn quit(&self) -> Result<(), ClientError> {
        match self.inner.request_ok(ClientRequest::Quit) {
            // The daemon can be gone before its answer was read.
            Ok(()) | Err(ClientError::Disconnected) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionInfo>, ClientError> {
        match self.inner.request(ClientRequest::ListSessions)? {
            ServerReply::Sessions(sessions) => Ok(sessions),
            other => Err(unexpected(other)),
        }
    }

    /// Asks to be told when a session appears, changes or goes away.
    pub fn subscribe(&self) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::Subscribe)
    }

    /// The colors this client draws terminals with: those it is attached to
    /// change now, and those it attaches to later, creates or starts have
    /// them from the start. A client that says nothing is sent the colors
    /// each terminal has by itself.
    ///
    /// The host of a session that was started by an older build does not
    /// know the request: its terminal keeps the colors it had.
    pub fn set_palette(&self, palette: Palette) {
        *self.inner.palette.lock() = Some(palette.clone());
        let attached: Vec<SessionId> = {
            let terminals = self.inner.terminals.lock();
            terminals.keys().cloned().collect()
        };
        for session in attached {
            self.inner.notify(ClientRequest::SetPalette {
                session,
                palette: palette.clone(),
            });
        }
    }

    /// Starts a program in a new session.
    pub fn create_session(&self, mut create: CreateSession) -> Result<SessionInfo, ClientError> {
        create.palette = create.palette.or_else(|| self.inner.palette.lock().clone());
        match self.inner.request(ClientRequest::CreateSession(create))? {
            ServerReply::Session(session) => Ok(*session),
            other => Err(unexpected(other)),
        }
    }

    /// Starts a session that is stopped: the one [`SessionInfo::stopped`]
    /// is said of. Its terminal shows what it showed, and in it an agent
    /// goes on with its conversation, a shell is a new shell, and any
    /// other program waits for the user to say that it is to run again.
    /// Returns the session once it runs; one that runs already is
    /// returned as it is.
    pub fn start_session(
        &self,
        session: &SessionId,
        mut start: StartSession,
    ) -> Result<SessionInfo, ClientError> {
        start.palette = start.palette.or_else(|| self.inner.palette.lock().clone());
        let request = ClientRequest::StartSession {
            session: session.clone(),
            start,
        };
        match self.inner.request(request)? {
            ServerReply::Session(session) => Ok(*session),
            other => Err(unexpected(other)),
        }
    }

    /// Has the conversation of an agent go on in its terminal, or without it
    /// (ADR 0072). Its program is stopped, and started again: whoever is
    /// attached to the session hears that it is stopped, and attaches again.
    /// Refused while the agent is at work.
    pub fn switch_session(
        &self,
        session: &SessionId,
        mut switch: SwitchSession,
    ) -> Result<SessionInfo, ClientError> {
        if switch.start.palette.is_none() {
            switch.start.palette = self.inner.palette.lock().clone();
        }
        let request = ClientRequest::SwitchSession {
            session: session.clone(),
            switch,
        };
        match self.inner.request(request)? {
            ServerReply::Session(info) => Ok(*info),
            other => Err(unexpected(other)),
        }
    }

    /// Hangs up on the program of a session if it still runs, and forgets
    /// the session, with what was kept of it. Returns once it no longer
    /// exists.
    pub fn close_session(&self, session: &SessionId) -> Result<(), ClientError> {
        self.inner
            .request_ok(ClientRequest::CloseSession(session.clone()))
    }

    /// Makes the repository `path` is in known to the daemon, under `name`
    /// or, when it is empty, under a name the daemon makes from that of its
    /// directory: what is returned tells it. `path` is absolute, and can be
    /// anywhere inside the repository.
    pub fn add_repository(&self, path: &str, name: &str) -> Result<RepositoryInfo, ClientError> {
        let request = ClientRequest::AddRepository {
            path: path.to_owned(),
            name: name.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Repository(repository) => Ok(repository),
            other => Err(unexpected(other)),
        }
    }

    /// Makes the daemon forget a repository. Nothing is deleted.
    pub fn remove_repository(&self, name: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::RemoveRepository {
            name: name.to_owned(),
        })
    }

    /// Has the work of the worktrees of a repository, given by its name or
    /// a path inside it, reviewed by an agent that did not write it when it
    /// is ready (ADR 0058), or not.
    pub fn set_review(&self, repository: &str, on: bool) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::SetReview {
            repository: repository.to_owned(),
            on,
        })
    }

    /// Has the work of the worktrees of a repository merged by pull request,
    /// on the forge it is shared on (ADR 0065), or on this machine. Refused,
    /// with what to do, when the forge cannot be asked.
    pub fn set_pull_requests(&self, repository: &str, on: bool) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::SetPullRequests {
            repository: repository.to_owned(),
            on,
        })
    }

    fn about_pull_request(
        &self,
        repository: &str,
        name: &str,
        request: PullRequestRequest,
    ) -> Result<ServerReply, ClientError> {
        self.inner.request(ClientRequest::PullRequest {
            repository: repository.to_owned(),
            name: name.to_owned(),
            request,
        })
    }

    /// Asks the forge for the pull request of a worktree. What the forge said
    /// last goes with the listing of the worktrees, which asks nobody.
    pub fn read_pull_request(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Option<PullRequest>, ClientError> {
        match self.about_pull_request(repository, name, PullRequestRequest::Read)? {
            ServerReply::PullRequest(found) => Ok(found.map(|found| *found)),
            other => Err(unexpected(other)),
        }
    }

    /// What is to be shown to the user before [`Self::open_pull_request`].
    pub fn prepare_pull_request(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<PullRequestDraft, ClientError> {
        match self.about_pull_request(repository, name, PullRequestRequest::Prepare)? {
            ServerReply::PullRequestDraft(draft) => Ok(*draft),
            other => Err(unexpected(other)),
        }
    }

    /// Sends the branch of a worktree to its remote, and opens a pull request
    /// for it.
    pub fn open_pull_request(
        &self,
        repository: &str,
        name: &str,
        open: OpenPullRequest,
    ) -> Result<(), ClientError> {
        match self.about_pull_request(repository, name, PullRequestRequest::Open(open))? {
            ServerReply::PullRequest(_) => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// What a check that failed printed, by its [`Check::job`].
    pub fn read_check_log(
        &self,
        repository: &str,
        name: &str,
        job: &str,
    ) -> Result<CheckLog, ClientError> {
        let job = job.to_owned();
        match self.about_pull_request(repository, name, PullRequestRequest::ReadLog { job })? {
            ServerReply::CheckLog(log) => Ok(log),
            other => Err(unexpected(other)),
        }
    }

    /// What people say of the pull request of a worktree.
    pub fn read_discussions(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Vec<Discussion>, ClientError> {
        match self.about_pull_request(repository, name, PullRequestRequest::ReadDiscussions)? {
            ServerReply::Discussions(discussions) => Ok(discussions),
            other => Err(unexpected(other)),
        }
    }

    /// Has the agent of a worktree told that a check failed, by its
    /// [`Check::job`], once it is at rest.
    pub fn tell_check(&self, repository: &str, name: &str, job: &str) -> Result<(), ClientError> {
        let job = job.to_owned();
        match self.about_pull_request(repository, name, PullRequestRequest::TellCheck { job })? {
            ServerReply::Ok => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// The same with what people say, by [`Discussion::id`].
    pub fn tell_discussions(
        &self,
        repository: &str,
        name: &str,
        ids: Vec<String>,
    ) -> Result<(), ClientError> {
        let tell = PullRequestRequest::TellDiscussions { ids };
        match self.about_pull_request(repository, name, tell)? {
            ServerReply::Ok => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// Asks for something about the auto-mode of a repository (ADR 0070):
    /// what comes of it is in [`WorktreeInfo::auto`].
    pub fn auto(&self, repository: &str, asked: AutoRequest) -> Result<(), ClientError> {
        let request = ClientRequest::Auto {
            repository: repository.to_owned(),
            request: asked,
        };
        match self.inner.request(request)? {
            ServerReply::Ok => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// Says which files the topics of a batch would change, as the agent in
    /// `session` foresees it. Returns what it is to read.
    pub fn foreseen(
        &self,
        session: &SessionId,
        topics: Vec<ForeseenTopic>,
    ) -> Result<String, ClientError> {
        let request = ClientRequest::Foreseen {
            session: session.clone(),
            topics,
        };
        match self.inner.request(request)? {
            ServerReply::Note(note) => Ok(note),
            other => Err(unexpected(other)),
        }
    }

    /// Says what the reviewer that runs in `session` found. Returns what
    /// became of it, for the reviewer to read.
    pub fn reviewed(&self, session: &SessionId, verdict: Verdict) -> Result<String, ClientError> {
        let request = ClientRequest::Reviewed {
            session: session.clone(),
            verdict,
        };
        match self.inner.request(request)? {
            ServerReply::Note(note) => Ok(note),
            other => Err(unexpected(other)),
        }
    }

    /// Tells the daemon where a repository is, given by its name, now that
    /// its directory was moved. `path` is absolute, and can be anywhere
    /// inside the repository.
    pub fn relocate_repository(
        &self,
        name: &str,
        path: &str,
    ) -> Result<RepositoryInfo, ClientError> {
        let request = ClientRequest::RelocateRepository {
            name: name.to_owned(),
            path: path.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Repository(repository) => Ok(repository),
            other => Err(unexpected(other)),
        }
    }

    /// Puts a repository, given by its name, before another one in the list
    /// of the daemon, or after all of them when `before` is empty.
    pub fn move_repository(&self, name: &str, before: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::MoveRepository {
            name: name.to_owned(),
            before: before.to_owned(),
        })
    }

    /// Puts a worktree of a repository before another one of its worktrees,
    /// or after all of them when `before` is empty.
    pub fn move_worktree(
        &self,
        repository: &str,
        name: &str,
        before: &str,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::MoveWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
            before: before.to_owned(),
        })
    }

    pub fn list_repositories(&self) -> Result<Vec<RepositoryInfo>, ClientError> {
        match self.inner.request(ClientRequest::ListRepositories)? {
            ServerReply::Repositories(repositories) => Ok(repositories),
            other => Err(unexpected(other)),
        }
    }

    /// The worktrees of a repository, given by its name or by an absolute
    /// path inside it, or of every repository when `repository` is empty.
    pub fn list_worktrees(&self, repository: &str) -> Result<Vec<WorktreeInfo>, ClientError> {
        let request = ClientRequest::ListWorktrees {
            repository: repository.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Worktrees(worktrees) => Ok(worktrees),
            other => Err(unexpected(other)),
        }
    }

    /// Deletes a worktree of a repository, given by its name or by an
    /// absolute path inside it. With `force`, what it holds that is not
    /// committed is lost. The sessions in `close` are closed for it, if
    /// they are there; it is refused when others are. Its branch stays
    /// unless `delete_branch` is set and it is merged: an error says when
    /// the worktree is gone and the branch could not be deleted.
    pub fn remove_worktree(
        &self,
        repository: &str,
        name: &str,
        force: bool,
        close: &[SessionId],
        delete_branch: bool,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::RemoveWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
            force,
            close: close.to_vec(),
            delete_branch,
            finished_at: String::new(),
        })
    }

    /// Deletes a worktree that is finished with the commit `head`, as
    /// [`Self::remove_worktree`] does. It is refused when something else is
    /// left there by now, or when somebody is seen at work.
    pub fn remove_finished(
        &self,
        repository: &str,
        name: &str,
        head: &str,
        close: &[SessionId],
        delete_branch: bool,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::RemoveWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
            force: false,
            close: close.to_vec(),
            delete_branch,
            finished_at: head.to_owned(),
        })
    }

    /// A name that a new worktree of a repository could have, with its
    /// branch: nothing has it at this moment. The repository is given by
    /// its name or by an absolute path inside it. Nothing is made.
    pub fn propose_worktree(&self, repository: &str) -> Result<String, ClientError> {
        let request = ClientRequest::ProposeWorktree {
            repository: repository.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::ProposedName(name) => Ok(name),
            other => Err(unexpected(other)),
        }
    }

    /// What was committed in a worktree that the main working tree of its
    /// repository does not have. The worktree is given by the name of its
    /// repository, or an absolute path inside it, and by its own name.
    pub fn compare_worktree(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Comparison, ClientError> {
        let request = ClientRequest::CompareWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Comparison(comparison) => Ok(comparison),
            other => Err(unexpected(other)),
        }
    }

    /// The files that changed in a worktree: in what was committed there
    /// since it left what the main working tree has checked out, and in what
    /// is not committed. The worktree is given as for
    /// [`Self::compare_worktree`], and the main working tree by no name.
    pub fn list_changes(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<WorktreeChanges, ClientError> {
        let request = ClientRequest::ListChanges {
            repository: repository.to_owned(),
            name: name.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Changes(changes) => Ok(changes),
            other => Err(unexpected(other)),
        }
    }

    /// A repository at a glance (ADR 0065): its branches, how much was
    /// committed lately and its README. It is given by its name, or an
    /// absolute path inside it. A daemon older than this client does not
    /// know of it ([`ClientError::is_unsupported`]).
    pub fn read_overview(&self, repository: &str) -> Result<Overview, ClientError> {
        let request = ClientRequest::ReadOverview {
            repository: repository.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Overview(overview) => Ok(*overview),
            other => Err(unexpected(other)),
        }
    }

    /// What the files of a repository say its owner has to decide: the
    /// lines of its topics and the records that are still proposed. What
    /// agents ask is told with the questions. A daemon older than this client
    /// does not know of it ([`ClientError::is_unsupported`]). `other_mains`
    /// are the commits that the main working trees of the same repository
    /// have on other computers.
    pub fn read_decisions(
        &self,
        repository: &str,
        other_mains: &[String],
    ) -> Result<DecisionList, ClientError> {
        let request = ClientRequest::ReadDecisions {
            repository: repository.to_owned(),
            other_mains: other_mains.to_vec(),
        };
        match self.inner.request(request)? {
            ServerReply::Decisions(list) => Ok(list),
            other => Err(unexpected(other)),
        }
    }

    /// The document of one of those decisions.
    pub fn read_decision_document(
        &self,
        read: ReadDecisionDocument,
    ) -> Result<Document, ClientError> {
        let request = ClientRequest::ReadDecisionDocument(read);
        match self.inner.request(request)? {
            ServerReply::Document(document) => Ok(document),
            other => Err(unexpected(other)),
        }
    }

    /// What is set up in a repository, and what could be. It is given by its
    /// name, or an absolute path inside it. Git is run and files are read:
    /// not to be called where waiting matters. A daemon older than this
    /// client does not know of it ([`ClientError::is_unsupported`]).
    pub fn read_setup(&self, repository: &str) -> Result<Setup, ClientError> {
        match self.about_setup(repository, SetupAbout::Read)? {
            ServerReply::Setup(setup) => Ok(setup),
            other => Err(unexpected(other)),
        }
    }

    /// Says that a line of [`Self::read_setup`] is not for this project, or
    /// takes it back.
    pub fn skip_setup(
        &self,
        repository: &str,
        key: &str,
        skipped: bool,
    ) -> Result<(), ClientError> {
        let key = key.to_owned();
        match self.about_setup(repository, SetupAbout::Skip { key, skipped })? {
            ServerReply::Ok => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// Does what a line of [`Self::read_setup`] says Gypaete can do by
    /// itself, as the user was shown it: `seen` is that of its
    /// [`SetupDirect`]. It can wait for another machine.
    pub fn settle_setup(
        &self,
        repository: &str,
        key: &str,
        seen: &str,
    ) -> Result<SetupDone, ClientError> {
        let (key, seen) = (key.to_owned(), seen.to_owned());
        match self.about_setup(repository, SetupAbout::Settle { key, seen })? {
            ServerReply::SetupDone(done) => Ok(done),
            other => Err(unexpected(other)),
        }
    }

    /// What marking a version of a repository with a tag would do. Without a
    /// name, the likeliest one is taken. Nothing is written.
    pub fn plan_version(&self, repository: &str, name: &str) -> Result<VersionPlan, ClientError> {
        let name = name.to_owned();
        match self.about_setup(repository, SetupAbout::PlanVersion { name })? {
            ServerReply::VersionPlan(plan) => Ok(*plan),
            other => Err(unexpected(other)),
        }
    }

    /// Marks a version as the user agreed to it. It can wait for another
    /// machine when it is sent.
    pub fn make_version(
        &self,
        repository: &str,
        made: VersionMade,
    ) -> Result<SetupDone, ClientError> {
        match self.about_setup(repository, SetupAbout::MakeVersion(made))? {
            ServerReply::SetupDone(done) => Ok(done),
            other => Err(unexpected(other)),
        }
    }

    fn about_setup(&self, repository: &str, about: SetupAbout) -> Result<ServerReply, ClientError> {
        self.inner.request(ClientRequest::Setup(SetupRequest {
            repository: repository.to_owned(),
            about,
        }))
    }

    /// Asks what the agents are doing (ADR 0067), without waiting: it comes as
    /// a [`ClientEvent::Activity`], once it is not what was `seen`, which is
    /// the number of the last one, or 0. One answer comes for each request;
    /// none from a daemon older than this client.
    pub fn next_activity(&self, seen: u64) -> Result<(), ClientError> {
        let id = self.inner.next_id();
        self.inner.wait_for(id, Waiter::Activity)?;
        let request = ClientRequest::NextActivity { seen };
        let sent = self.inner.send(id, request);
        sent.inspect_err(|_| self.inner.forget(id))
    }

    /// Commits files that [`Self::list_changes`] told of as not committed,
    /// as they are on the disk, and returns once they are (ADR 0060).
    /// Refused while an agent of that working tree is not at rest.
    pub fn commit_changes(&self, commit: CommitChanges) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::CommitChanges(commit))
    }

    /// Sends the branch of a worktree to the one of the same name on its
    /// remote, and returns once it is there. The worktree is given as for
    /// [`Self::list_changes`].
    pub fn push_branch(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::PushBranch {
            repository: repository.to_owned(),
            name: name.to_owned(),
            commit: String::new(),
        })
    }

    /// The same up to `commit` alone, which was looked at: returns how many
    /// commits the branch has since, which stay here. Refused when it no
    /// longer has that one.
    pub fn push_commit(
        &self,
        repository: &str,
        name: &str,
        commit: &str,
    ) -> Result<u64, ClientError> {
        let request = ClientRequest::PushBranch {
            repository: repository.to_owned(),
            name: name.to_owned(),
            commit: commit.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Pushed { left } => Ok(left),
            // From a daemon that pushes all of it.
            ServerReply::Ok => Ok(0),
            other => Err(unexpected(other)),
        }
    }

    /// Brings a worktree forward to the branch of the same name on its
    /// remote, as of the last time that one was heard of.
    pub fn pull_branch(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::PullBranch {
            repository: repository.to_owned(),
            name: name.to_owned(),
        })
    }

    /// Asks the remotes of a repository what they have, or of every one when
    /// `repository` is empty. With `unless_within`, those that were asked
    /// less than that ago are left alone, and one that does not answer is
    /// no error; without, a user asks.
    pub fn fetch_remotes(
        &self,
        repository: &str,
        unless_within: Option<Duration>,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::FetchRemotes {
            repository: repository.to_owned(),
            unless_within_seconds: unless_within.map_or(0, |age| age.as_secs().max(1)),
        })
    }

    /// Where the main branch of every repository of the daemon is (ADR
    /// 0053). With `follow`, [`ClientEvent::MainsChanged`] tells when one
    /// moves, from then on.
    pub fn list_mains(&self, follow: bool) -> Result<Vec<MainBranch>, ClientError> {
        match self.inner.request(ClientRequest::ListMains { follow })? {
            ServerReply::Mains(mains) => Ok(mains),
            other => Err(unexpected(other)),
        }
    }

    /// Brings the main branch that the paired computer called `computer` has
    /// of a repository into the one of the daemon (ADR 0053). An agent is
    /// started when the two conflict.
    pub fn join_main(
        &self,
        repository: &str,
        computer: &str,
        start: StartSession,
    ) -> Result<JoinedMain, ClientError> {
        let request = ClientRequest::JoinMain {
            repository: repository.to_owned(),
            computer: computer.to_owned(),
            start,
        };
        match self.inner.request(request)? {
            ServerReply::Note(done) => Ok(JoinedMain::Said(done)),
            ServerReply::Ok => Ok(JoinedMain::UnderTest),
            ServerReply::Session(session) => Ok(JoinedMain::ToAgent(session)),
            other => Err(unexpected(other)),
        }
    }

    /// The lines of a file [`Self::list_changes`] told of, or as many as the
    /// daemon sends at once.
    pub fn read_change(&self, read: ReadChange) -> Result<ChangedLines, ClientError> {
        match self.inner.request(ClientRequest::ReadChange(read))? {
            ServerReply::ChangedLines(lines) => Ok(lines),
            other => Err(unexpected(other)),
        }
    }

    /// What a merge or a push of a worktree would add that should perhaps not
    /// leave the computer: it can take seconds, and is given up after a
    /// while. A daemon older than this client does not know of it
    /// ([`ClientError::is_unsupported`]).
    pub fn look_for_leaks(&self, look: LookForLeaks) -> Result<Leaks, ClientError> {
        match self.inner.request(ClientRequest::LookForLeaks(look))? {
            ServerReply::Leaks(leaks) => Ok(leaks),
            other => Err(unexpected(other)),
        }
    }

    /// Has them looked for in a repository, given by its name or a path
    /// inside it, or in all of them when it is empty; or not.
    pub fn set_leaks(&self, repository: &str, on: bool) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::SetLeaks {
            repository: repository.to_owned(),
            on,
        })
    }

    /// How they are looked for on the computer of the daemon.
    pub fn leak_settings(&self) -> Result<LeakSettings, ClientError> {
        match self.inner.request(ClientRequest::ReadLeakSettings)? {
            ServerReply::LeakSettings(settings) => Ok(settings),
            other => Err(unexpected(other)),
        }
    }

    /// A picture of the window the daemon drew for a review in words, as
    /// it was written: a PNG.
    pub fn read_picture(&self, read: ReadPicture) -> Result<Vec<u8>, ClientError> {
        match self.inner.request(ClientRequest::ReadPicture(read))? {
            ServerReply::Picture(png) => Ok(png),
            other => Err(unexpected(other)),
        }
    }

    /// Hands a message of the user to the agent of a session, as if they had
    /// typed it there: `words`, which say what they ask for on one line, and
    /// what goes with them. Refused while the agent works or waits for an
    /// answer, and for an agent that cannot be told
    /// ([`AgentInfo::can_be_told`]). That it was sent does not tell that
    /// the agent took it in: its status does.
    pub fn tell_agent(
        &self,
        session: &SessionId,
        words: &str,
        besides: &str,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::TellAgent {
            session: session.clone(),
            words: words.to_owned(),
            besides: besides.to_owned(),
        })
    }

    /// Says that the work of the worktree `directory` is in, as it is
    /// committed at this moment, is ready to be merged into what the main
    /// working tree has checked out. `summary` says what was done, or
    /// nothing, and `session` where it is said, if in one. Refused when it
    /// cannot be merged as it is.
    pub fn mark_ready(
        &self,
        directory: &str,
        summary: &str,
        session: Option<SessionId>,
    ) -> Result<Comparison, ClientError> {
        self.mark_ready_with(directory, summary, session, Vec::new(), Card::default())
    }

    /// [`Self::mark_ready`], with why blocking points of the review before
    /// were not corrected (ADR 0058), and what its author says of it besides
    /// its line (ADR 0059).
    pub fn mark_ready_with(
        &self,
        directory: &str,
        summary: &str,
        session: Option<SessionId>,
        answers: Vec<PointAnswer>,
        card: Card,
    ) -> Result<Comparison, ClientError> {
        let request = ClientRequest::MarkReady {
            directory: directory.to_owned(),
            summary: summary.to_owned(),
            session,
            answers,
            card,
        };
        match self.inner.request(request)? {
            ServerReply::Comparison(comparison) => Ok(comparison),
            other => Err(unexpected(other)),
        }
    }

    /// Passes a request of the user on, from the agent of the session `from`
    /// to that of `to`, which is given it once it is at rest. With
    /// `at_once`, one that is at work is given it after the step it is at.
    /// Returns once the daemon holds it.
    pub fn hand_over(
        &self,
        from: &SessionId,
        to: &SessionId,
        summary: &str,
        message: &str,
        at_once: bool,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::HandOver {
            from: from.clone(),
            to: to.clone(),
            summary: summary.to_owned(),
            message: message.to_owned(),
            at_once,
        })
    }

    /// Forgets a request that was handed over. With `withdraw`, only if it
    /// was not written: it is refused otherwise.
    pub fn end_handover(&self, id: u64, withdraw: bool) -> Result<(), ClientError> {
        self.inner
            .request_ok(ClientRequest::EndHandover { id, withdraw })
    }

    /// Proposes to the user to start a session in a worktree, from the
    /// session `session`. The daemon gives the proposal its identifier.
    pub fn propose(&self, session: &SessionId, proposal: Proposal) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::Propose {
            session: session.clone(),
            proposal,
        })
    }

    /// Forgets what an agent proposed, and tells the agent so, with the
    /// `reason` of the user, which can be empty. It is started with
    /// [`CreateSession::proposal`].
    pub fn dismiss_proposal(&self, id: u64, reason: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::DismissProposal {
            id,
            reason: reason.to_owned(),
            started: false,
        })
    }

    /// Says that what an agent proposed is about to be started on another
    /// computer, or, without `held`, that it was not after all. Refused when
    /// somebody starts it already. A daemon from before does not know of it
    /// ([`ClientError::is_unsupported`]), and nothing is lost by that but what
    /// this is for: nobody starts it or has it go away meanwhile.
    pub fn hold_proposal(&self, id: u64, held: bool) -> Result<(), ClientError> {
        self.inner
            .request_ok(ClientRequest::HoldProposal { id, held })
    }

    /// Forgets what an agent proposed, which was started on another
    /// computer: its agent is told nothing. A daemon from before tells it
    /// that it was dismissed: it is given what really happened as the reason.
    pub fn started_elsewhere(&self, id: u64) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::DismissProposal {
            id,
            reason: "It was started, on another computer: another agent does it there.".to_owned(),
            started: true,
        })
    }

    /// What agents ask the user and what the user follows, with what is kept
    /// of what is over. [`ClientEvent::QuestionsChanged`] tells when to ask
    /// again.
    pub fn list_questions(&self) -> Result<QuestionList, ClientError> {
        match self.about_questions(QuestionRequest::List)? {
            ServerReply::Questions(list) => Ok(list),
            other => Err(unexpected(other)),
        }
    }

    /// Asks the user something, for the agent of `session`. Returns the
    /// number of the question, once it is on disk: the answer comes to that
    /// agent as a message.
    pub fn ask(&self, session: &SessionId, ask: Ask) -> Result<u64, ClientError> {
        let request = QuestionRequest::Ask {
            session: session.clone(),
            ask,
        };
        match self.about_questions(request)? {
            ServerReply::Number(number) => Ok(number),
            other => Err(unexpected(other)),
        }
    }

    /// Answers a question, for the agent of the session `to` to be given it
    /// once it is at rest, or for the user to pass it on by themselves.
    /// Returns once it is on disk.
    pub fn answer(
        &self,
        id: u64,
        answers: Vec<QueryAnswer>,
        to: Option<SessionId>,
    ) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::Answer { id, answers, to })
    }

    /// Gives the answer of the user to something that is written in the files
    /// of a repository: the agent it is for has it once it is at rest.
    /// Returns once it is on disk, with the number of the answer.
    pub fn decide(&self, answer: AnswerDecision) -> Result<u64, ClientError> {
        match self.about_questions(QuestionRequest::Decide(Box::new(answer)))? {
            ServerReply::Number(number) => Ok(number),
            other => Err(unexpected(other)),
        }
    }

    /// Takes back such an answer, which its agent was not given yet.
    pub fn take_back_decision(&self, id: u64) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::TakeBackDecision(id))
    }

    /// Says what the user answered in the terminal of `session` to what its
    /// agent asked.
    pub fn answered_in_terminal(
        &self,
        session: &SessionId,
        id: u64,
        answer: &str,
    ) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::AnsweredInTerminal {
            session: session.clone(),
            id,
            answer: answer.to_owned(),
        })
    }

    /// Takes back, for the agent of `session`, a question it asked and that
    /// is not answered, for `reason`. Returns once it is on disk.
    pub fn withdraw_question(
        &self,
        session: &SessionId,
        id: u64,
        reason: &str,
    ) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::Withdraw {
            session: session.clone(),
            id,
            reason: reason.to_owned(),
        })
    }

    /// Takes the answer to a question back, puts the question away without
    /// one, or brings it back.
    pub fn change_question(&self, id: u64, change: QuestionChange) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::Change { id, change })
    }

    /// The document that goes with a question, as it was when it was asked.
    pub fn read_document(&self, id: u64) -> Result<Document, ClientError> {
        match self.about_questions(QuestionRequest::ReadDocument(id))? {
            ServerReply::Document(document) => Ok(document),
            other => Err(unexpected(other)),
        }
    }

    /// Writes down something to come back to: about the repository of
    /// `session`, or else about `repository`.
    pub fn follow(
        &self,
        session: Option<SessionId>,
        repository: &str,
        text: &str,
    ) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::Follow {
            session,
            repository: repository.to_owned(),
            text: text.to_owned(),
        })
    }

    /// Says that something to come back to is done, or is not after all.
    pub fn tick_follow_up(&self, id: u64, done: bool) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::TickFollowUp { id, done })
    }

    /// Gives the user of `session` a sheet to read beside its terminal
    /// (ADR 0049). Returns its number once it is on disk.
    pub fn tell(&self, session: &SessionId, tell: Tell) -> Result<u64, ClientError> {
        let request = QuestionRequest::Tell {
            session: session.clone(),
            tell,
        };
        match self.about_questions(request)? {
            ServerReply::Number(number) => Ok(number),
            other => Err(unexpected(other)),
        }
    }

    /// Says that the user had these sheets on the screen.
    pub fn seen_sheets(&self, ids: Vec<u64>) -> Result<(), ClientError> {
        self.change_questions(QuestionRequest::Seen(ids))
    }

    fn about_questions(&self, request: QuestionRequest) -> Result<ServerReply, ClientError> {
        self.inner.request(ClientRequest::Questions(request))
    }

    fn change_questions(&self, request: QuestionRequest) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::Questions(request))
    }

    /// Merges a worktree that is ready into what the main working tree of
    /// its repository has checked out, and removes it with the sessions in
    /// `close`: only for a user who asked for it. `head` is the commit they
    /// agreed to. When it is refused before the merge, nothing changed; an
    /// error says so when it was merged and could not be removed. The
    /// branch is as for [`Self::remove_worktree`].
    pub fn merge_worktree(
        &self,
        repository: &str,
        name: &str,
        head: &str,
        close: &[SessionId],
        delete_branch: bool,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::MergeWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
            head: head.to_owned(),
            close: close.to_vec(),
            delete_branch,
        })
    }

    /// Which of these worktrees of a repository, by its name, can be merged
    /// at once, in this order (ADR 0044).
    pub fn try_together(
        &self,
        repository: &str,
        candidates: &[Candidate],
    ) -> Result<Combination, ClientError> {
        let asked = TogetherRequest::Try(candidates.to_vec());
        match self.inner.request(together(repository, asked))? {
            ServerReply::Combination(combination) => Ok(combination),
            other => Err(unexpected(other)),
        }
    }

    /// Asks for something about the worktrees of a repository that are merged
    /// at once, and returns once it is on its way: what comes of it is in
    /// [`WorktreeInfo::together`]. Returns the session that was started for it,
    /// if one was that the user can talk to.
    pub fn together(
        &self,
        repository: &str,
        asked: TogetherRequest,
    ) -> Result<Option<SessionInfo>, ClientError> {
        match self.inner.request(together(repository, asked))? {
            ServerReply::Ok => Ok(None),
            ServerReply::Session(session) => Ok(Some(*session)),
            other => Err(unexpected(other)),
        }
    }

    /// Has an agent write the script that runs the tests of a repository, in
    /// a worktree of its own.
    pub fn write_check(
        &self,
        repository: &str,
        start: StartSession,
    ) -> Result<SessionInfo, ClientError> {
        let asked = TogetherRequest::WriteCheck(start);
        match self.inner.request(together(repository, asked))? {
            ServerReply::Session(session) => Ok(*session),
            other => Err(unexpected(other)),
        }
    }

    /// Takes back that the worktree `directory` is in is ready to be
    /// merged.
    pub fn unmark_ready(&self, directory: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::UnmarkReady {
            directory: directory.to_owned(),
        })
    }

    /// Has the agent of a worktree that was ready, and that a merge made
    /// late, asked to take in what the main working tree has, when it is
    /// its turn. One whose agent was asked already is asked again.
    pub fn update_worktree(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::UpdateWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
        })
    }

    /// Takes a worktree out of the line of those to update, or all those of
    /// the repository when `name` is empty. What was asked already goes on.
    pub fn leave_worktree(&self, repository: &str, name: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::LeaveWorktree {
            repository: repository.to_owned(),
            name: name.to_owned(),
        })
    }

    /// Gives the branch a worktree has checked out another name. The
    /// worktree is given by the name of its repository, or an absolute path
    /// inside it, and by its own name, which it keeps.
    pub fn rename_branch(
        &self,
        repository: &str,
        worktree: &str,
        branch: &str,
    ) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::RenameBranch {
            repository: repository.to_owned(),
            worktree: worktree.to_owned(),
            branch: branch.to_owned(),
        })
    }

    /// The agents that can be started by their name, each with whether its
    /// program is in one of the directories `path` lists, as `PATH` does,
    /// and whether the user wants it offered. Without `path`, the `PATH`
    /// of the daemon.
    pub fn list_agents(&self, path: &str) -> Result<Vec<AgentInfo>, ClientError> {
        let request = ClientRequest::ListAgents {
            path: path.to_owned(),
        };
        match self.inner.request(request)? {
            ServerReply::Agents(agents) => Ok(agents),
            other => Err(unexpected(other)),
        }
    }

    /// What the agents last said of the limits of their accounts, one for
    /// each agent that said any (ADR 0048). A daemon that does not know of
    /// them refuses to say.
    pub fn list_usage(&self) -> Result<Vec<Usage>, ClientError> {
        match self.inner.request(ClientRequest::ListUsage)? {
            ServerReply::Usage(usage) => Ok(usage),
            other => Err(unexpected(other)),
        }
    }

    /// Chooses the agents that are offered, by their names, and the one
    /// that is started where no choice is given: one of those, or nothing
    /// for none.
    pub fn set_agents(&self, offered: &[String], preferred: &str) -> Result<(), ClientError> {
        self.inner.request_ok(ClientRequest::SetAgents {
            offered: offered.to_vec(),
            preferred: preferred.to_owned(),
        })
    }

    /// Starts following the terminal of a session. `on_event` is called on a
    /// background thread: it must return quickly.
    ///
    /// A client has one terminal per session: attaching again to a session
    /// replaces the previous terminal, which stops receiving anything.
    pub fn attach(
        &self,
        session: &SessionId,
        on_event: impl Fn(RemoteEvent) + Send + Sync + 'static,
    ) -> Result<RemoteTerminal, ClientError> {
        // The terminal is made where the reply is read, not here once this
        // thread is woken: what the daemon says of the session right after
        // the reply, that its program exited for one, must find a terminal
        // to tell.
        let made = Arc::new(Mutex::new(None));
        let hook: ReplyHook = {
            let made = Arc::clone(&made);
            let on_event: Box<dyn Fn(RemoteEvent) + Send + Sync> = Box::new(on_event);
            Box::new(move |client, reply| {
                if let ServerReply::Session(info) = reply {
                    *made.lock() = Some(RemoteTerminal::new(client, (**info).clone(), on_event));
                }
            })
        };
        let reply = self
            .inner
            .request_with(ClientRequest::Attach(session.clone()), Some(hook))?;
        let terminal = made.lock().take();
        match terminal {
            Some(terminal) => {
                // Before the first frame is asked for, which has them then.
                let palette = self.inner.palette.lock().clone();
                if let Some(palette) = palette {
                    self.inner.notify(ClientRequest::SetPalette {
                        session: session.clone(),
                        palette,
                    });
                }
                // The first frame, or what was said, is on its way before
                // anyone draws.
                terminal.request_first();
                Ok(terminal)
            }
            None => Err(unexpected(reply)),
        }
    }

    /// Closes the connection. Sessions keep running; terminals stop.
    pub fn close(&self) {
        let _ = self.inner.stream.shutdown(Shutdown::Both);
    }
}

impl Inner {
    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Sends a request and waits for its reply.
    pub(crate) fn request(&self, request: ClientRequest) -> Result<ServerReply, ClientError> {
        self.request_with(request, None)
    }

    /// Sends a request and waits for its reply, which `hook` sees first.
    fn request_with(
        &self,
        request: ClientRequest,
        hook: Option<ReplyHook>,
    ) -> Result<ServerReply, ClientError> {
        let id = self.next_id();
        let (reply, replied) = mpsc::sync_channel(1);
        self.wait_for(id, Waiter::Caller(reply, hook))?;
        if let Err(error) = self.send(id, request) {
            self.forget(id);
            return Err(error);
        }
        match replied.recv() {
            Ok(Ok(ServerReply::Error(error))) => Err(self.refused(error)),
            Ok(reply) => reply,
            // The reading thread ended without answering.
            Err(_) => Err(ClientError::Disconnected),
        }
    }

    pub(crate) fn refused(&self, reply: ErrorReply) -> ClientError {
        match &self.computer {
            Some(computer) if reply.code == ErrorCode::Unsupported => {
                let there = software::Release::of(&self.daemon);
                ClientError::UnknownThere {
                    computer: computer.clone(),
                    there: software::Release::in_words(&self.daemon),
                    update: there.map_or("update it there", |there| {
                        there.what_to_update(software::Version::HERE)
                    }),
                }
            }
            _ => ClientError::Refused(reply),
        }
    }

    fn request_ok(&self, request: ClientRequest) -> Result<(), ClientError> {
        match self.request(request)? {
            ServerReply::Ok => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// Sends a request whose reply goes to `waiter`.
    pub(crate) fn request_for_terminal(
        &self,
        request: ClientRequest,
        terminal: Weak<Shared>,
    ) -> Result<(), ClientError> {
        let id = self.next_id();
        self.wait_for(id, Waiter::Terminal(terminal))?;
        self.send(id, request).inspect_err(|_| self.forget(id))
    }

    /// The same, for what is new in a conversation.
    pub(crate) fn request_for_conversation(
        &self,
        request: ClientRequest,
        terminal: Weak<Shared>,
    ) -> Result<(), ClientError> {
        let id = self.next_id();
        self.wait_for(id, Waiter::Conversation(terminal))?;
        self.send(id, request).inspect_err(|_| self.forget(id))
    }

    /// Sends a request that expects no reply.
    pub(crate) fn notify(&self, request: ClientRequest) {
        // A failure means the connection is lost, which is reported as such.
        let _ = self.send(0, request);
    }

    fn send(&self, id: u64, request: ClientRequest) -> Result<(), ClientError> {
        self.sender
            .lock()
            .send(&ClientMessage { id, request })
            .map_err(|_| ClientError::Disconnected)
    }

    fn wait_for(&self, id: u64, waiter: Waiter) -> Result<(), ClientError> {
        match &mut *self.waiting.lock() {
            Some(waiting) => {
                waiting.insert(id, waiter);
                Ok(())
            }
            None => Err(ClientError::Disconnected),
        }
    }

    fn forget(&self, id: u64) {
        if let Some(waiting) = &mut *self.waiting.lock() {
            waiting.remove(&id);
        }
    }

    pub(crate) fn register(&self, session: SessionId, terminal: &Arc<Shared>) {
        self.terminals
            .lock()
            .insert(session, Arc::downgrade(terminal));
    }

    /// Forgets a terminal, unless another one took its place meanwhile.
    pub(crate) fn unregister(&self, session: &SessionId, terminal: &Arc<Shared>) -> bool {
        let mut terminals = self.terminals.lock();
        let is_current = terminals
            .get(session)
            .is_some_and(|current| std::ptr::eq(current.as_ptr(), Arc::as_ptr(terminal)));
        if is_current {
            terminals.remove(session);
        }
        is_current
    }

    fn terminal(&self, session: &SessionId) -> Option<Arc<Shared>> {
        self.terminals.lock().get(session)?.upgrade()
    }

    fn handle(self: &Arc<Self>, message: ServerMessage) {
        match message {
            ServerMessage::Reply { to, reply } => {
                let waiter = match &mut *self.waiting.lock() {
                    Some(waiting) => waiting.remove(&to),
                    None => None,
                };
                match waiter {
                    Some(Waiter::Caller(caller, hook)) => {
                        if let Some(hook) = hook {
                            hook(self, &reply);
                        }
                        let _ = caller.send(Ok(reply));
                    }
                    Some(Waiter::Terminal(terminal)) => {
                        if let Some(terminal) = terminal.upgrade() {
                            terminal.frame_arrived(reply);
                        }
                    }
                    Some(Waiter::Conversation(terminal)) => {
                        if let Some(terminal) = terminal.upgrade() {
                            terminal.conversation_arrived(reply);
                        }
                    }
                    // An older daemon refuses: nothing is told, once.
                    Some(Waiter::Activity) => {
                        if let ServerReply::Activity(activity) = reply {
                            (self.on_event)(ClientEvent::Activity(activity));
                        }
                    }
                    None => log::debug!("a reply to request {to}, which nobody waits for"),
                }
            }
            ServerMessage::Event(event) => self.handle_event(event),
            // From a newer daemon: nothing this version can do with it.
            ServerMessage::Unknown => {}
        }
    }

    fn handle_event(&self, event: ServerEvent) {
        match event {
            ServerEvent::SessionAdded(info) => (self.on_event)(ClientEvent::SessionAdded(*info)),
            ServerEvent::SessionChanged(info) => {
                if let Some(terminal) = self.terminal(&info.id) {
                    terminal.session_changed(&info);
                }
                (self.on_event)(ClientEvent::SessionChanged(*info));
            }
            ServerEvent::SessionRemoved(session) => {
                if let Some(terminal) = self.terminal(&session) {
                    terminal.emit(RemoteEvent::Closed);
                }
                (self.on_event)(ClientEvent::SessionRemoved(session));
            }
            ServerEvent::Bell(session) => {
                if let Some(terminal) = self.terminal(&session) {
                    terminal.emit(RemoteEvent::Bell);
                }
            }
            ServerEvent::ClipboardStore { session, text } => {
                if let Some(terminal) = self.terminal(&session) {
                    terminal.emit(RemoteEvent::ClipboardStore(text));
                }
            }
            ServerEvent::WorktreesChanged => (self.on_event)(ClientEvent::WorktreesChanged),
            ServerEvent::AgentsChanged => (self.on_event)(ClientEvent::AgentsChanged),
            ServerEvent::QuestionsChanged => (self.on_event)(ClientEvent::QuestionsChanged),
            ServerEvent::UsageChanged => (self.on_event)(ClientEvent::UsageChanged),
            ServerEvent::MainsChanged(mains) => {
                (self.on_event)(ClientEvent::MainsChanged(mains));
            }
            ServerEvent::MergedTogether(merged) => {
                (self.on_event)(ClientEvent::MergedTogether(merged));
            }
            ServerEvent::Quitting => (self.on_event)(ClientEvent::Quitting),
        }
    }

    /// The connection is gone: nobody waits any longer, and everyone is told.
    fn disconnected(&self) {
        let waiting = self.waiting.lock().take().unwrap_or_default();
        for waiter in waiting.into_values() {
            if let Waiter::Caller(caller, _) = waiter {
                let _ = caller.send(Err(ClientError::Disconnected));
            }
        }
        let terminals: Vec<Arc<Shared>> = self
            .terminals
            .lock()
            .values()
            .filter_map(Weak::upgrade)
            .collect();
        for terminal in terminals {
            terminal.emit(RemoteEvent::Disconnected);
        }
        (self.on_event)(ClientEvent::Disconnected);
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Ends the reading thread.
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

pub(crate) fn unexpected(reply: ServerReply) -> ClientError {
    log::warn!("unexpected reply from the daemon: {reply:?}");
    ClientError::UnexpectedReply
}

/// Reads what the daemon sends until the connection ends.
fn read_loop(stream: UnixStream, inner: &Weak<Inner>) {
    let mut messages = Receiver::<_, ServerMessage>::new(BufReader::new(stream));
    loop {
        let message = messages.receive();
        let Some(inner) = inner.upgrade() else {
            return;
        };
        match message {
            Ok(message) => inner.handle(message),
            Err(error) => {
                if !matches!(error, ProtocolError::Closed) {
                    log::debug!("the connection to the daemon ended: {error}");
                }
                inner.disconnected();
                return;
            }
        }
    }
}

fn together(repository: &str, request: TogetherRequest) -> ClientRequest {
    ClientRequest::Together {
        repository: repository.to_owned(),
        request,
    }
}
