//! The messages of the two protocols, as the rest of the code base sees them.
//!
//! Each type converts to and from the type generated from the schema. The
//! conversion from the wire is where a message is checked: a session-scoped
//! request without a session, or a size that is not one, never gets further.
//!
//! Every enumeration of messages has an `Unknown` case. It is what a message
//! from a newer version decodes to when this version does not know it, so
//! that the receiver can say so instead of treating it as an error.

use std::fmt;

use gypaete_term::{GridSize, LineText, Palette, Rgb};

use crate::auto::{self, Auto, AutoRequest, ForeseenTopic};
use crate::changes::{
    ChangedLines, CommitChanges, ReadChange, WorktreeChanges, changes_from_wire, changes_to_wire,
    commit_from_wire, commit_to_wire, lines_from_wire, lines_to_wire, read_from_wire, read_to_wire,
};
use crate::conversation::{self, ConversationReply, ConversationRequest};
use crate::decisions::{self, DecisionList, ReadDecisionDocument};
use crate::forge::{
    self, CheckLog, Discussion, PullRequest, PullRequestDraft, PullRequestRequest,
    pull_request_from_wire, pull_request_to_wire,
};
use crate::frame::Frame;
use crate::framing::{ProtocolError, WireMessage};
use crate::leaks::{self, LeakSettings, Leaks, LookForLeaks};
use crate::lines::{self, ReadLines};
use crate::overview::{Overview, overview_from_wire, overview_to_wire};
use crate::pictures::{self, Pictures, ReadPicture};
use crate::questions::{self, Document, QuestionList, QuestionRequest};
use crate::review::{self, Card, PointAnswer, Review, ReviewNews, Verdict};
use crate::setup::{self, Setup, SetupDone, SetupRequest, VersionPlan};
use crate::together::{
    Combination, MergedTogether, Together, TogetherRequest, combination_from_wire,
    combination_to_wire, merged_from_wire, merged_to_wire, request_from_wire, request_to_wire,
    together_from_wire, together_to_wire,
};
use crate::usage::{Usage, usage_from_wire, usage_to_wire};
use crate::wire;

/// Identifies a session on one daemon.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    /// `None` when a signal ended the program, and when the exit code could
    /// not be read.
    pub code: Option<u32>,
}

/// What the agent in a session is doing, as the agent itself reported it.
/// Nothing is guessed from the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Status {
    /// Nothing was reported: a plain program, or an agent that says nothing.
    #[default]
    None,
    /// It is there, and nothing was asked of it yet.
    Idle,
    /// At work, or done with its turn while tasks it waits for still run in
    /// the background ([`SessionInfo::background_tasks`]).
    Working,
    /// It cannot go on without its user: a permission to give, a question to
    /// answer.
    Waiting,
    /// It finished what it was asked, and waits for the next request.
    Done,
}

impl Status {
    /// The word for the status in a list; empty for [`Status::None`].
    pub fn as_str(self) -> &'static str {
        match self {
            Status::None => "",
            Status::Idle => "idle",
            Status::Working => "working",
            Status::Waiting => "waiting",
            Status::Done => "done",
        }
    }
}

/// What an [`AgentEvent`] says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentEventKind {
    /// The agent is there and nothing was asked of it yet. Every wait is
    /// over.
    Started,
    /// It was given a request and works on it. Every wait is over.
    TurnStarted,
    /// It is at work, whatever started it. Waits are left as they are.
    Active,
    /// `key` cannot go on without the user.
    Blocked,
    /// What `key` waited for was given or refused.
    Unblocked,
    /// It finished its turn and waits for the next request, or for what it
    /// left in the background ([`AgentEvent::background_tasks`]). The waits
    /// of `key` are over.
    TurnEnded,
    /// The agent is gone: there is no status any more.
    Ended,
    /// A kind this version does not know.
    Unknown,
}

/// Something an agent reports about itself, through the hooks it runs. The
/// status of its session follows from the events received so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEvent {
    pub kind: AgentEventKind,
    /// A few words to show with the status this leads to; may be empty.
    pub detail: String,
    /// For a wait and for what ends it: who waits. Empty for the agent
    /// itself, something else for each of its sub-agents.
    pub key: String,
    /// How the agent itself names the conversation it is in, when it has
    /// such a name: what it is given to take the conversation up again, in
    /// a session that is started again. Empty when it gave none.
    pub conversation: String,
    /// For the end of a turn: how many tasks the agent left in the
    /// background and waits for. With any, it is not done: it goes on once
    /// they end, and `detail` says what they are.
    pub background_tasks: u32,
    /// The model the agent itself runs, by the name the agent gives it,
    /// such as `claude-opus-5-5`, when the event tells it. Empty when it
    /// does not, and for what a sub-agent does: that one may run another
    /// model.
    pub model: String,
    /// For the start of a turn: what its user typed, as the agent was
    /// given it. Empty when something else started the turn.
    pub prompt: String,
    /// For an agent at work: what it is doing, in a few words that hold
    /// nothing of what it is given (ADR 0067). Empty when it does not tell.
    pub doing: String,
}

impl AgentEvent {
    /// An event of the agent itself, with nothing to show.
    pub fn new(kind: AgentEventKind) -> Self {
        Self {
            kind,
            detail: String::new(),
            key: String::new(),
            conversation: String::new(),
            background_tasks: 0,
            model: String::new(),
            prompt: String::new(),
            doing: String::new(),
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub fn conversation(mut self, conversation: impl Into<String>) -> Self {
        self.conversation = conversation.into();
        self
    }

    pub fn background_tasks(mut self, count: u32) -> Self {
        self.background_tasks = count;
        self
    }

    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = prompt.into();
        self
    }

    pub fn doing(mut self, doing: impl Into<String>) -> Self {
        self.doing = doing.into();
        self
    }
}

/// What the agents that run are doing at the moment (ADR 0067).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    /// Tells it from any other: what the next request says was seen.
    pub number: u64,
    /// The agents that told something in the turn they are in.
    pub doing: Vec<(SessionId, String)>,
}

/// A session: one program running in a pseudo-terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    /// Label chosen when the session was created; may be empty.
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    /// When the program was started, in milliseconds since the Unix epoch.
    pub created_unix_ms: u64,
    pub size: GridSize,
    /// Window title set by the program; empty when it set none.
    pub title: String,
    /// `Some` once the program has exited. The session stays, with its last
    /// screen, until it is closed.
    pub exit: Option<Exit>,
    /// Process identifier of the program; 0 if unknown.
    pub pid: u32,
    /// The agent the program is, such as `claude`; empty for a plain
    /// program.
    pub agent: String,
    pub status: Status,
    /// A few words that came with the status, such as the permission the
    /// agent waits for; may be empty.
    pub status_detail: String,
    /// When the status or its detail last changed, in milliseconds since the
    /// Unix epoch; 0 when nothing was ever reported.
    pub status_unix_ms: u64,
    /// The agent ended its turn, and so many tasks it left in the background
    /// still run: it goes on once they end. Its status is
    /// [`Status::Working`] meanwhile, and it can be told something
    /// ([`SessionInfo::is_at_rest`]). 0 in every other case.
    pub background_tasks: u32,
    /// The model the agent last said it runs, by the name the agent gives
    /// it, such as `claude-opus-5-5`: what it was asked for, made precise
    /// by the agent. Empty while it said none, for a plain program, and
    /// from a host too old to tell.
    pub model: String,
    /// The repository the session was started in, by its name; empty
    /// outside the repositories the daemon knows.
    pub repository: String,
    /// The worktree of that repository it was started in, by its name;
    /// empty in the main working tree.
    pub worktree: String,
    /// The host of the session is another build of its program than the
    /// daemon, or told the daemon none: it is then too old to tell. A host
    /// stays the build it was started as until its session ends, so what
    /// was changed in the host since is not in that session.
    ///
    /// Said by the daemon, which knows both builds. Always `false` from a
    /// daemon that has no build of its own to compare with.
    pub host_is_another_build: bool,
    /// No program runs in the session: it was stopped with everything
    /// else, by a restart of the machine, or its host was lost. The daemon
    /// kept what it was started with, and starts it again when asked
    /// ([`ClientRequest::StartSession`]). Meanwhile it has no terminal to
    /// attach to, no process and no status, and its size says nothing.
    pub stopped: bool,
    /// The sessions its agent proposed to start, which the user neither
    /// started nor dismissed. Said by the daemon.
    pub proposals: Vec<Proposal>,
    /// The requests its agent passed on to that of another session, until
    /// the user is done with them, and those that its own agent is still to
    /// be given. Said by the daemon.
    pub handovers: Vec<Handover>,
    /// Whether it is the reviewer of its worktree, or how the review of the
    /// work of its agent goes (ADR 0058). Said by the daemon.
    pub review: Option<SessionReview>,
    /// The agent runs without its terminal (ADR 0072): what is said and done
    /// is asked for with [`ClientRequest::Conversation`].
    pub conversation: bool,
}

/// What a session has to do with the review of a worktree (ADR 0058).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionReview {
    /// It is the reviewer of its worktree, not its agent: what is said of
    /// that agent is not said of it.
    Reviewer,
    /// The work of its agent is reviewed.
    Author(ReviewNews),
}

impl SessionInfo {
    /// Whether it is the reviewer of its worktree (ADR 0058).
    pub fn is_reviewer(&self) -> bool {
        self.review == Some(SessionReview::Reviewer)
    }

    /// What there is to tell of the review of the work of its agent.
    pub fn review_news(&self) -> Option<&ReviewNews> {
        match &self.review {
            Some(SessionReview::Author(news)) => Some(news),
            _ => None,
        }
    }

    /// Whether the agent is between two turns, and would take what it is
    /// told now for its next request. It can still have tasks in the
    /// background, and is then not done.
    pub fn is_at_rest(&self) -> bool {
        match self.status {
            Status::Idle | Status::Done => true,
            Status::Working => self.background_tasks > 0,
            Status::None | Status::Waiting => false,
        }
    }
}

/// A request of the user that the agent of one session passes on to that of
/// another, which works on its subject already (ADR 0038).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handover {
    /// Given by the daemon: no two have the same.
    pub id: u64,
    /// The session it comes from.
    pub from: SessionId,
    /// The session of the agent it is for.
    pub to: SessionId,
    /// The worktree of [`Self::from`], as it was called then. Empty for the
    /// main working tree.
    pub from_worktree: String,
    /// The same of [`Self::to`].
    pub to_worktree: String,
    /// What it is about, in one line.
    pub summary: String,
    /// What the other agent is asked.
    pub message: String,
    /// It is given after the step that agent is at, when it is at work.
    pub at_once: bool,
    pub step: HandoverStep,
}

/// How far a [`Handover`] is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HandoverStep {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    /// It is not written yet, for this reason.
    Held(String),
    /// It was written in the terminal of the agent it is for.
    Given,
    /// It never will be, for this reason.
    Lost(String),
}

/// A session an agent proposes to start (ADR 0031), for something that has
/// nothing to do with what it works on: in a new worktree, or in one that is
/// there and has no agent (ADR 0038). Nothing starts until the user says so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proposal {
    /// Given by the daemon: no two have the same.
    pub id: u64,
    /// What to call the worktree and its branch.
    pub name: String,
    /// What it is about, in one line.
    pub summary: String,
    /// What the new agent is asked: all it is told.
    pub message: String,
    /// The agent that is started, by its name. Empty in a request that says
    /// none: the daemon then takes the one that proposes.
    pub agent: String,
    /// The model it is started with. Empty: the default of the agent.
    pub model: String,
    /// The effort it is started with. Empty: the default of the agent.
    pub effort: String,
    /// The worktree to start it in, by its name, when it is there already:
    /// [`Self::name`] is then the same. Empty for a new one.
    pub worktree: String,
    /// The worktree of the session it was proposed from, once that session
    /// is closed and it waits in the main working tree. Empty otherwise.
    pub from_worktree: String,
    /// The topic of the repository it is for, by its name. Empty for none: a
    /// request that says none is for the topic that has the name of the
    /// worktree, if there is one. It is refused while somebody is on that
    /// topic.
    pub topic: String,
    /// It is for that topic all the same, beside whoever is on it.
    pub beside: bool,
    /// Said by the daemon: who is on that topic, in a few words for a person.
    /// Empty when nobody is.
    pub taken_by: String,
}

/// A coding agent that can be started by its name: one of the programs
/// Gypaete knows of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentInfo {
    /// What it is called in a request, such as `claude`.
    pub name: String,
    /// What it is called for a person to read, such as `Claude Code`.
    pub label: String,
    /// The program that starts it: where it was found, when it is
    /// installed, and else its name.
    pub program: String,
    /// The program was found where [`ClientRequest::ListAgents`] said to
    /// look.
    pub installed: bool,
    /// It is offered where something is started. Until the user chooses,
    /// every agent that is installed is.
    pub offered: bool,
    /// It is the one started where no choice is given. At most one is.
    pub preferred: bool,
    /// Gypaete is told what it does: its status is shown, and it takes its
    /// conversation up again in a session that was stopped.
    pub reports_status: bool,
    /// It can be handed a message of the user
    /// ([`ClientRequest::TellAgent`]).
    pub can_be_told: bool,
    /// The models to choose from where it is started on a first message.
    /// None when they are not known.
    pub models: Vec<AgentModel>,
    /// It can be started on a first message: a session can be proposed for
    /// it.
    pub takes_a_request: bool,
    /// It can run without its terminal ([`CreateSession::conversation`]).
    pub converses: bool,
}

/// A model of an agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentModel {
    /// What the agent calls it.
    pub name: String,
    /// What it is called for a person to read.
    pub label: String,
    /// What it is for, in a few words. Empty when it is not known.
    pub about: String,
    /// Its efforts, from the least. Empty when it has none.
    pub efforts: Vec<String>,
    /// The one it has where none is given.
    pub usual_effort: String,
}

/// What an agent runs with (ADR 0042). An empty model or effort is the
/// default one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentChoice {
    /// [`AgentInfo::name`].
    pub agent: String,
    pub model: String,
    pub effort: String,
}

/// A git repository the daemon was told about: it can create worktrees of
/// it, and tells which sessions work in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryInfo {
    /// What it is called on this daemon, where no two have the same name.
    pub name: String,
    /// Where its main working tree is.
    pub path: String,
    /// The work of its worktrees is reviewed when it is ready (ADR 0058).
    pub review: bool,
    /// The commits without a parent that its main branch goes back to: one,
    /// unless its history merged others. A repository of another computer
    /// with one of them is the same repository (ADR 0052). Empty while it
    /// has no commit, and from a daemon that does not tell them.
    pub first_commits: Vec<String>,
    /// The work of its worktrees is merged by pull request (ADR 0065).
    pub pull_requests: bool,
}

/// One working tree of a repository, as git describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeInfo {
    /// The name of its repository.
    pub repository: String,
    /// What it is called: the name of its directory. Empty for the main
    /// working tree.
    pub name: String,
    pub path: String,
    /// The branch it has checked out; empty when it is on none.
    pub branch: String,
    /// The commit it has checked out; empty when unknown.
    pub head: String,
    /// Protected against removal, with `git worktree lock`.
    pub locked: bool,
    /// Git does not find it any more: its directory is gone. For the main
    /// working tree, the repository itself can no longer be read.
    pub missing: bool,
    /// Its work was said to be ready to be merged. `None` when it was not,
    /// and when what it holds is no longer what was said to be ready.
    pub readiness: Option<Readiness>,
    /// Where it is in the line of those that were ready and that a merge
    /// made late. `None` when it is in none, and once it is ready again.
    pub update: Option<Update>,
    /// The branch it is pushed to. `None` when it is on no branch, and when
    /// nothing says which remote its branch goes to.
    pub remote: Option<RemoteBranch>,
    /// Set for the folder where worktrees are put together before they are
    /// merged at once, which is the work of nobody.
    pub together: Option<Together>,
    /// The work of the worktrees of its repository is reviewed when it is
    /// ready (ADR 0058), as it is unless its user chose otherwise.
    pub reviewed: bool,
    /// For the main working tree: what was proposed from sessions of the
    /// repository that were closed since, and waits for the user there (ADR
    /// 0061). Empty for the others, and from a daemon of before.
    pub proposals: Vec<Proposal>,
    /// Whether what a merge or a push of its repository would add is looked
    /// at for what should not leave the computer, as its user chose. `None`
    /// from a daemon that does not know of it.
    pub leaks: Option<bool>,
    /// For the main working tree: the main branch of each paired computer
    /// that has commits it lacks, or that could not be followed (ADR 0053).
    /// Empty for the others, and from a daemon of before.
    pub mains: Vec<OtherMain>,
    /// The pull request of its branch, as of the last time the forge was
    /// asked. `None` when it has none, and when the forge was not asked.
    pub pull_request: Option<PullRequest>,
    /// For the main working tree: its auto-mode (ADR 0070). `None` for the
    /// others, and from a daemon that has none.
    pub auto: Option<Auto>,
    /// The work of the worktrees of its repository is merged by pull request,
    /// as its user chose (ADR 0065): [`ClientRequest::MergeWorktree`] has the
    /// forge do it.
    pub by_pull_request: bool,
    /// What is left there, whoever worked in it. `None` for the main working
    /// tree, where nothing was done yet, for one that is locked, and when it
    /// cannot be told.
    pub remains: Option<Remains>,
    /// The topic an agent was last started on there, by its name. Empty when
    /// none was, and from a daemon of before. What the files of the topics
    /// say of its branch comes first.
    pub topic: String,
}

/// What is left in a worktree, as found when it was listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remains {
    /// How many commits it has that the main working tree does not.
    pub commits: u64,
    /// How many files hold what is not committed, or are not tracked.
    pub files: u64,
    /// When something last changed there. 0 when unknown.
    pub changed_unix_ms: u64,
    /// It changed too short a while ago to take it that nobody is at work.
    pub lately: bool,
    /// What runs there. An agent whose own folder is another one is not seen.
    pub programs: Vec<ProgramThere>,
}

impl Remains {
    /// Whether the main working tree has all that was done there: nothing
    /// would be lost with it.
    pub fn is_finished(&self) -> bool {
        self.commits == 0 && self.files == 0
    }
}

/// A program that runs in a worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramThere {
    pub name: String,
    /// The session of Gypaete it was started from, which can be one of
    /// another worktree. `None` when it was started elsewhere.
    pub session: Option<SessionId>,
}

/// The main branch of the same repository on a paired computer, as of the
/// last time it was fetched (ADR 0053).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtherMain {
    /// The name this computer gave the other one.
    pub computer: String,
    /// How many commits the main branch here has that it lacks.
    pub ahead: u64,
    /// How many commits it has that the main branch here lacks.
    pub behind: u64,
    /// Why it could not be fetched, or why the main branch here was not
    /// brought forward to it; empty when nothing went wrong.
    pub trouble: String,
}

impl OtherMain {
    /// Whether each of the two has commits the other lacks: they are joined
    /// on request only.
    pub fn has_parted(&self) -> bool {
        self.ahead > 0 && self.behind > 0
    }
}

/// The branch that the main working tree of a repository has checked out:
/// what a paired computer follows (ADR 0053).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MainBranch {
    /// The name of the repository on the daemon that tells it.
    pub repository: String,
    /// Where its main working tree is.
    pub path: String,
    /// Empty when it is on no branch.
    pub branch: String,
    /// The commit it has; empty while it has none.
    pub head: String,
    /// [`RepositoryInfo::first_commits`].
    pub first_commits: Vec<String>,
}

/// The branch of a remote that has the name of a local one, as of the last
/// time the remote was heard of (ADR 0035).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteBranch {
    /// The name of the remote, such as `origin`.
    pub remote: String,
    /// The remote has such a branch. The counts are zero when it does not.
    pub exists: bool,
    /// How many commits the worktree has that it does not.
    pub ahead: u64,
    /// How many commits it has that the worktree does not.
    pub behind: u64,
    /// Why the remotes of the repository could not be asked the last time
    /// they were; empty when they answered, or were not asked yet.
    pub trouble: String,
}

impl RemoteBranch {
    /// Whether a push would send something, and would not be refused for
    /// what the remote has.
    pub fn can_be_pushed(&self) -> bool {
        self.behind == 0 && (self.ahead > 0 || !self.exists)
    }

    /// Whether the worktree can be brought forward to it.
    pub fn can_be_pulled(&self) -> bool {
        self.behind > 0 && self.ahead == 0
    }
}

/// What becomes of a worktree that was ready to be merged and that a merge
/// made late (ADR 0033): its agent is asked to take in what the main working
/// tree has, one worktree of a repository at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub step: UpdateStep,
    /// The session of the agent that is asked; `None` when there is none.
    pub session: Option<SessionId>,
}

/// How far that is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateStep {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    /// Another one comes first, and is to be merged: this is the branch of
    /// the one just before.
    After(String),
    /// It is its turn, and its agent was not asked yet, for this reason.
    Held(String),
    /// Its agent was asked, and has not said that it is ready.
    Asked,
    /// Nothing goes on without the user, for this reason.
    Blocked(String),
    /// It is ready again, and was not merged by itself with the set the user
    /// agreed to, for this reason (ADR 0056).
    Kept(String),
}

/// Work that was said to be ready to be merged (ADR 0028).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readiness {
    /// What was done, in the words of whoever said so. Can be empty.
    pub summary: String,
    /// How many commits the worktree has that the main working tree does
    /// not.
    pub ahead: u64,
    /// How many commits the main working tree has that the worktree does
    /// not: it moved on since.
    pub behind: u64,
    /// The session this was said from, if it was from one.
    pub session: Option<SessionId>,
    /// When it is [`Self::behind`]: what the main working tree has goes with
    /// it without a conflict, and the repository says how the result is
    /// tested (ADR 0057).
    pub goes_with_main: bool,
    /// When it is ready: the names of the worktrees whose agents would have
    /// to adapt if it were merged now, as far as what they committed tells.
    /// Empty when it is in nobody's way. `None` while git was not asked yet,
    /// and from a daemon that does not tell.
    pub in_the_way_of: Option<Vec<String>>,
    /// Where its review is (ADR 0058). `None` when it is not reviewed.
    pub review: Option<Review>,
    /// What its author said of it besides its line (ADR 0059): empty when
    /// it said nothing more.
    pub card: Card,
    /// What was drawn of it (ADR 0059). `None` where nothing is drawn.
    pub pictures: Option<Pictures>,
}

impl Readiness {
    /// Whether it is to be merged, and nothing is to be asked of its agent
    /// first: it has all that the main working tree has, or what that has
    /// goes with it without a conflict and the result is tested before it is
    /// merged.
    pub fn is_ready(&self) -> bool {
        self.ahead > 0 && (self.behind == 0 || self.goes_with_main)
    }

    /// Whether the main working tree can be brought forward to it as it is:
    /// it has all that the main working tree has. One that is only
    /// [`Self::is_ready`] is merged once put together with it and tested.
    pub fn is_up_to_date(&self) -> bool {
        self.ahead > 0 && self.behind == 0
    }

    /// Whether the main working tree has all of it: nothing is left to do
    /// in the worktree.
    pub fn is_merged(&self) -> bool {
        self.ahead == 0
    }
}

/// A worktree next to the main working tree of its repository: whether what
/// was committed there is merged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    /// The branch the worktree has checked out; empty when it is on none.
    pub branch: String,
    /// The branch the main working tree has checked out; empty when it is
    /// on none.
    pub base: String,
    /// How many commits the worktree has that the main working tree does
    /// not.
    pub ahead: u64,
    /// In the answer to [`ClientRequest::MarkReady`]: which review of the
    /// task a reviewer begins on it (ADR 0058), 0 for none.
    pub review: u32,
    /// In that answer too: the questions of the session that said it which
    /// the user has not answered.
    pub unanswered: Vec<u64>,
}

/// What the main working tree has checked out, as [`InWorktree::base`]: where
/// a branch starts when none is said, for a client that has one created and not
/// gone on with.
pub const MAIN_WORKING_TREE: &str = "HEAD";

/// The worktree a new session starts in: the one a branch has, created if
/// the branch has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InWorktree {
    /// The repository: its name, or an absolute path anywhere inside it.
    /// Empty: the repository [`CreateSession::cwd`] is in.
    pub repository: String,
    /// The branch. It is created if it does not exist. Empty: a new branch
    /// and a new worktree, which the daemon gives a name that nothing has
    /// in the repository. The session tells which
    /// ([`SessionInfo::worktree`]).
    pub branch: String,
    /// Where a branch that is created starts: any commit git can name.
    /// Empty: what the main working tree of the repository has checked out.
    /// Refused, unless it is empty, when the branch exists.
    pub base: String,
}

impl SessionInfo {
    /// What to call the session in a list: its name, else the title the
    /// program set, else the program.
    pub fn label(&self) -> &str {
        [&self.name, &self.title, &self.program]
            .into_iter()
            .find(|label| !label.is_empty())
            .map_or("", String::as_str)
    }
}

/// What to run in a new session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreateSession {
    /// Empty: the shell of the daemon's user.
    pub program: String,
    pub args: Vec<String>,
    /// Empty: the home directory of the daemon's user.
    pub cwd: String,
    /// The complete environment of the program. Empty: the daemon's own.
    pub env: Vec<(String, String)>,
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
    pub name: String,
    /// Which agent the program is, such as `claude`: the daemon then starts
    /// it the way that makes it report its status. Empty: told from the name
    /// of the program. `none`: a plain program, whatever its name.
    pub agent: String,
    /// Start the program in a worktree instead of `cwd`. A worktree that is
    /// created is set up first: the setup script of its repository, if it
    /// has one, runs in the terminal of the session before the program.
    pub worktree: Option<InWorktree>,
    /// The colors of the client: what the program is told when it asks for
    /// them as it starts. `None`: those of the host.
    pub palette: Option<Palette>,
    /// Start what an agent proposed ([`Proposal::id`]), in the worktree that
    /// it names or in a new one.
    /// The arguments, the directory, the agent and the worktree are then
    /// those of the proposal, and the program is where the client found the
    /// agent, or empty for its name. 0 for none.
    pub proposal: u64,
    /// What the user chose to start it with, in the place of what was
    /// proposed. `None`: what was proposed. Without a proposal, the agent to
    /// start on the message that `args` holds alone.
    pub choice: Option<AgentChoice>,
    /// Run the agent without its terminal (ADR 0072).
    pub conversation: bool,
    /// The user said that they trust what is in the directory it starts in.
    /// Without it, a conversation is refused with [`ErrorCode::NotTrusted`]
    /// where they did not say so before.
    pub trusted: bool,
    /// The branch of [`Self::worktree`] is to be a new one: where there is one
    /// of that name, the new one gets a number after it. Without it, that
    /// branch is gone on with.
    pub fresh: bool,
    /// The topic of the repository that the agent is started on, by its name:
    /// the worktree it starts in is for it. Empty for none.
    pub topic: String,
}

/// How the conversation of an agent goes on: in its terminal or without it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchSession {
    pub conversation: bool,
    /// What its program is started again with.
    pub start: StartSession,
    /// As in [`CreateSession::trusted`].
    pub trusted: bool,
}

/// What a session that is started again is given anew: the rest is what it
/// was first started with, which the daemon kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartSession {
    /// The complete environment of the program. Empty: the daemon's own.
    pub env: Vec<(String, String)>,
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
    /// As in [`CreateSession::palette`].
    pub palette: Option<Palette>,
}

/// Bytes for the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub bytes: Vec<u8>,
    /// A report the program asked for, such as a mouse event: unlike typing,
    /// it does not bring the view back to the bottom of the history.
    pub report: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resize {
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// The receiver does not know this request.
    Unsupported,
    /// No such session.
    NotFound,
    /// The request was understood and could not be carried out.
    Failed,
    /// The request is malformed.
    Invalid,
    /// The user has not said that they trust what is in a directory.
    NotTrusted,
    /// A code this version does not know.
    Unknown,
}

/// A request that failed, with a message meant for the user.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ErrorReply {
    pub code: ErrorCode,
    pub message: String,
}

impl ErrorReply {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

// --------------------------------------------------------- Client protocol

/// What a client asks of the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientRequest {
    /// Answered with [`ServerReply::Sessions`].
    ListSessions,
    /// Asks for a [`ServerEvent`] whenever a session appears, changes or
    /// goes away. Answered with [`ServerReply::Ok`].
    Subscribe,
    /// Answered with [`ServerReply::Session`].
    CreateSession(CreateSession),
    /// Starts receiving a session's terminal. Answered with
    /// [`ServerReply::Session`].
    Attach(SessionId),
    /// Answered with [`ServerReply::Ok`].
    Detach(SessionId),
    /// Answered with [`ServerReply::Frame`] once the screen differs from the
    /// previous frame this client received, which can be much later.
    NextFrame(SessionId),
    /// Not answered.
    Input { session: SessionId, input: Input },
    /// Not answered.
    Resize { session: SessionId, resize: Resize },
    /// Scrolls the view of the client that asks through the history;
    /// positive goes back. Not answered. A client that is not attached to
    /// the session has no view there, and scrolls nothing.
    Scroll { session: SessionId, lines: i32 },
    /// The colors this client draws the session with, from the next frame
    /// on. Not answered. A client that is not attached to the session draws
    /// nothing of it, and changes nothing.
    SetPalette {
        session: SessionId,
        palette: Palette,
    },
    /// The text of lines of a session this client is attached to, wherever
    /// they are. The numbering is one that a frame gave: a host that gives
    /// none does not answer. Answered with [`ServerReply::Lines`].
    ReadLines { session: SessionId, read: ReadLines },
    /// Hangs up on the program if it still runs, and forgets the session:
    /// what the daemon kept of it is gone, and so is what its terminal
    /// showed. Answered with [`ServerReply::Ok`].
    CloseSession(SessionId),
    /// Starts a session that is stopped again: its program, in the
    /// directory it was in, in the terminal as it was when it stopped. An
    /// agent takes its conversation up again. Answered with
    /// [`ServerReply::Session`], also for a session that already runs.
    StartSession {
        session: SessionId,
        start: StartSession,
    },
    /// Something about the conversation of a session whose agent runs without
    /// its terminal. Only when attached. Answered with
    /// [`ServerReply::Conversation`].
    Conversation {
        session: SessionId,
        request: ConversationRequest,
    },
    /// Has the conversation of an agent go on in its terminal, or without
    /// it: its program is stopped, and started again. Answered with
    /// [`ServerReply::Session`] once it runs.
    SwitchSession {
        session: SessionId,
        switch: SwitchSession,
    },
    /// What the agent of a session reports about itself. Answered with
    /// [`ServerReply::Ok`], or with [`ServerReply::Note`] for the start of a
    /// turn when there is something to tell its agent and `takes_note`.
    AgentEvent {
        session: SessionId,
        event: AgentEvent,
        /// It comes from a hook that can hand its agent a note.
        takes_note: bool,
    },
    /// Makes the repository `path` is in known, under `name` or, when it
    /// is empty, under a name made from that of its directory. `path` is
    /// absolute. Answered with [`ServerReply::Repository`], which tells the
    /// name.
    AddRepository { path: String, name: String },
    /// Forgets a repository, and deletes nothing. Answered with
    /// [`ServerReply::Ok`].
    RemoveRepository { name: String },
    /// Tells where a repository is now that its directory was moved:
    /// `path` is absolute, and anywhere inside it. Answered with
    /// [`ServerReply::Repository`].
    RelocateRepository { name: String, path: String },
    /// Puts a repository before another one in the list, or after all of
    /// them when `before` is empty. Answered with [`ServerReply::Ok`].
    MoveRepository { name: String, before: String },
    /// Puts a worktree before another one of its repository, or after all of
    /// them when `before` is empty. The main working tree stays the first.
    /// Answered with [`ServerReply::Ok`].
    MoveWorktree {
        repository: String,
        name: String,
        before: String,
    },
    /// Answered with [`ServerReply::Repositories`].
    ListRepositories,
    /// The worktrees of one repository, named or given by an absolute path
    /// inside it, or of all of them when `repository` is empty. Answered
    /// with [`ServerReply::Worktrees`].
    ListWorktrees { repository: String },
    /// Deletes a worktree. Refused for the main working
    /// tree, while a session is there that is not one of those to `close`
    /// and, unless `force` is set, when it holds work that is not
    /// committed. Answered with [`ServerReply::Ok`].
    RemoveWorktree {
        repository: String,
        name: String,
        force: bool,
        /// The sessions of the worktree that are closed for it: those the
        /// user was told of.
        close: Vec<SessionId>,
        /// Its branch goes too, once the worktree is gone and if it is
        /// merged. It stays otherwise.
        delete_branch: bool,
        /// Only if it is finished, with this commit, and nobody is seen at
        /// work there. Empty to remove it whatever it has committed.
        finished_at: String,
    },
    /// Asks for a name a new worktree of a repository could have, with its
    /// branch: one that nothing has at this moment. Nothing is made.
    /// Answered with [`ServerReply::ProposedName`].
    ProposeWorktree { repository: String },
    /// Asks what was committed in a worktree that the main working tree of
    /// its repository does not have. Answered with
    /// [`ServerReply::Comparison`].
    CompareWorktree {
        repository: String,
        /// The name of the worktree.
        name: String,
    },
    /// Asks which files changed in a worktree. The main working tree, which
    /// has no name, only has what is not committed. Answered with
    /// [`ServerReply::Changes`].
    ListChanges { repository: String, name: String },
    /// Sends the branch of a worktree to the one of the same name on its
    /// remote. Answered with [`ServerReply::Ok`] once the remote has it, or
    /// with [`ServerReply::Pushed`] when it is only up to a commit.
    PushBranch {
        repository: String,
        name: String,
        /// The commit that was looked at: what the branch has since stays
        /// here. Empty for all of it.
        commit: String,
    },
    /// Brings a worktree forward to the branch of the same name on its
    /// remote, as it is known: no remote is asked. Refused when the worktree
    /// has commits that one does not. Answered with [`ServerReply::Ok`].
    PullBranch { repository: String, name: String },
    /// Asks the remotes of a repository, or of all of them without a name,
    /// what they have. Answered with [`ServerReply::Ok`].
    FetchRemotes {
        repository: String,
        /// Leaves out the repositories whose remotes were asked less than
        /// this many seconds ago. Zero when a user asks: they are told what
        /// goes wrong, and can be asked for a password.
        unless_within_seconds: u64,
    },
    /// Asks where the main branch of every repository is (ADR 0053).
    /// Answered with [`ServerReply::Mains`].
    ListMains {
        /// Sends [`ServerEvent::MainsChanged`] from now on.
        follow: bool,
    },
    /// Brings the main branch of a paired computer into the one here (ADR
    /// 0053): forward when that loses nothing, else with a merge commit,
    /// tested first when the repository has tests. An agent is started on
    /// it when the two conflict. Answered with [`ServerReply::Note`], what
    /// was done in words for the user, with [`ServerReply::Ok`] when the
    /// two are being tested apart, as worktrees merged together are, or with
    /// the [`ServerReply::Session`] of that agent.
    JoinMain {
        repository: String,
        computer: String,
        /// What the tests, or the agent, are started with.
        start: StartSession,
    },
    /// Asks for the lines of one of those files. Answered with
    /// [`ServerReply::ChangedLines`].
    ReadChange(ReadChange),
    /// One picture drawn for a review in words. Reply:
    /// [`ServerReply::Picture`].
    ReadPicture(ReadPicture),
    /// Asks what a merge or a push of a worktree would add that should
    /// perhaps not leave the computer. Answered with
    /// [`ServerReply::Leaks`].
    LookForLeaks(LookForLeaks),
    /// Has them looked for, or not. Answered with [`ServerReply::Ok`].
    SetLeaks {
        /// The repository: its name, or an absolute path anywhere inside it.
        /// Empty for all of them, where what was chosen for one is kept.
        repository: String,
        on: bool,
    },
    /// Asks how they are looked for. Answered with
    /// [`ServerReply::LeakSettings`].
    ReadLeakSettings,
    /// Asks for a repository at a glance (ADR 0065), by its name or an
    /// absolute path anywhere inside it. Answered with
    /// [`ServerReply::Overview`].
    ReadOverview { repository: String },
    /// Asks what the files of a repository say its owner has to decide, by
    /// its name or an absolute path anywhere inside it. Answered with
    /// [`ServerReply::Decisions`].
    ReadDecisions {
        repository: String,
        /// The commits that the main working trees of the same repository
        /// have on other computers, for [`DecisionList::settled`].
        other_mains: Vec<String>,
    },
    /// Asks for the document of one of those decisions. Answered with
    /// [`ServerReply::Document`].
    ReadDecisionDocument(ReadDecisionDocument),
    /// About what is set up in a repository, and what could be. How it is
    /// answered depends on what is asked.
    Setup(SetupRequest),
    /// Asks what the agents are doing, once it is not what was `seen`: the
    /// number of the last answer, or 0. Answered with
    /// [`ServerReply::Activity`], which can take as long as it takes.
    NextActivity { seen: u64 },
    /// Commits files that were told of as not committed (ADR 0060). Refused
    /// while an agent of a session of that working tree is not at rest
    /// ([`SessionInfo::is_at_rest`]). Answered with [`ServerReply::Ok`] once
    /// it is committed.
    CommitChanges(CommitChanges),
    /// Hands a message of the user to the agent of a session, as if they had
    /// typed it there. Refused unless the agent is at rest
    /// ([`SessionInfo::is_at_rest`]). Answered with
    /// [`ServerReply::Ok`] once it is on its way.
    TellAgent {
        session: SessionId,
        /// What the user asks for, on one line.
        words: String,
        /// What goes with it, on as many lines as it takes; may be empty.
        besides: String,
    },
    /// Says that the work of a worktree, as it is committed at this moment,
    /// is ready to be merged into what the main working tree has checked
    /// out. Refused when it cannot be. Answered with
    /// [`ServerReply::Comparison`].
    MarkReady {
        /// An absolute path anywhere inside the worktree.
        directory: String,
        /// What was done, in a few words, or nothing.
        summary: String,
        /// The session this is said from, if it is from one.
        session: Option<SessionId>,
        /// What its author answers to the blocking points of the last
        /// review that it does not correct (ADR 0058).
        answers: Vec<PointAnswer>,
        /// What it says of it besides its line (ADR 0059).
        card: Card,
    },
    /// The verdict of the reviewer of a worktree, which runs in `session`
    /// (ADR 0058). Refused from any other session, and once one was taken.
    /// Answered with [`ServerReply::Note`], which says what became of it:
    /// git may find the worktree changed, and it then counts for nothing.
    Reviewed {
        session: SessionId,
        verdict: Verdict,
    },
    /// About the auto-mode of a repository (ADR 0070). Answered with
    /// [`ServerReply::Ok`].
    Auto {
        repository: String,
        request: AutoRequest,
    },
    /// Which files the topics of a batch would change, as the agent that
    /// Gypaete asked says it from `session`. Answered with
    /// [`ServerReply::Note`].
    Foreseen {
        session: SessionId,
        topics: Vec<ForeseenTopic>,
    },
    /// Has the work of the worktrees of a repository reviewed when it is
    /// ready, or not. Answered with [`ServerReply::Ok`].
    SetReview {
        /// Its name, or an absolute path anywhere inside it.
        repository: String,
        on: bool,
    },
    /// Has the work of the worktrees of a repository merged by pull request,
    /// or on this machine (ADR 0065). Answered with [`ServerReply::Ok`], and
    /// refused when the forge cannot be asked or has no such repository.
    SetPullRequests {
        /// Its name, or an absolute path anywhere inside it.
        repository: String,
        on: bool,
    },
    /// Takes [`Self::MarkReady`] back. Answered with [`ServerReply::Ok`].
    UnmarkReady {
        /// An absolute path anywhere inside the worktree.
        directory: String,
    },
    /// Proposes to start a session, from another one. The identifier is the
    /// daemon's to give. Answered with [`ServerReply::Ok`].
    Propose {
        session: SessionId,
        proposal: Proposal,
    },
    /// Forgets what an agent proposed, by its identifier, and tells the
    /// agent so, with why when the user says it. Answered with
    /// [`ServerReply::Ok`].
    DismissProposal {
        id: u64,
        /// Empty when the user gives none.
        reason: String,
        /// It was started on another computer: its agent is told nothing.
        started: bool,
    },
    /// Says that what an agent proposed is being started on another computer,
    /// or, without `held`, that it was not after all. Meanwhile nobody else
    /// starts it, and it does not go away for an agent that comes on its
    /// topic. It ends with the client too. Answered with [`ServerReply::Ok`].
    HoldProposal { id: u64, held: bool },
    /// Passes a request of the user on to the agent of another session of
    /// the same repository, which is given it once it is at rest. Answered
    /// with [`ServerReply::Ok`] once the daemon holds it.
    HandOver {
        /// The session it comes from.
        from: SessionId,
        to: SessionId,
        /// What it is about, in one line.
        summary: String,
        /// What the agent is asked.
        message: String,
        /// Given after the step it is at, when it is at work, and not once it
        /// is at rest.
        at_once: bool,
    },
    /// Forgets a request that was handed over, by its identifier. Answered
    /// with [`ServerReply::Ok`].
    EndHandover {
        id: u64,
        /// Only if it was not written: refused otherwise.
        withdraw: bool,
    },
    /// Has the agent of a worktree that was ready, and that is late, asked
    /// to take in what the main working tree has. It joins the line of
    /// those that a merge made late; one whose agent was asked already is
    /// asked again.
    UpdateWorktree {
        /// Its name, or an absolute path anywhere inside it.
        repository: String,
        name: String,
    },
    /// Takes a worktree out of that line, or all those of the repository
    /// when `name` is empty. What was asked already goes on.
    LeaveWorktree { repository: String, name: String },
    /// Merges a worktree that is ready into what the main working tree has
    /// checked out, and removes it with its sessions. Refused with nothing
    /// merged when it cannot be. Answered with [`ServerReply::Ok`].
    MergeWorktree {
        repository: String,
        /// The name of the worktree.
        name: String,
        /// The commit the user agreed to merge.
        head: String,
        /// The sessions there that the user knows of.
        close: Vec<SessionId>,
        /// As in [`Self::RemoveWorktree`].
        delete_branch: bool,
    },
    /// Merging worktrees of a repository at once.
    Together {
        /// The name of the repository.
        repository: String,
        request: TogetherRequest,
    },
    /// About the pull request of a worktree.
    PullRequest {
        /// Its name, or an absolute path anywhere inside it.
        repository: String,
        /// The name of the worktree.
        name: String,
        request: PullRequestRequest,
    },
    /// Gives the branch a worktree has checked out another name. The
    /// worktree stays where it is and keeps its own name. Refused for the
    /// main working tree, for a worktree that is on no branch, and when a
    /// branch already has the name. Answered with [`ServerReply::Ok`].
    RenameBranch {
        repository: String,
        /// The name of the worktree.
        worktree: String,
        branch: String,
    },
    /// The agents that can be started by their name. `path` is where
    /// their programs are looked for: what `PATH` holds for the programs
    /// the client starts, or nothing for the `PATH` of the daemon.
    /// Answered with [`ServerReply::Agents`].
    ListAgents { path: String },
    /// Chooses the agents that are offered, by their names, and the one
    /// that is started where no choice is given: one of those, or nothing
    /// for none. Answered with [`ServerReply::Ok`].
    SetAgents {
        offered: Vec<String>,
        preferred: String,
    },
    /// What the agent of a session said of the limits of its account
    /// (ADR 0048). Answered with [`ServerReply::Ok`].
    ReportUsage { session: SessionId, usage: Usage },
    /// Answered with [`ServerReply::Usage`].
    ListUsage,
    /// About what waits for the user (ADR 0043).
    Questions(QuestionRequest),
    /// Stops the daemon, which hangs up on its clients; the sessions go on.
    /// Answered with [`ServerReply::Ok`] before it stops.
    StopDaemon,
    /// Stops every session, then the daemon: nothing is left running. The
    /// sessions are kept, stopped, for the daemon that is started next.
    /// The clients that subscribed are sent [`ServerEvent::Quitting`]
    /// first. Answered with [`ServerReply::Ok`] once the programs have
    /// ended, before the daemon stops.
    Quit,
    /// Which paired computer the connection comes from, by the name this
    /// computer gave it (ADR 0050). Said by the link that carries the
    /// connection, as the first message after the handshake, and taken
    /// from there alone. No answer.
    ComesFrom { computer: String },
    /// A request this version does not know.
    Unknown,
}

/// Client to daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientMessage {
    /// Echoed in the reply; 0 when no reply is expected.
    pub id: u64,
    pub request: ClientRequest,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ServerReply {
    Ok,
    /// About the conversation of a session (ADR 0072).
    Conversation(ConversationReply),
    Error(ErrorReply),
    Sessions(Vec<SessionInfo>),
    Session(Box<SessionInfo>),
    Frame(Frame),
    Repository(RepositoryInfo),
    Repositories(Vec<RepositoryInfo>),
    /// Those of one repository follow each other, its main working tree
    /// first.
    Worktrees(Vec<WorktreeInfo>),
    /// Every agent the daemon knows of, installed or not, always in the
    /// same order.
    Agents(Vec<AgentInfo>),
    ProposedName(String),
    /// What the agent that starts a turn is told with what it was asked, or
    /// what became of a [`ClientRequest::JoinMain`].
    Note(String),
    Mains(Vec<MainBranch>),
    Comparison(Comparison),
    Changes(WorktreeChanges),
    ChangedLines(ChangedLines),
    /// A PNG.
    Picture(Vec<u8>),
    Leaks(Leaks),
    /// It was pushed up to a commit, and the branch has that many since.
    Pushed {
        left: u64,
    },
    LeakSettings(LeakSettings),
    Overview(Box<Overview>),
    Decisions(DecisionList),
    Setup(Setup),
    SetupDone(SetupDone),
    VersionPlan(Box<VersionPlan>),
    Activity(Activity),
    Combination(Combination),
    /// The lines from the first one asked for on; none when the terminal
    /// does not hold it.
    Lines(Vec<LineText>),
    Questions(QuestionList),
    /// The number of what was taken in.
    Number(u64),
    /// What the agents last said of the limits of their accounts, one for
    /// each agent that said any, in the order of [`ServerReply::Agents`].
    Usage(Vec<Usage>),
    Document(Document),
    /// The pull request of a worktree. `None` when its branch has none.
    PullRequest(Option<Box<PullRequest>>),
    /// The one that could be opened.
    PullRequestDraft(Box<PullRequestDraft>),
    CheckLog(CheckLog),
    /// What people say of a pull request: of the whole first, then of its
    /// lines.
    Discussions(Vec<Discussion>),
}

/// Something the daemon tells a client without being asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    SessionAdded(Box<SessionInfo>),
    /// Title, size, exit or status.
    SessionChanged(Box<SessionInfo>),
    SessionRemoved(SessionId),
    Bell(SessionId),
    /// The program asked to copy this text to the clipboard.
    ClipboardStore {
        session: SessionId,
        text: String,
    },
    /// The repositories the daemon knows, or the worktrees it made or
    /// removed, changed: a list that was asked for is out of date.
    WorktreesChanged,
    /// The agents that are offered, or the one that is preferred, changed:
    /// a list that was asked for is out of date.
    AgentsChanged,
    /// What waits for the user changed: a list that was asked for is out of
    /// date.
    QuestionsChanged,
    /// Worktrees were merged at once.
    MergedTogether(MergedTogether),
    /// An agent said something new of the limits of its account: a list
    /// that was asked for is out of date.
    UsageChanged,
    /// A main branch moved, or a repository came or went: where all of them
    /// are now. Only for a client that follows them.
    MainsChanged(Vec<MainBranch>),
    /// The daemon was asked to stop every session and to stop, and does it
    /// next. A client that starts a daemon when it finds none must not do
    /// it when this one hangs up.
    Quitting,
}

/// Daemon to client.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerMessage {
    Reply {
        /// The `id` of the request this answers.
        to: u64,
        reply: ServerReply,
    },
    Event(ServerEvent),
    /// A message this version does not know.
    Unknown,
}

// ----------------------------------------------------------- Host protocol

/// Daemon to host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostRequest {
    /// Asks for the next frame of a subscription; an unknown subscription is
    /// created, and its first frame is full. Answered with
    /// [`HostMessage::Frame`] once the screen differs from the previous one.
    NextFrame {
        subscription: u64,
    },
    Unsubscribe {
        subscription: u64,
    },
    /// Bytes for the program, from the client of `subscription`. What is
    /// typed brings the view of that client back to the bottom of the
    /// history. `0` stands for every client: it is what a daemon sends that
    /// was built when the clients of a session shared one view.
    Input {
        subscription: u64,
        input: Input,
    },
    Resize(Resize),
    /// Scrolls the view of the client of `subscription` through the
    /// history; positive goes back. `0` stands for every client.
    Scroll {
        subscription: u64,
        lines: i32,
    },
    /// The colors the client of `subscription` draws the session with.
    /// Programs that ask for colors are told the last ones given.
    SetPalette {
        subscription: u64,
        palette: Palette,
    },
    /// The text of lines, for the client of `subscription`. Each is answered
    /// in its turn, with [`HostMessage::Lines`].
    ReadLines {
        subscription: u64,
        read: ReadLines,
    },
    /// Something about the conversation the session is, for the client of
    /// `subscription`. Answered with [`HostMessage::Conversation`], that has
    /// the same `ticket`; not when that is 0.
    Conversation {
        subscription: u64,
        ticket: u64,
        request: ConversationRequest,
    },
    /// Hangs up on the program if it still runs, then exits.
    Close,
    /// What the agent of the session reports about itself.
    AgentEvent(AgentEvent),
    /// A request this version does not know.
    Unknown,
}

/// Host to daemon.
#[derive(Clone, Debug, PartialEq)]
pub enum HostMessage {
    /// Sent first, then again whenever the title, the size, the exit status
    /// or the status of the agent changes.
    Info(Box<SessionInfo>),
    Frame {
        subscription: u64,
        frame: Frame,
    },
    Bell,
    ClipboardStore(String),
    Lines {
        subscription: u64,
        lines: Vec<LineText>,
    },
    Conversation {
        subscription: u64,
        ticket: u64,
        reply: ConversationReply,
    },
    /// What the agent of a conversation says of the limits of its account.
    Usage(Usage),
    /// A message this version does not know.
    Unknown,
}

// -------------------------------------------------------------- Conversions

impl WireMessage for ClientMessage {
    type Proto = wire::ClientMessage;

    fn to_proto(&self) -> wire::ClientMessage {
        use wire::client_message::Body;
        let (session, body) = match &self.request {
            ClientRequest::ListSessions => (None, Body::ListSessions(wire::ListSessions {})),
            ClientRequest::Subscribe => (None, Body::Subscribe(wire::Subscribe {})),
            ClientRequest::CreateSession(create) => (
                None,
                Body::CreateSession(wire::CreateSession {
                    program: create.program.clone(),
                    args: create.args.clone(),
                    cwd: create.cwd.clone(),
                    env: env_to_wire(&create.env),
                    size: Some(size_to_wire(create.size)),
                    cell_width: u32::from(create.cell_pixels.0),
                    cell_height: u32::from(create.cell_pixels.1),
                    name: create.name.clone(),
                    agent: create.agent.clone(),
                    worktree: create.worktree.as_ref().map(|worktree| wire::InWorktree {
                        repository: worktree.repository.clone(),
                        branch: worktree.branch.clone(),
                        base: worktree.base.clone(),
                    }),
                    palette: create.palette.as_ref().map(palette_to_wire),
                    proposal: create.proposal,
                    choice: create.choice.as_ref().map(choice_to_wire),
                    conversation: create.conversation,
                    trusted: create.trusted,
                    fresh: create.fresh,
                    topic: create.topic.clone(),
                }),
            ),
            ClientRequest::Attach(session) => (Some(session), Body::Attach(wire::Attach {})),
            ClientRequest::Detach(session) => (Some(session), Body::Detach(wire::Detach {})),
            ClientRequest::NextFrame(session) => {
                (Some(session), Body::NextFrame(wire::NextFrame {}))
            }
            ClientRequest::Input { session, input } => {
                (Some(session), Body::Input(input_to_wire(input)))
            }
            ClientRequest::Resize { session, resize } => {
                (Some(session), Body::Resize(resize_to_wire(*resize)))
            }
            ClientRequest::Scroll { session, lines } => {
                (Some(session), Body::Scroll(wire::Scroll { lines: *lines }))
            }
            ClientRequest::SetPalette { session, palette } => {
                (Some(session), Body::SetPalette(palette_to_wire(palette)))
            }
            ClientRequest::ReadLines { session, read } => {
                (Some(session), Body::ReadLines(lines::read_to_wire(*read)))
            }
            ClientRequest::CloseSession(session) => {
                (Some(session), Body::CloseSession(wire::CloseSession {}))
            }
            ClientRequest::AgentEvent {
                session,
                event,
                takes_note,
            } => (
                Some(session),
                Body::AgentEvent(wire::AgentEvent {
                    takes_note: *takes_note,
                    ..agent_event_to_wire(event)
                }),
            ),
            ClientRequest::AddRepository { path, name } => (
                None,
                Body::AddRepository(wire::AddRepository {
                    path: path.clone(),
                    name: name.clone(),
                }),
            ),
            ClientRequest::RemoveRepository { name } => (
                None,
                Body::RemoveRepository(wire::RemoveRepository { name: name.clone() }),
            ),
            ClientRequest::RelocateRepository { name, path } => (
                None,
                Body::RelocateRepository(wire::RelocateRepository {
                    name: name.clone(),
                    path: path.clone(),
                }),
            ),
            ClientRequest::MoveWorktree {
                repository,
                name,
                before,
            } => (
                None,
                Body::MoveWorktree(wire::MoveWorktree {
                    repository: repository.clone(),
                    name: name.clone(),
                    before: before.clone(),
                }),
            ),
            ClientRequest::MoveRepository { name, before } => (
                None,
                Body::MoveRepository(wire::MoveRepository {
                    name: name.clone(),
                    before: before.clone(),
                }),
            ),
            ClientRequest::ListRepositories => {
                (None, Body::ListRepositories(wire::ListRepositories {}))
            }
            ClientRequest::ListWorktrees { repository } => (
                None,
                Body::ListWorktrees(wire::ListWorktrees {
                    repository: repository.clone(),
                }),
            ),
            ClientRequest::RemoveWorktree {
                repository,
                name,
                force,
                close,
                delete_branch,
                finished_at,
            } => (
                None,
                Body::RemoveWorktree(wire::RemoveWorktree {
                    repository: repository.clone(),
                    name: name.clone(),
                    force: *force,
                    close: close.iter().map(ToString::to_string).collect(),
                    delete_branch: *delete_branch,
                    finished_at: finished_at.clone(),
                }),
            ),
            ClientRequest::ProposeWorktree { repository } => (
                None,
                Body::ProposeWorktree(wire::ProposeWorktree {
                    repository: repository.clone(),
                }),
            ),
            ClientRequest::CompareWorktree { repository, name } => (
                None,
                Body::CompareWorktree(wire::CompareWorktree {
                    repository: repository.clone(),
                    name: name.clone(),
                }),
            ),
            ClientRequest::ListChanges { repository, name } => (
                None,
                Body::ListChanges(wire::ListChanges {
                    repository: repository.clone(),
                    name: name.clone(),
                }),
            ),
            ClientRequest::PushBranch {
                repository,
                name,
                commit,
            } => (
                None,
                Body::PushBranch(wire::PushBranch {
                    repository: repository.clone(),
                    name: name.clone(),
                    commit: commit.clone(),
                }),
            ),
            ClientRequest::PullBranch { repository, name } => (
                None,
                Body::PullBranch(wire::PullBranch {
                    repository: repository.clone(),
                    name: name.clone(),
                }),
            ),
            ClientRequest::FetchRemotes {
                repository,
                unless_within_seconds,
            } => (
                None,
                Body::FetchRemotes(wire::FetchRemotes {
                    repository: repository.clone(),
                    unless_within_seconds: *unless_within_seconds,
                }),
            ),
            ClientRequest::ReadChange(read) => (None, Body::ReadChange(read_to_wire(read))),
            ClientRequest::ReadPicture(read) => {
                (None, Body::ReadPicture(pictures::read_to_wire(read)))
            }
            ClientRequest::LookForLeaks(look) => (
                None,
                Body::LookForLeaks(wire::LookForLeaks {
                    repository: look.repository.clone(),
                    name: look.name.clone(),
                    push: look.push,
                    env: env_to_wire(&look.env),
                }),
            ),
            ClientRequest::SetLeaks { repository, on } => (
                None,
                Body::SetLeaks(wire::SetLeaks {
                    repository: repository.clone(),
                    on: *on,
                }),
            ),
            ClientRequest::ReadLeakSettings => {
                (None, Body::ReadLeakSettings(wire::ReadLeakSettings {}))
            }
            ClientRequest::ReadOverview { repository } => (
                None,
                Body::ReadOverview(wire::ReadOverview {
                    repository: repository.clone(),
                }),
            ),
            ClientRequest::ReadDecisions {
                repository,
                other_mains,
            } => (
                None,
                Body::ReadDecisions(wire::ReadDecisions {
                    repository: repository.clone(),
                    other_mains: other_mains.clone(),
                }),
            ),
            ClientRequest::Setup(request) => (None, Body::Setup(setup::request_to_wire(request))),
            ClientRequest::ReadDecisionDocument(read) => (
                None,
                Body::ReadDecisionDocument(decisions::read_to_wire(read)),
            ),
            ClientRequest::NextActivity { seen } => {
                (None, Body::NextActivity(wire::NextActivity { seen: *seen }))
            }
            ClientRequest::CommitChanges(commit) => {
                (None, Body::CommitChanges(commit_to_wire(commit)))
            }
            ClientRequest::TellAgent {
                session,
                words,
                besides,
            } => (
                Some(session),
                Body::TellAgent(wire::TellAgent {
                    words: words.clone(),
                    besides: besides.clone(),
                }),
            ),
            ClientRequest::MarkReady {
                directory,
                summary,
                session,
                answers,
                card,
            } => (
                None,
                Body::MarkReady(wire::MarkReady {
                    directory: directory.clone(),
                    summary: summary.clone(),
                    session: name_of_session(session.as_ref()),
                    answers: review::answers_to_wire(answers),
                    card: review::card_to_wire(card),
                }),
            ),
            ClientRequest::Reviewed { session, verdict } => (
                Some(session),
                Body::Reviewed(wire::Reviewed {
                    verdict: Some(review::verdict_to_wire(verdict)),
                }),
            ),
            ClientRequest::Auto {
                repository,
                request,
            } => (None, Body::Auto(auto::request_to_wire(repository, request))),
            ClientRequest::Foreseen { session, topics } => (
                Some(session),
                Body::Foreseen(auto::foreseen_to_wire(topics)),
            ),
            ClientRequest::SetReview { repository, on } => (
                None,
                Body::SetReview(wire::SetReview {
                    repository: repository.clone(),
                    off: !on,
                }),
            ),
            ClientRequest::SetPullRequests { repository, on } => (
                None,
                Body::SetPullRequests(wire::SetPullRequests {
                    repository: repository.clone(),
                    on: *on,
                }),
            ),
            ClientRequest::MergeWorktree {
                repository,
                name,
                head,
                close,
                delete_branch,
            } => (
                None,
                Body::MergeWorktree(wire::MergeWorktree {
                    repository: repository.clone(),
                    name: name.clone(),
                    head: head.clone(),
                    close: close.iter().map(ToString::to_string).collect(),
                    delete_branch: *delete_branch,
                }),
            ),
            ClientRequest::Together {
                repository,
                request,
            } => (None, Body::Together(request_to_wire(repository, request))),
            ClientRequest::PullRequest {
                repository,
                name,
                request,
            } => (
                None,
                Body::PullRequest(forge::request_to_wire(repository, name, request)),
            ),
            ClientRequest::Propose { session, proposal } => {
                (Some(session), Body::Propose(proposal_to_wire(proposal)))
            }
            ClientRequest::UpdateWorktree { repository, name } => (
                None,
                Body::UpdateWorktree(wire::UpdateWorktree {
                    repository: repository.clone(),
                    name: name.clone(),
                }),
            ),
            ClientRequest::LeaveWorktree { repository, name } => (
                None,
                Body::LeaveWorktree(wire::LeaveWorktree {
                    repository: repository.clone(),
                    name: name.clone(),
                }),
            ),
            ClientRequest::HandOver {
                from,
                to,
                summary,
                message,
                at_once,
            } => (
                Some(from),
                Body::HandOver(wire::HandOver {
                    to: to.0.clone(),
                    summary: summary.clone(),
                    message: message.clone(),
                    at_once: *at_once,
                }),
            ),
            ClientRequest::HoldProposal { id, held } => (
                None,
                Body::HoldProposal(wire::HoldProposal {
                    id: *id,
                    held: *held,
                }),
            ),
            ClientRequest::EndHandover { id, withdraw } => (
                None,
                Body::EndHandover(wire::EndHandover {
                    id: *id,
                    withdraw: *withdraw,
                }),
            ),
            ClientRequest::ReportUsage { session, usage } => {
                (Some(session), Body::ReportUsage(usage_to_wire(usage)))
            }
            ClientRequest::ListUsage => (None, Body::ListUsage(wire::ListUsage {})),
            ClientRequest::Questions(request) => {
                let (session, body) = questions::request_to_wire(request);
                (session, Body::Questions(body))
            }
            ClientRequest::DismissProposal {
                id,
                reason,
                started,
            } => (
                None,
                Body::DismissProposal(wire::DismissProposal {
                    id: *id,
                    reason: reason.clone(),
                    started: *started,
                }),
            ),
            ClientRequest::UnmarkReady { directory } => (
                None,
                Body::UnmarkReady(wire::UnmarkReady {
                    directory: directory.clone(),
                }),
            ),
            ClientRequest::RenameBranch {
                repository,
                worktree,
                branch,
            } => (
                None,
                Body::RenameBranch(wire::RenameBranch {
                    repository: repository.clone(),
                    worktree: worktree.clone(),
                    branch: branch.clone(),
                }),
            ),
            ClientRequest::ListAgents { path } => (
                None,
                Body::ListAgents(wire::ListAgents { path: path.clone() }),
            ),
            ClientRequest::SetAgents { offered, preferred } => (
                None,
                Body::SetAgents(wire::SetAgents {
                    offered: offered.clone(),
                    preferred: preferred.clone(),
                }),
            ),
            ClientRequest::StopDaemon => (None, Body::StopDaemon(wire::StopDaemon {})),
            ClientRequest::Quit => (None, Body::Quit(wire::Quit {})),
            ClientRequest::ListMains { follow } => {
                (None, Body::ListMains(wire::ListMains { follow: *follow }))
            }
            ClientRequest::JoinMain {
                repository,
                computer,
                start,
            } => (
                None,
                Body::JoinMain(wire::JoinMain {
                    repository: repository.clone(),
                    computer: computer.clone(),
                    start: Some(start_to_wire(start)),
                }),
            ),
            ClientRequest::ComesFrom { computer } => (
                None,
                Body::ComesFrom(wire::ComesFrom {
                    computer: computer.clone(),
                }),
            ),
            ClientRequest::StartSession { session, start } => {
                (Some(session), Body::StartSession(start_to_wire(start)))
            }
            ClientRequest::Conversation { session, request } => (
                Some(session),
                Body::Conversation(conversation::request_to_wire(request)),
            ),
            ClientRequest::SwitchSession { session, switch } => (
                Some(session),
                Body::SwitchSession(wire::SwitchSession {
                    conversation: switch.conversation,
                    start: Some(start_to_wire(&switch.start)),
                    trusted: switch.trusted,
                }),
            ),
            ClientRequest::Unknown => {
                return wire::ClientMessage {
                    id: self.id,
                    ..Default::default()
                };
            }
        };
        wire::ClientMessage {
            id: self.id,
            session: session.map(|session| session.0.clone()).unwrap_or_default(),
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::ClientMessage) -> Result<Self, ProtocolError> {
        use wire::client_message::Body;
        let session = || {
            if proto.session.is_empty() {
                Err(ProtocolError::malformed("a request without its session"))
            } else {
                Ok(SessionId(proto.session.clone()))
            }
        };
        let request = match proto.body {
            Some(Body::ListSessions(_)) => ClientRequest::ListSessions,
            Some(Body::Subscribe(_)) => ClientRequest::Subscribe,
            Some(Body::CreateSession(create)) => ClientRequest::CreateSession(CreateSession {
                program: create.program,
                args: create.args,
                cwd: create.cwd,
                env: env_from_wire(create.env),
                // A client that does not know its size yet gets the default.
                size: match create.size {
                    Some(size) => size_from_wire(Some(size))?,
                    None => GridSize::default(),
                },
                cell_pixels: cell_pixels_from_wire(create.cell_width, create.cell_height),
                name: create.name,
                agent: create.agent,
                worktree: create.worktree.map(|worktree| InWorktree {
                    repository: worktree.repository,
                    branch: worktree.branch,
                    base: worktree.base,
                }),
                palette: create.palette.map(palette_from_wire).transpose()?,
                proposal: create.proposal,
                choice: create.choice.map(choice_from_wire),
                conversation: create.conversation,
                trusted: create.trusted,
                fresh: create.fresh,
                topic: create.topic,
            }),
            Some(Body::Attach(_)) => ClientRequest::Attach(session()?),
            Some(Body::Detach(_)) => ClientRequest::Detach(session()?),
            Some(Body::NextFrame(_)) => ClientRequest::NextFrame(session()?),
            Some(Body::Input(input)) => ClientRequest::Input {
                session: session()?,
                input: input_from_wire(input),
            },
            Some(Body::Resize(resize)) => ClientRequest::Resize {
                session: session()?,
                resize: resize_from_wire(resize)?,
            },
            Some(Body::Scroll(scroll)) => ClientRequest::Scroll {
                session: session()?,
                lines: scroll.lines,
            },
            Some(Body::SetPalette(palette)) => ClientRequest::SetPalette {
                session: session()?,
                palette: palette_from_wire(palette)?,
            },
            Some(Body::ReadLines(read)) => ClientRequest::ReadLines {
                session: session()?,
                read: lines::read_from_wire(read),
            },
            Some(Body::CloseSession(_)) => ClientRequest::CloseSession(session()?),
            Some(Body::AgentEvent(event)) => ClientRequest::AgentEvent {
                session: session()?,
                takes_note: event.takes_note,
                event: agent_event_from_wire(event),
            },
            Some(Body::AddRepository(add)) => ClientRequest::AddRepository {
                path: add.path,
                name: add.name,
            },
            Some(Body::RemoveRepository(remove)) => {
                ClientRequest::RemoveRepository { name: remove.name }
            }
            Some(Body::RelocateRepository(relocate)) => ClientRequest::RelocateRepository {
                name: relocate.name,
                path: relocate.path,
            },
            Some(Body::MoveWorktree(moved)) => ClientRequest::MoveWorktree {
                repository: moved.repository,
                name: moved.name,
                before: moved.before,
            },
            Some(Body::MoveRepository(moved)) => ClientRequest::MoveRepository {
                name: moved.name,
                before: moved.before,
            },
            Some(Body::ListRepositories(_)) => ClientRequest::ListRepositories,
            Some(Body::ListWorktrees(list)) => ClientRequest::ListWorktrees {
                repository: list.repository,
            },
            Some(Body::RemoveWorktree(remove)) => ClientRequest::RemoveWorktree {
                repository: remove.repository,
                name: remove.name,
                force: remove.force,
                close: remove.close.into_iter().map(SessionId::new).collect(),
                delete_branch: remove.delete_branch,
                finished_at: remove.finished_at,
            },
            Some(Body::ProposeWorktree(propose)) => ClientRequest::ProposeWorktree {
                repository: propose.repository,
            },
            Some(Body::CompareWorktree(compare)) => ClientRequest::CompareWorktree {
                repository: compare.repository,
                name: compare.name,
            },
            Some(Body::ListChanges(list)) => ClientRequest::ListChanges {
                repository: list.repository,
                name: list.name,
            },
            Some(Body::PushBranch(push)) => ClientRequest::PushBranch {
                repository: push.repository,
                name: push.name,
                commit: push.commit,
            },
            Some(Body::PullBranch(pull)) => ClientRequest::PullBranch {
                repository: pull.repository,
                name: pull.name,
            },
            Some(Body::FetchRemotes(fetch)) => ClientRequest::FetchRemotes {
                repository: fetch.repository,
                unless_within_seconds: fetch.unless_within_seconds,
            },
            Some(Body::ReadChange(read)) => ClientRequest::ReadChange(read_from_wire(read)),
            Some(Body::ReadPicture(read)) => {
                ClientRequest::ReadPicture(pictures::read_from_wire(read))
            }
            Some(Body::LookForLeaks(look)) => ClientRequest::LookForLeaks(LookForLeaks {
                repository: look.repository,
                name: look.name,
                push: look.push,
                env: env_from_wire(look.env),
            }),
            Some(Body::SetLeaks(set)) => ClientRequest::SetLeaks {
                repository: set.repository,
                on: set.on,
            },
            Some(Body::ReadLeakSettings(_)) => ClientRequest::ReadLeakSettings,
            Some(Body::ReadOverview(read)) => ClientRequest::ReadOverview {
                repository: read.repository,
            },
            Some(Body::ReadDecisions(read)) => ClientRequest::ReadDecisions {
                repository: read.repository,
                other_mains: read.other_mains,
            },
            Some(Body::ReadDecisionDocument(read)) => {
                ClientRequest::ReadDecisionDocument(decisions::read_from_wire(read))
            }
            Some(Body::Setup(request)) => setup::request_from_wire(request)
                .map_or(ClientRequest::Unknown, ClientRequest::Setup),
            Some(Body::NextActivity(next)) => ClientRequest::NextActivity { seen: next.seen },
            Some(Body::CommitChanges(commit)) => {
                ClientRequest::CommitChanges(commit_from_wire(commit))
            }
            Some(Body::TellAgent(tell)) => ClientRequest::TellAgent {
                session: session()?,
                words: tell.words,
                besides: tell.besides,
            },
            Some(Body::MarkReady(mark)) => ClientRequest::MarkReady {
                directory: mark.directory,
                summary: mark.summary,
                session: session_named(mark.session),
                answers: review::answers_from_wire(mark.answers),
                card: review::card_from_wire(mark.card),
            },
            Some(Body::Reviewed(reviewed)) => ClientRequest::Reviewed {
                session: session()?,
                verdict: review::verdict_from_wire(reviewed.verdict.unwrap_or_default()),
            },
            Some(Body::Auto(asked)) => {
                let (repository, request) = auto::request_from_wire(asked)?;
                ClientRequest::Auto {
                    repository,
                    request,
                }
            }
            Some(Body::Foreseen(foreseen)) => ClientRequest::Foreseen {
                session: session()?,
                topics: auto::foreseen_from_wire(foreseen),
            },
            Some(Body::SetReview(set)) => ClientRequest::SetReview {
                repository: set.repository,
                on: !set.off,
            },
            Some(Body::SetPullRequests(set)) => ClientRequest::SetPullRequests {
                repository: set.repository,
                on: set.on,
            },
            Some(Body::MergeWorktree(merge)) => ClientRequest::MergeWorktree {
                repository: merge.repository,
                name: merge.name,
                head: merge.head,
                close: merge.close.into_iter().map(SessionId::new).collect(),
                delete_branch: merge.delete_branch,
            },
            Some(Body::Together(together)) => {
                let (repository, request) = request_from_wire(together)?;
                ClientRequest::Together {
                    repository,
                    request,
                }
            }
            Some(Body::PullRequest(request)) => {
                let (repository, name, request) = forge::request_from_wire(request);
                ClientRequest::PullRequest {
                    repository,
                    name,
                    request,
                }
            }
            Some(Body::Propose(proposal)) => ClientRequest::Propose {
                session: session()?,
                proposal: proposal_from_wire(proposal),
            },
            Some(Body::ReportUsage(usage)) => ClientRequest::ReportUsage {
                session: session()?,
                usage: usage_from_wire(usage),
            },
            Some(Body::ListUsage(_)) => ClientRequest::ListUsage,
            Some(Body::Questions(request)) => questions::request_from_wire(request, session)?
                .map_or(ClientRequest::Unknown, ClientRequest::Questions),
            Some(Body::DismissProposal(dismiss)) => ClientRequest::DismissProposal {
                id: dismiss.id,
                reason: dismiss.reason,
                started: dismiss.started,
            },
            Some(Body::HandOver(handed)) => ClientRequest::HandOver {
                from: session()?,
                to: session_id_from_wire(handed.to)?,
                summary: handed.summary,
                message: handed.message,
                at_once: handed.at_once,
            },
            Some(Body::HoldProposal(hold)) => ClientRequest::HoldProposal {
                id: hold.id,
                held: hold.held,
            },
            Some(Body::EndHandover(end)) => ClientRequest::EndHandover {
                id: end.id,
                withdraw: end.withdraw,
            },
            Some(Body::UpdateWorktree(update)) => ClientRequest::UpdateWorktree {
                repository: update.repository,
                name: update.name,
            },
            Some(Body::LeaveWorktree(leave)) => ClientRequest::LeaveWorktree {
                repository: leave.repository,
                name: leave.name,
            },
            Some(Body::UnmarkReady(unmark)) => ClientRequest::UnmarkReady {
                directory: unmark.directory,
            },
            Some(Body::RenameBranch(rename)) => ClientRequest::RenameBranch {
                repository: rename.repository,
                worktree: rename.worktree,
                branch: rename.branch,
            },
            Some(Body::ListAgents(list)) => ClientRequest::ListAgents { path: list.path },
            Some(Body::SetAgents(set)) => ClientRequest::SetAgents {
                offered: set.offered,
                preferred: set.preferred,
            },
            Some(Body::StopDaemon(wire::StopDaemon {})) => ClientRequest::StopDaemon,
            Some(Body::Quit(wire::Quit {})) => ClientRequest::Quit,
            Some(Body::ListMains(list)) => ClientRequest::ListMains {
                follow: list.follow,
            },
            Some(Body::JoinMain(join)) => ClientRequest::JoinMain {
                repository: join.repository,
                computer: join.computer,
                start: start_from_wire(join.start.unwrap_or_default())?,
            },
            Some(Body::ComesFrom(from)) => ClientRequest::ComesFrom {
                computer: from.computer,
            },
            Some(Body::StartSession(start)) => ClientRequest::StartSession {
                session: session()?,
                start: start_from_wire(start)?,
            },
            Some(Body::Conversation(request)) => ClientRequest::Conversation {
                session: session()?,
                request: conversation::request_from_wire(request),
            },
            Some(Body::SwitchSession(switch)) => ClientRequest::SwitchSession {
                session: session()?,
                switch: SwitchSession {
                    conversation: switch.conversation,
                    start: start_from_wire(switch.start.unwrap_or_default())?,
                    trusted: switch.trusted,
                },
            },
            None => ClientRequest::Unknown,
        };
        Ok(ClientMessage {
            id: proto.id,
            request,
        })
    }
}

impl WireMessage for ServerMessage {
    type Proto = wire::ServerMessage;

    fn to_proto(&self) -> wire::ServerMessage {
        use wire::server_message::Body;
        use wire::{session_event, terminal_event};
        let (reply_to, body) = match self {
            ServerMessage::Reply { to, reply } => (
                *to,
                match reply {
                    ServerReply::Ok => Body::Ok(wire::Ok {}),
                    ServerReply::Error(error) => Body::Error(error_to_wire(error)),
                    ServerReply::Conversation(reply) => {
                        Body::Conversation(conversation::reply_to_wire(reply))
                    }
                    ServerReply::Sessions(sessions) => Body::Sessions(wire::SessionList {
                        sessions: sessions.iter().map(session_to_wire).collect(),
                    }),
                    ServerReply::Session(session) => Body::Session(session_to_wire(session)),
                    ServerReply::Frame(frame) => Body::Frame(frame.0.clone()),
                    ServerReply::Repository(repository) => {
                        Body::Repository(repository_to_wire(repository))
                    }
                    ServerReply::Repositories(repositories) => {
                        Body::Repositories(wire::RepositoryList {
                            repositories: repositories.iter().map(repository_to_wire).collect(),
                        })
                    }
                    ServerReply::ProposedName(name) => {
                        Body::ProposedName(wire::ProposedName { name: name.clone() })
                    }
                    ServerReply::Note(text) => Body::Note(wire::Note { text: text.clone() }),
                    ServerReply::Mains(mains) => Body::Mains(mains_to_wire(mains)),
                    ServerReply::Comparison(comparison) => Body::Comparison(wire::Comparison {
                        branch: comparison.branch.clone(),
                        base: comparison.base.clone(),
                        ahead: comparison.ahead,
                        review: comparison.review,
                        unanswered: comparison.unanswered.clone(),
                    }),
                    ServerReply::Changes(changes) => Body::Changes(changes_to_wire(changes)),
                    ServerReply::Overview(overview) => Body::Overview(overview_to_wire(overview)),
                    ServerReply::Decisions(list) => Body::Decisions(decisions::list_to_wire(list)),
                    ServerReply::Setup(told) => Body::Setup(setup::setup_to_wire(told)),
                    ServerReply::SetupDone(done) => Body::SetupDone(setup::done_to_wire(done)),
                    ServerReply::VersionPlan(plan) => Body::VersionPlan(setup::plan_to_wire(plan)),
                    ServerReply::Activity(activity) => Body::Activity(activity_to_wire(activity)),
                    ServerReply::ChangedLines(lines) => Body::ChangedLines(lines_to_wire(lines)),
                    ServerReply::Leaks(leaks) => Body::Leaks(leaks::leaks_to_wire(leaks)),
                    ServerReply::Pushed { left } => Body::Pushed(wire::Pushed { left: *left }),
                    ServerReply::LeakSettings(settings) => {
                        Body::LeakSettings(leaks::settings_to_wire(settings))
                    }
                    ServerReply::Picture(png) => Body::Picture(wire::Picture { png: png.clone() }),
                    ServerReply::Combination(combination) => {
                        Body::Combination(combination_to_wire(combination))
                    }
                    ServerReply::Lines(lines) => Body::Lines(lines::to_wire(lines)),
                    ServerReply::Questions(list) => Body::Questions(questions::to_wire(list)),
                    ServerReply::Number(number) => Body::Number(*number),
                    ServerReply::Usage(usage) => Body::Usage(wire::UsageList {
                        usage: usage.iter().map(usage_to_wire).collect(),
                    }),
                    ServerReply::PullRequest(found) => Body::PullRequest(wire::PullRequestFound {
                        pull_request: found.as_deref().map(pull_request_to_wire),
                    }),
                    ServerReply::PullRequestDraft(draft) => {
                        Body::PullRequestDraft(forge::draft_to_wire(draft))
                    }
                    ServerReply::CheckLog(log) => Body::CheckLog(wire::CheckLog {
                        text: log.text.clone(),
                        cut: log.cut,
                    }),
                    ServerReply::Discussions(discussions) => {
                        Body::Discussions(forge::discussions_to_wire(discussions))
                    }
                    ServerReply::Document(document) => {
                        Body::Document(questions::document_to_wire(document))
                    }
                    ServerReply::Worktrees(worktrees) => Body::Worktrees(wire::WorktreeList {
                        worktrees: worktrees
                            .iter()
                            .map(|worktree| wire::Worktree {
                                repository: worktree.repository.clone(),
                                name: worktree.name.clone(),
                                path: worktree.path.clone(),
                                branch: worktree.branch.clone(),
                                head: worktree.head.clone(),
                                locked: worktree.locked,
                                missing: worktree.missing,
                                readiness: worktree.readiness.as_ref().map(|readiness| {
                                    wire::Readiness {
                                        summary: readiness.summary.clone(),
                                        ahead: readiness.ahead,
                                        behind: readiness.behind,
                                        session: name_of_session(readiness.session.as_ref()),
                                        goes_with_main: readiness.goes_with_main,
                                        in_the_way_of: readiness
                                            .in_the_way_of
                                            .clone()
                                            .unwrap_or_default(),
                                        in_the_way_known: readiness.in_the_way_of.is_some(),
                                        review: readiness
                                            .review
                                            .as_ref()
                                            .map(review::review_to_wire),
                                        card: review::card_to_wire(&readiness.card),
                                        pictures: readiness
                                            .pictures
                                            .as_ref()
                                            .map(pictures::pictures_to_wire),
                                    }
                                }),
                                update: worktree.update.as_ref().map(update_to_wire),
                                remote: worktree.remote.as_ref().map(|remote| wire::RemoteBranch {
                                    remote: remote.remote.clone(),
                                    exists: remote.exists,
                                    ahead: remote.ahead,
                                    behind: remote.behind,
                                    trouble: remote.trouble.clone(),
                                }),
                                together: worktree.together.as_ref().map(together_to_wire),
                                auto: worktree.auto.as_ref().map(auto::auto_to_wire),
                                review_off: !worktree.reviewed,
                                leaks: worktree.leaks,
                                proposals: worktree
                                    .proposals
                                    .iter()
                                    .map(proposal_to_wire)
                                    .collect(),
                                pull_request: worktree
                                    .pull_request
                                    .as_ref()
                                    .map(pull_request_to_wire),
                                by_pull_request: worktree.by_pull_request,
                                remains: worktree.remains.as_ref().map(remains_to_wire),
                                topic: worktree.topic.clone(),
                                mains: worktree
                                    .mains
                                    .iter()
                                    .map(|main| wire::OtherMain {
                                        computer: main.computer.clone(),
                                        ahead: main.ahead,
                                        behind: main.behind,
                                        trouble: main.trouble.clone(),
                                    })
                                    .collect(),
                            })
                            .collect(),
                    }),
                    ServerReply::Agents(agents) => Body::Agents(wire::AgentList {
                        agents: agents
                            .iter()
                            .map(|agent| wire::Agent {
                                name: agent.name.clone(),
                                label: agent.label.clone(),
                                program: agent.program.clone(),
                                installed: agent.installed,
                                offered: agent.offered,
                                preferred: agent.preferred,
                                reports_status: agent.reports_status,
                                can_be_told: agent.can_be_told,
                                models: agent.models.iter().map(model_to_wire).collect(),
                                takes_a_request: agent.takes_a_request,
                                converses: agent.converses,
                            })
                            .collect(),
                    }),
                },
            ),
            ServerMessage::Event(event) => (
                0,
                match event {
                    ServerEvent::SessionAdded(session) => Body::SessionEvent(wire::SessionEvent {
                        event: Some(session_event::Event::Added(session_to_wire(session))),
                    }),
                    ServerEvent::SessionChanged(session) => {
                        Body::SessionEvent(wire::SessionEvent {
                            event: Some(session_event::Event::Changed(session_to_wire(session))),
                        })
                    }
                    ServerEvent::SessionRemoved(session) => {
                        Body::SessionEvent(wire::SessionEvent {
                            event: Some(session_event::Event::Removed(session.0.clone())),
                        })
                    }
                    ServerEvent::Bell(session) => Body::TerminalEvent(wire::TerminalEvent {
                        session: session.0.clone(),
                        event: Some(terminal_event::Event::Bell(wire::Bell {})),
                    }),
                    ServerEvent::ClipboardStore { session, text } => {
                        Body::TerminalEvent(wire::TerminalEvent {
                            session: session.0.clone(),
                            event: Some(terminal_event::Event::ClipboardStore(text.clone())),
                        })
                    }
                    ServerEvent::WorktreesChanged => {
                        Body::WorktreesChanged(wire::WorktreesChanged {})
                    }
                    ServerEvent::AgentsChanged => Body::AgentsChanged(wire::AgentsChanged {}),
                    ServerEvent::QuestionsChanged => {
                        Body::QuestionsChanged(wire::QuestionsChanged {})
                    }
                    ServerEvent::MergedTogether(merged) => {
                        Body::MergedTogether(merged_to_wire(merged))
                    }
                    ServerEvent::UsageChanged => Body::UsageChanged(wire::UsageChanged {}),
                    ServerEvent::MainsChanged(mains) => Body::MainsChanged(mains_to_wire(mains)),
                    ServerEvent::Quitting => Body::Quitting(wire::Quitting {}),
                },
            ),
            ServerMessage::Unknown => return wire::ServerMessage::default(),
        };
        wire::ServerMessage {
            reply_to,
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::ServerMessage) -> Result<Self, ProtocolError> {
        use wire::server_message::Body;
        use wire::{session_event, terminal_event};
        let reply = |reply| ServerMessage::Reply {
            to: proto.reply_to,
            reply,
        };
        Ok(match proto.body {
            Some(Body::Ok(_)) => reply(ServerReply::Ok),
            Some(Body::Error(error)) => reply(ServerReply::Error(error_from_wire(error))),
            Some(Body::Conversation(answer)) => reply(ServerReply::Conversation(
                conversation::reply_from_wire(answer),
            )),
            Some(Body::Sessions(list)) => reply(ServerReply::Sessions(
                list.sessions
                    .into_iter()
                    .map(session_from_wire)
                    .collect::<Result<_, _>>()?,
            )),
            Some(Body::Session(session)) => {
                reply(ServerReply::Session(Box::new(session_from_wire(session)?)))
            }
            Some(Body::Frame(frame)) => reply(ServerReply::Frame(Frame(frame))),
            Some(Body::Repository(repository)) => {
                reply(ServerReply::Repository(repository_from_wire(repository)))
            }
            Some(Body::Repositories(list)) => reply(ServerReply::Repositories(
                list.repositories
                    .into_iter()
                    .map(repository_from_wire)
                    .collect(),
            )),
            Some(Body::ProposedName(proposed)) => reply(ServerReply::ProposedName(proposed.name)),
            Some(Body::Note(note)) => reply(ServerReply::Note(note.text)),
            Some(Body::Mains(list)) => reply(ServerReply::Mains(mains_from_wire(list))),
            Some(Body::Comparison(comparison)) => reply(ServerReply::Comparison(Comparison {
                branch: comparison.branch,
                base: comparison.base,
                ahead: comparison.ahead,
                review: comparison.review,
                unanswered: comparison.unanswered,
            })),
            Some(Body::Changes(changes)) => reply(ServerReply::Changes(changes_from_wire(changes))),
            Some(Body::Overview(overview)) => reply(ServerReply::Overview(Box::new(
                overview_from_wire(overview),
            ))),
            Some(Body::Setup(told)) => reply(ServerReply::Setup(setup::setup_from_wire(told))),
            Some(Body::SetupDone(done)) => {
                reply(ServerReply::SetupDone(setup::done_from_wire(done)))
            }
            Some(Body::VersionPlan(plan)) => {
                let plan = setup::plan_from_wire(plan);
                reply(ServerReply::VersionPlan(Box::new(plan)))
            }
            Some(Body::Decisions(list)) => {
                reply(ServerReply::Decisions(decisions::list_from_wire(list)))
            }
            Some(Body::Activity(activity)) => {
                reply(ServerReply::Activity(activity_from_wire(activity)?))
            }
            Some(Body::ChangedLines(lines)) => {
                reply(ServerReply::ChangedLines(lines_from_wire(lines)))
            }
            Some(Body::Leaks(leaks)) => reply(ServerReply::Leaks(leaks::leaks_from_wire(leaks))),
            Some(Body::Pushed(pushed)) => reply(ServerReply::Pushed { left: pushed.left }),
            Some(Body::LeakSettings(settings)) => reply(ServerReply::LeakSettings(
                leaks::settings_from_wire(settings),
            )),
            Some(Body::Picture(picture)) => reply(ServerReply::Picture(picture.png)),
            Some(Body::Combination(combination)) => {
                reply(ServerReply::Combination(combination_from_wire(combination)))
            }
            Some(Body::Lines(lines)) => reply(ServerReply::Lines(lines::from_wire(lines))),
            Some(Body::Questions(list)) => {
                reply(ServerReply::Questions(questions::from_wire(list)?))
            }
            Some(Body::Number(number)) => reply(ServerReply::Number(number)),
            Some(Body::Usage(list)) => reply(ServerReply::Usage(
                list.usage.into_iter().map(usage_from_wire).collect(),
            )),
            Some(Body::PullRequest(found)) => reply(ServerReply::PullRequest(
                found.pull_request.map(pull_request_from_wire).map(Box::new),
            )),
            Some(Body::PullRequestDraft(draft)) => reply(ServerReply::PullRequestDraft(Box::new(
                forge::draft_from_wire(draft),
            ))),
            Some(Body::CheckLog(log)) => reply(ServerReply::CheckLog(CheckLog {
                text: log.text,
                cut: log.cut,
            })),
            Some(Body::Discussions(list)) => {
                reply(ServerReply::Discussions(forge::discussions_from_wire(list)))
            }
            Some(Body::Document(document)) => reply(ServerReply::Document(
                questions::document_from_wire(document),
            )),
            Some(Body::Worktrees(list)) => reply(ServerReply::Worktrees(
                list.worktrees
                    .into_iter()
                    .map(|worktree| WorktreeInfo {
                        repository: worktree.repository,
                        name: worktree.name,
                        path: worktree.path,
                        branch: worktree.branch,
                        head: worktree.head,
                        locked: worktree.locked,
                        missing: worktree.missing,
                        readiness: worktree.readiness.map(|readiness| Readiness {
                            summary: readiness.summary,
                            ahead: readiness.ahead,
                            behind: readiness.behind,
                            session: session_named(readiness.session),
                            goes_with_main: readiness.goes_with_main,
                            in_the_way_of: readiness
                                .in_the_way_known
                                .then_some(readiness.in_the_way_of),
                            review: readiness.review.map(review::review_from_wire),
                            card: review::card_from_wire(readiness.card),
                            pictures: readiness.pictures.map(pictures::pictures_from_wire),
                        }),
                        update: worktree.update.map(update_from_wire),
                        remote: worktree.remote.map(|remote| RemoteBranch {
                            remote: remote.remote,
                            exists: remote.exists,
                            ahead: remote.ahead,
                            behind: remote.behind,
                            trouble: remote.trouble,
                        }),
                        together: worktree.together.map(together_from_wire),
                        auto: worktree.auto.map(auto::auto_from_wire),
                        reviewed: !worktree.review_off,
                        leaks: worktree.leaks,
                        proposals: worktree
                            .proposals
                            .into_iter()
                            .map(proposal_from_wire)
                            .collect(),
                        pull_request: worktree.pull_request.map(pull_request_from_wire),
                        by_pull_request: worktree.by_pull_request,
                        remains: worktree.remains.map(remains_from_wire),
                        topic: worktree.topic,
                        mains: worktree
                            .mains
                            .into_iter()
                            .map(|main| OtherMain {
                                computer: main.computer,
                                ahead: main.ahead,
                                behind: main.behind,
                                trouble: main.trouble,
                            })
                            .collect(),
                    })
                    .collect(),
            )),
            Some(Body::Agents(list)) => reply(ServerReply::Agents(
                list.agents
                    .into_iter()
                    .map(|agent| AgentInfo {
                        name: agent.name,
                        label: agent.label,
                        program: agent.program,
                        installed: agent.installed,
                        offered: agent.offered,
                        preferred: agent.preferred,
                        reports_status: agent.reports_status,
                        can_be_told: agent.can_be_told,
                        models: agent.models.into_iter().map(model_from_wire).collect(),
                        takes_a_request: agent.takes_a_request,
                        converses: agent.converses,
                    })
                    .collect(),
            )),
            Some(Body::SessionEvent(event)) => match event.event {
                Some(session_event::Event::Added(session)) => ServerMessage::Event(
                    ServerEvent::SessionAdded(Box::new(session_from_wire(session)?)),
                ),
                Some(session_event::Event::Changed(session)) => ServerMessage::Event(
                    ServerEvent::SessionChanged(Box::new(session_from_wire(session)?)),
                ),
                Some(session_event::Event::Removed(id)) => {
                    ServerMessage::Event(ServerEvent::SessionRemoved(session_id_from_wire(id)?))
                }
                None => ServerMessage::Unknown,
            },
            Some(Body::TerminalEvent(event)) => {
                let session = session_id_from_wire(event.session)?;
                match event.event {
                    Some(terminal_event::Event::Bell(_)) => {
                        ServerMessage::Event(ServerEvent::Bell(session))
                    }
                    Some(terminal_event::Event::ClipboardStore(text)) => {
                        ServerMessage::Event(ServerEvent::ClipboardStore { session, text })
                    }
                    None => ServerMessage::Unknown,
                }
            }
            Some(Body::WorktreesChanged(_)) => ServerMessage::Event(ServerEvent::WorktreesChanged),
            Some(Body::AgentsChanged(_)) => ServerMessage::Event(ServerEvent::AgentsChanged),
            Some(Body::QuestionsChanged(_)) => ServerMessage::Event(ServerEvent::QuestionsChanged),
            Some(Body::MergedTogether(merged)) => {
                ServerMessage::Event(ServerEvent::MergedTogether(merged_from_wire(merged)))
            }
            Some(Body::UsageChanged(_)) => ServerMessage::Event(ServerEvent::UsageChanged),
            Some(Body::MainsChanged(list)) => {
                ServerMessage::Event(ServerEvent::MainsChanged(mains_from_wire(list)))
            }
            Some(Body::Quitting(_)) => ServerMessage::Event(ServerEvent::Quitting),
            None => ServerMessage::Unknown,
        })
    }
}

impl WireMessage for HostRequest {
    type Proto = wire::ToHost;

    fn to_proto(&self) -> wire::ToHost {
        use wire::to_host::Body;
        let (subscription, body) = match self {
            HostRequest::NextFrame { subscription } => {
                (*subscription, Body::NextFrame(wire::NextFrame {}))
            }
            HostRequest::Unsubscribe { subscription } => {
                (*subscription, Body::Unsubscribe(wire::Unsubscribe {}))
            }
            HostRequest::Input {
                subscription,
                input,
            } => (*subscription, Body::Input(input_to_wire(input))),
            HostRequest::Resize(resize) => (0, Body::Resize(resize_to_wire(*resize))),
            HostRequest::Scroll {
                subscription,
                lines,
            } => (*subscription, Body::Scroll(wire::Scroll { lines: *lines })),
            HostRequest::SetPalette {
                subscription,
                palette,
            } => (*subscription, Body::SetPalette(palette_to_wire(palette))),
            HostRequest::ReadLines { subscription, read } => {
                (*subscription, Body::ReadLines(lines::read_to_wire(*read)))
            }
            HostRequest::Conversation {
                subscription,
                ticket,
                request,
            } => (
                *subscription,
                Body::Conversation(wire::ConversationAsked {
                    ticket: *ticket,
                    request: Some(conversation::request_to_wire(request)),
                }),
            ),
            HostRequest::Close => (0, Body::Close(wire::Close {})),
            HostRequest::AgentEvent(event) => (0, Body::AgentEvent(agent_event_to_wire(event))),
            HostRequest::Unknown => return wire::ToHost::default(),
        };
        wire::ToHost {
            subscription,
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::ToHost) -> Result<Self, ProtocolError> {
        use wire::to_host::Body;
        let subscription = proto.subscription;
        Ok(match proto.body {
            Some(Body::NextFrame(_)) => HostRequest::NextFrame { subscription },
            Some(Body::Unsubscribe(_)) => HostRequest::Unsubscribe { subscription },
            Some(Body::Input(input)) => HostRequest::Input {
                subscription,
                input: input_from_wire(input),
            },
            Some(Body::Resize(resize)) => HostRequest::Resize(resize_from_wire(resize)?),
            Some(Body::Scroll(scroll)) => HostRequest::Scroll {
                subscription,
                lines: scroll.lines,
            },
            Some(Body::SetPalette(palette)) => HostRequest::SetPalette {
                subscription,
                palette: palette_from_wire(palette)?,
            },
            Some(Body::ReadLines(read)) => HostRequest::ReadLines {
                subscription,
                read: lines::read_from_wire(read),
            },
            Some(Body::Conversation(asked)) => HostRequest::Conversation {
                subscription,
                ticket: asked.ticket,
                request: conversation::request_from_wire(asked.request.unwrap_or_default()),
            },
            Some(Body::Close(_)) => HostRequest::Close,
            Some(Body::AgentEvent(event)) => HostRequest::AgentEvent(agent_event_from_wire(event)),
            None => HostRequest::Unknown,
        })
    }
}

impl WireMessage for HostMessage {
    type Proto = wire::FromHost;

    fn to_proto(&self) -> wire::FromHost {
        use wire::from_host::Body;
        let (subscription, body) = match self {
            HostMessage::Info(session) => (0, Body::Info(session_to_wire(session))),
            HostMessage::Frame {
                subscription,
                frame,
            } => (*subscription, Body::Frame(frame.0.clone())),
            HostMessage::Bell => (0, Body::Bell(wire::Bell {})),
            HostMessage::ClipboardStore(text) => (0, Body::ClipboardStore(text.clone())),
            HostMessage::Lines {
                subscription,
                lines,
            } => (*subscription, Body::Lines(lines::to_wire(lines))),
            HostMessage::Conversation {
                subscription,
                ticket,
                reply,
            } => (
                *subscription,
                Body::Conversation(wire::ConversationAnswered {
                    ticket: *ticket,
                    reply: Some(conversation::reply_to_wire(reply)),
                }),
            ),
            HostMessage::Usage(usage) => (0, Body::Usage(usage_to_wire(usage))),
            HostMessage::Unknown => return wire::FromHost::default(),
        };
        wire::FromHost {
            subscription,
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::FromHost) -> Result<Self, ProtocolError> {
        use wire::from_host::Body;
        Ok(match proto.body {
            Some(Body::Info(session)) => HostMessage::Info(Box::new(session_from_wire(session)?)),
            Some(Body::Frame(frame)) => HostMessage::Frame {
                subscription: proto.subscription,
                frame: Frame(frame),
            },
            Some(Body::Bell(_)) => HostMessage::Bell,
            Some(Body::ClipboardStore(text)) => HostMessage::ClipboardStore(text),
            Some(Body::Lines(lines)) => HostMessage::Lines {
                subscription: proto.subscription,
                lines: lines::from_wire(lines),
            },
            Some(Body::Conversation(answered)) => HostMessage::Conversation {
                subscription: proto.subscription,
                ticket: answered.ticket,
                reply: conversation::reply_from_wire(answered.reply.unwrap_or_default()),
            },
            Some(Body::Usage(usage)) => HostMessage::Usage(usage_from_wire(usage)),
            None => HostMessage::Unknown,
        })
    }
}

fn session_to_wire(session: &SessionInfo) -> wire::Session {
    wire::Session {
        id: session.id.0.clone(),
        name: session.name.clone(),
        program: session.program.clone(),
        args: session.args.clone(),
        cwd: session.cwd.clone(),
        created_unix_ms: session.created_unix_ms,
        size: Some(size_to_wire(session.size)),
        title: session.title.clone(),
        exited: session.exit.is_some(),
        exit_code: session.exit.and_then(|exit| exit.code),
        pid: session.pid,
        status: match session.status {
            Status::None => wire::Status::Unspecified,
            Status::Idle => wire::Status::Idle,
            Status::Working => wire::Status::Working,
            Status::Waiting => wire::Status::Waiting,
            Status::Done => wire::Status::Done,
        } as i32,
        status_detail: session.status_detail.clone(),
        status_unix_ms: session.status_unix_ms,
        background_tasks: session.background_tasks,
        model: session.model.clone(),
        agent: session.agent.clone(),
        repository: session.repository.clone(),
        worktree: session.worktree.clone(),
        host_is_another_build: session.host_is_another_build,
        stopped: session.stopped,
        proposals: session.proposals.iter().map(proposal_to_wire).collect(),
        handovers: session.handovers.iter().map(handover_to_wire).collect(),
        reviewer: session.is_reviewer(),
        review: session.review_news().map(review::news_to_wire),
        conversation: session.conversation,
    }
}

fn handover_to_wire(handover: &Handover) -> wire::Handover {
    use wire::handover::Step;
    let (step, words) = match &handover.step {
        HandoverStep::Unknown => (Step::Unspecified, ""),
        HandoverStep::Held(why) => (Step::Held, why.as_str()),
        HandoverStep::Given => (Step::Given, ""),
        HandoverStep::Lost(why) => (Step::Lost, why.as_str()),
    };
    wire::Handover {
        id: handover.id,
        from: handover.from.0.clone(),
        to: handover.to.0.clone(),
        from_worktree: handover.from_worktree.clone(),
        to_worktree: handover.to_worktree.clone(),
        summary: handover.summary.clone(),
        message: handover.message.clone(),
        at_once: handover.at_once,
        step: step as i32,
        words: words.to_owned(),
    }
}

fn handover_from_wire(handover: wire::Handover) -> Result<Handover, ProtocolError> {
    use wire::handover::Step;
    let step = match handover.step() {
        Step::Unspecified => HandoverStep::Unknown,
        Step::Held => HandoverStep::Held(handover.words),
        Step::Given => HandoverStep::Given,
        Step::Lost => HandoverStep::Lost(handover.words),
    };
    Ok(Handover {
        id: handover.id,
        from: session_id_from_wire(handover.from)?,
        to: session_id_from_wire(handover.to)?,
        from_worktree: handover.from_worktree,
        to_worktree: handover.to_worktree,
        summary: handover.summary,
        message: handover.message,
        at_once: handover.at_once,
        step,
    })
}

pub(crate) fn error_to_wire(error: &ErrorReply) -> wire::Error {
    wire::Error {
        code: match error.code {
            ErrorCode::Unsupported => wire::ErrorCode::Unsupported,
            ErrorCode::NotFound => wire::ErrorCode::NotFound,
            ErrorCode::Failed => wire::ErrorCode::Failed,
            ErrorCode::Invalid => wire::ErrorCode::Invalid,
            ErrorCode::NotTrusted => wire::ErrorCode::NotTrusted,
            ErrorCode::Unknown => wire::ErrorCode::Unspecified,
        } as i32,
        message: error.message.clone(),
    }
}

pub(crate) fn error_from_wire(error: wire::Error) -> ErrorReply {
    ErrorReply {
        code: match wire::ErrorCode::try_from(error.code) {
            Ok(wire::ErrorCode::Unsupported) => ErrorCode::Unsupported,
            Ok(wire::ErrorCode::NotFound) => ErrorCode::NotFound,
            Ok(wire::ErrorCode::Failed) => ErrorCode::Failed,
            Ok(wire::ErrorCode::Invalid) => ErrorCode::Invalid,
            Ok(wire::ErrorCode::NotTrusted) => ErrorCode::NotTrusted,
            Ok(wire::ErrorCode::Unspecified) | Err(_) => ErrorCode::Unknown,
        },
        message: error.message,
    }
}

pub(crate) fn choice_to_wire(choice: &AgentChoice) -> wire::AgentChoice {
    wire::AgentChoice {
        agent: choice.agent.clone(),
        model: choice.model.clone(),
        effort: choice.effort.clone(),
    }
}

pub(crate) fn choice_from_wire(choice: wire::AgentChoice) -> AgentChoice {
    AgentChoice {
        agent: choice.agent,
        model: choice.model,
        effort: choice.effort,
    }
}

pub(crate) fn model_to_wire(model: &AgentModel) -> wire::AgentModel {
    wire::AgentModel {
        name: model.name.clone(),
        label: model.label.clone(),
        about: model.about.clone(),
        efforts: model.efforts.clone(),
        usual_effort: model.usual_effort.clone(),
    }
}

pub(crate) fn model_from_wire(model: wire::AgentModel) -> AgentModel {
    AgentModel {
        name: model.name,
        label: model.label,
        about: model.about,
        efforts: model.efforts,
        usual_effort: model.usual_effort,
    }
}

fn proposal_to_wire(proposal: &Proposal) -> wire::Proposal {
    wire::Proposal {
        id: proposal.id,
        name: proposal.name.clone(),
        summary: proposal.summary.clone(),
        message: proposal.message.clone(),
        agent: proposal.agent.clone(),
        model: proposal.model.clone(),
        effort: proposal.effort.clone(),
        worktree: proposal.worktree.clone(),
        from_worktree: proposal.from_worktree.clone(),
        topic: proposal.topic.clone(),
        beside: proposal.beside,
        taken_by: proposal.taken_by.clone(),
    }
}

fn proposal_from_wire(proposal: wire::Proposal) -> Proposal {
    Proposal {
        id: proposal.id,
        name: proposal.name,
        summary: proposal.summary,
        message: proposal.message,
        agent: proposal.agent,
        model: proposal.model,
        effort: proposal.effort,
        worktree: proposal.worktree,
        from_worktree: proposal.from_worktree,
        topic: proposal.topic,
        beside: proposal.beside,
        taken_by: proposal.taken_by,
    }
}

pub(crate) fn start_to_wire(start: &StartSession) -> wire::StartSession {
    wire::StartSession {
        env: env_to_wire(&start.env),
        size: Some(size_to_wire(start.size)),
        cell_width: u32::from(start.cell_pixels.0),
        cell_height: u32::from(start.cell_pixels.1),
        palette: start.palette.as_ref().map(palette_to_wire),
    }
}

pub(crate) fn start_from_wire(start: wire::StartSession) -> Result<StartSession, ProtocolError> {
    Ok(StartSession {
        env: env_from_wire(start.env),
        // A client that does not know its size yet gets the default.
        size: match start.size {
            Some(size) => size_from_wire(Some(size))?,
            None => GridSize::default(),
        },
        cell_pixels: cell_pixels_from_wire(start.cell_width, start.cell_height),
        palette: start.palette.map(palette_from_wire).transpose()?,
    })
}

fn env_to_wire(env: &[(String, String)]) -> Vec<wire::EnvVar> {
    env.iter()
        .map(|(name, value)| wire::EnvVar {
            name: name.clone(),
            value: value.clone(),
        })
        .collect()
}

fn env_from_wire(env: Vec<wire::EnvVar>) -> Vec<(String, String)> {
    env.into_iter()
        .map(|variable| (variable.name, variable.value))
        .collect()
}

fn repository_to_wire(repository: &RepositoryInfo) -> wire::Repository {
    wire::Repository {
        name: repository.name.clone(),
        path: repository.path.clone(),
        review_off: !repository.review,
        first_commits: repository.first_commits.clone(),
        pull_requests: repository.pull_requests,
    }
}

fn mains_to_wire(mains: &[MainBranch]) -> wire::MainList {
    wire::MainList {
        mains: mains
            .iter()
            .map(|main| wire::MainBranch {
                repository: main.repository.clone(),
                path: main.path.clone(),
                branch: main.branch.clone(),
                head: main.head.clone(),
                first_commits: main.first_commits.clone(),
            })
            .collect(),
    }
}

fn mains_from_wire(list: wire::MainList) -> Vec<MainBranch> {
    list.mains
        .into_iter()
        .map(|main| MainBranch {
            repository: main.repository,
            path: main.path,
            branch: main.branch,
            head: main.head,
            first_commits: main.first_commits,
        })
        .collect()
}

fn repository_from_wire(repository: wire::Repository) -> RepositoryInfo {
    RepositoryInfo {
        name: repository.name,
        path: repository.path,
        review: !repository.review_off,
        first_commits: repository.first_commits,
        pull_requests: repository.pull_requests,
    }
}

fn session_from_wire(session: wire::Session) -> Result<SessionInfo, ProtocolError> {
    Ok(SessionInfo {
        id: session_id_from_wire(session.id)?,
        name: session.name,
        program: session.program,
        args: session.args,
        cwd: session.cwd,
        created_unix_ms: session.created_unix_ms,
        size: size_from_wire(session.size)?,
        title: session.title,
        exit: session.exited.then_some(Exit {
            code: session.exit_code,
        }),
        pid: session.pid,
        agent: session.agent,
        // A status this version does not know says nothing it can show.
        status: match wire::Status::try_from(session.status) {
            Ok(wire::Status::Idle) => Status::Idle,
            Ok(wire::Status::Working) => Status::Working,
            Ok(wire::Status::Waiting) => Status::Waiting,
            Ok(wire::Status::Done) => Status::Done,
            Ok(wire::Status::Unspecified) | Err(_) => Status::None,
        },
        status_detail: session.status_detail,
        status_unix_ms: session.status_unix_ms,
        background_tasks: session.background_tasks,
        model: session.model,
        repository: session.repository,
        worktree: session.worktree,
        host_is_another_build: session.host_is_another_build,
        stopped: session.stopped,
        proposals: session
            .proposals
            .into_iter()
            .map(proposal_from_wire)
            .collect(),
        handovers: session
            .handovers
            .into_iter()
            .map(handover_from_wire)
            .collect::<Result<_, _>>()?,
        review: match (session.reviewer, session.review) {
            (true, _) => Some(SessionReview::Reviewer),
            (false, Some(news)) => Some(SessionReview::Author(review::news_from_wire(news))),
            (false, None) => None,
        },
        conversation: session.conversation,
    })
}

fn agent_event_to_wire(event: &AgentEvent) -> wire::AgentEvent {
    use wire::AgentEventKind as Kind;
    wire::AgentEvent {
        kind: match event.kind {
            AgentEventKind::Started => Kind::Started,
            AgentEventKind::TurnStarted => Kind::TurnStarted,
            AgentEventKind::Active => Kind::Active,
            AgentEventKind::Blocked => Kind::Blocked,
            AgentEventKind::Unblocked => Kind::Unblocked,
            AgentEventKind::TurnEnded => Kind::TurnEnded,
            AgentEventKind::Ended => Kind::Ended,
            AgentEventKind::Unknown => Kind::Unspecified,
        } as i32,
        detail: event.detail.clone(),
        key: event.key.clone(),
        conversation: event.conversation.clone(),
        background_tasks: event.background_tasks,
        model: event.model.clone(),
        takes_note: false,
        prompt: event.prompt.clone(),
        doing: event.doing.clone(),
    }
}

fn activity_to_wire(activity: &Activity) -> wire::Activity {
    let doing = |(session, what): &(SessionId, String)| wire::Doing {
        session: session.to_string(),
        what: what.clone(),
    };
    wire::Activity {
        number: activity.number,
        doing: activity.doing.iter().map(doing).collect(),
    }
}

fn activity_from_wire(activity: wire::Activity) -> Result<Activity, ProtocolError> {
    let doing = |doing: wire::Doing| Ok((session_id_from_wire(doing.session)?, doing.what));
    Ok(Activity {
        number: activity.number,
        doing: (activity.doing.into_iter().map(doing)).collect::<Result<_, ProtocolError>>()?,
    })
}

fn agent_event_from_wire(event: wire::AgentEvent) -> AgentEvent {
    use wire::AgentEventKind as Kind;
    AgentEvent {
        kind: match Kind::try_from(event.kind) {
            Ok(Kind::Started) => AgentEventKind::Started,
            Ok(Kind::TurnStarted) => AgentEventKind::TurnStarted,
            Ok(Kind::Active) => AgentEventKind::Active,
            Ok(Kind::Blocked) => AgentEventKind::Blocked,
            Ok(Kind::Unblocked) => AgentEventKind::Unblocked,
            Ok(Kind::TurnEnded) => AgentEventKind::TurnEnded,
            Ok(Kind::Ended) => AgentEventKind::Ended,
            Ok(Kind::Unspecified) | Err(_) => AgentEventKind::Unknown,
        },
        detail: event.detail,
        key: event.key,
        conversation: event.conversation,
        background_tasks: event.background_tasks,
        model: event.model,
        prompt: event.prompt,
        doing: event.doing,
    }
}

pub(crate) fn session_id_from_wire(id: String) -> Result<SessionId, ProtocolError> {
    if id.is_empty() {
        Err(ProtocolError::malformed("a session without an identifier"))
    } else {
        Ok(SessionId(id))
    }
}

fn size_to_wire(size: GridSize) -> wire::GridSize {
    wire::GridSize {
        cols: u32::from(size.cols),
        rows: u32::from(size.rows),
    }
}

fn size_from_wire(size: Option<wire::GridSize>) -> Result<GridSize, ProtocolError> {
    let size = size.ok_or_else(|| ProtocolError::malformed("a size is missing"))?;
    match (u16::try_from(size.cols), u16::try_from(size.rows)) {
        (Ok(cols), Ok(rows)) if cols > 0 && rows > 0 => Ok(GridSize::new(cols, rows)),
        _ => Err(ProtocolError::malformed(format!(
            "{} by {} is not the size of a terminal",
            size.cols, size.rows
        ))),
    }
}

/// A cell size too large to be one is treated as unknown.
fn cell_pixels_from_wire(width: u32, height: u32) -> (u16, u16) {
    match (u16::try_from(width), u16::try_from(height)) {
        (Ok(width), Ok(height)) => (width, height),
        _ => (0, 0),
    }
}

fn palette_to_wire(palette: &Palette) -> wire::Palette {
    let packed = |color: Rgb| u32::from_be_bytes([0, color.r, color.g, color.b]);
    wire::Palette {
        ansi: palette.ansi.iter().copied().map(packed).collect(),
        foreground: packed(palette.foreground),
        background: packed(palette.background),
        cursor: packed(palette.cursor),
    }
}

fn palette_from_wire(palette: wire::Palette) -> Result<Palette, ProtocolError> {
    let ansi: [u32; 16] = palette.ansi.try_into().map_err(|ansi: Vec<u32>| {
        ProtocolError::malformed(format!("a palette of {} colors, not 16", ansi.len()))
    })?;
    Ok(Palette {
        ansi: ansi.map(Rgb::from_hex),
        foreground: Rgb::from_hex(palette.foreground),
        background: Rgb::from_hex(palette.background),
        cursor: Rgb::from_hex(palette.cursor),
    })
}

fn input_to_wire(input: &Input) -> wire::Input {
    wire::Input {
        data: input.bytes.clone(),
        report: input.report,
    }
}

fn input_from_wire(input: wire::Input) -> Input {
    Input {
        bytes: input.data,
        report: input.report,
    }
}

fn resize_to_wire(resize: Resize) -> wire::Resize {
    wire::Resize {
        size: Some(size_to_wire(resize.size)),
        cell_width: u32::from(resize.cell_pixels.0),
        cell_height: u32::from(resize.cell_pixels.1),
    }
}

fn resize_from_wire(resize: wire::Resize) -> Result<Resize, ProtocolError> {
    Ok(Resize {
        size: size_from_wire(resize.size)?,
        cell_pixels: cell_pixels_from_wire(resize.cell_width, resize.cell_height),
    })
}

/// A session that may not be there, as it is written: nothing for none.
pub(crate) fn name_of_session(session: Option<&SessionId>) -> String {
    session.map(ToString::to_string).unwrap_or_default()
}

pub(crate) fn session_named(name: String) -> Option<SessionId> {
    (!name.is_empty()).then(|| SessionId::new(name))
}

fn remains_to_wire(remains: &Remains) -> wire::Remains {
    let program = |program: &ProgramThere| wire::ProgramThere {
        name: program.name.clone(),
        session: (program.session.as_ref()).map_or_else(String::new, ToString::to_string),
    };
    wire::Remains {
        commits: remains.commits,
        files: remains.files,
        changed_unix_ms: remains.changed_unix_ms,
        lately: remains.lately,
        programs: remains.programs.iter().map(program).collect(),
    }
}

fn remains_from_wire(remains: wire::Remains) -> Remains {
    let program = |program: wire::ProgramThere| ProgramThere {
        name: program.name,
        session: session_named(program.session),
    };
    Remains {
        commits: remains.commits,
        files: remains.files,
        changed_unix_ms: remains.changed_unix_ms,
        lately: remains.lately,
        programs: remains.programs.into_iter().map(program).collect(),
    }
}

fn update_to_wire(update: &Update) -> wire::Update {
    use wire::update::Step;
    let (step, words) = match &update.step {
        UpdateStep::Unknown => (Step::Unspecified, ""),
        UpdateStep::After(branch) => (Step::InLine, branch.as_str()),
        UpdateStep::Held(why) => (Step::Held, why.as_str()),
        UpdateStep::Asked => (Step::Asked, ""),
        UpdateStep::Blocked(why) => (Step::Blocked, why.as_str()),
        UpdateStep::Kept(why) => (Step::Kept, why.as_str()),
    };
    wire::Update {
        step: step as i32,
        words: words.to_owned(),
        session: name_of_session(update.session.as_ref()),
    }
}

fn update_from_wire(update: wire::Update) -> Update {
    use wire::update::Step;
    let step = match update.step() {
        Step::Unspecified => UpdateStep::Unknown,
        Step::InLine => UpdateStep::After(update.words),
        Step::Held => UpdateStep::Held(update.words),
        Step::Asked => UpdateStep::Asked,
        Step::Blocked => UpdateStep::Blocked(update.words),
        Step::Kept => UpdateStep::Kept(update.words),
    };
    Update {
        step,
        session: session_named(update.session),
    }
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig, Snapshot};

    use super::*;
    use crate::auto::{AutoRun, AutoState, AutoStep, AutoTopic, BeginAuto, ForeseeTopics};
    use crate::changes::{ChangedFile, ChangedLine, FileChange, FileExtent, LineChange};
    use crate::forge::{
        Approval, Audience, Check, CheckOutcome, DiscussionWords, OpenPullRequest, PullRequestState,
    };
    use crate::framing::{Receiver, Sender};
    use crate::overview::{Apart, BranchOverview, Readme, TopicFile, TopicFiles};
    use crate::setup::{
        SetupAbout, SetupAgent, SetupDirect, SetupLine, SetupState, SetupWrite, VersionMade,
        VersionName,
    };
    use crate::together::{
        Candidate, CombinedMember, Conflict, MergeTogether, TogetherMember, TogetherStep,
    };

    fn session(id: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: "review".to_owned(),
            program: "claude".to_owned(),
            args: vec!["--continue".to_owned()],
            cwd: "/home/someone/project".to_owned(),
            created_unix_ms: 1_798_000_000_000,
            size: GridSize::new(112, 34),
            title: "✳ Review the parser".to_owned(),
            exit: None,
            pid: 4242,
            agent: String::new(),
            status: Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: vec![Proposal {
                id: 1_798_000_000_001,
                name: "falling-bones".to_owned(),
                summary: "Animate what is merged".to_owned(),
                message: "Draw it first.\nThen wait.".to_owned(),
                agent: "claude".to_owned(),
                model: "opus".to_owned(),
                effort: "high".to_owned(),
                worktree: "falling-bones".to_owned(),
                from_worktree: "scroll".to_owned(),
                topic: "bones".to_owned(),
                beside: true,
                taken_by: "an agent in wings".to_owned(),
            }],
            handovers: [
                HandoverStep::Held("its agent is at work".to_owned()),
                HandoverStep::Given,
                HandoverStep::Lost("its session was closed".to_owned()),
            ]
            .map(handover)
            .to_vec(),
            review: None,
            conversation: false,
        }
    }

    fn handover(step: HandoverStep) -> Handover {
        Handover {
            id: 1_798_000_000_002,
            from: SessionId::new("3"),
            to: SessionId::new("4"),
            from_worktree: String::new(),
            to_worktree: "bones".to_owned(),
            summary: "Turn the bones".to_owned(),
            message: "Slowly.\nAnd once.".to_owned(),
            at_once: true,
            step,
        }
    }

    fn in_a_worktree(id: &str) -> SessionInfo {
        SessionInfo {
            repository: "gypaete".to_owned(),
            worktree: "fix-scroll".to_owned(),
            host_is_another_build: true,
            ..session(id)
        }
    }

    fn mains() -> Vec<MainBranch> {
        vec![
            MainBranch {
                repository: "gypaete".to_owned(),
                path: "/home/someone/Code/gypaete".to_owned(),
                branch: "main".to_owned(),
                head: "1090fda".to_owned(),
                first_commits: vec!["aa01".to_owned()],
            },
            MainBranch::default(),
        ]
    }

    fn repository() -> RepositoryInfo {
        RepositoryInfo {
            name: "gypaete".to_owned(),
            path: "/home/someone/Code/gypaete".to_owned(),
            review: true,
            first_commits: vec!["4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned()],
            pull_requests: true,
        }
    }

    fn with_status(id: &str, status: Status, detail: &str) -> SessionInfo {
        SessionInfo {
            agent: "claude".to_owned(),
            status,
            status_detail: detail.to_owned(),
            status_unix_ms: 1_798_000_060_000,
            background_tasks: u32::from(status == Status::Working),
            model: "claude-opus-5-5".to_owned(),
            ..session(id)
        }
    }

    fn blocked() -> AgentEvent {
        AgentEvent::new(AgentEventKind::Blocked)
            .detail("Bash: run the tests")
            .key("a96863dc")
            .conversation("bd1928a8-ced5-4400-81de-0b47fdcbde8e")
            .model("claude-opus-5-5")
    }

    /// A session nothing runs in: what the daemon kept of it.
    fn stopped(id: &str) -> SessionInfo {
        SessionInfo {
            stopped: true,
            proposals: Vec::new(),
            handovers: Vec::new(),
            pid: 0,
            size: GridSize::default(),
            ..session(id)
        }
    }

    fn exited(id: &str, code: Option<u32>) -> SessionInfo {
        SessionInfo {
            exit: Some(Exit { code }),
            ..session(id)
        }
    }

    fn frame() -> Frame {
        let mut emulator = Emulator::new(GridSize::new(8, 2), EmulatorConfig::default());
        emulator.advance(b"hello");
        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        Frame::diff(None, &snapshot).expect("frame")
    }

    fn input() -> Input {
        Input {
            bytes: b"ls\r".to_vec(),
            report: false,
        }
    }

    fn resize() -> Resize {
        Resize {
            size: GridSize::new(100, 30),
            cell_pixels: (9, 18),
        }
    }

    /// Sends each message through a stream and checks what comes out.
    fn round_trip<M: WireMessage + PartialEq + fmt::Debug>(messages: Vec<M>) {
        let mut stream = Vec::new();
        let mut sender = Sender::new(&mut stream);
        for message in &messages {
            sender.send(message).expect("send");
        }
        let mut receiver = Receiver::<_, M>::new(stream.as_slice());
        for message in &messages {
            assert_eq!(&receiver.receive().expect("receive"), message);
        }
        assert!(matches!(receiver.receive(), Err(ProtocolError::Closed)));
    }

    #[test]
    fn client_messages_round_trip() {
        let id = SessionId::new("s1");
        let requests = vec![
            ClientRequest::ListSessions,
            ClientRequest::Subscribe,
            ClientRequest::CreateSession(CreateSession {
                program: "claude".to_owned(),
                args: vec!["--continue".to_owned()],
                cwd: "/tmp".to_owned(),
                env: vec![("PATH".to_owned(), "/bin".to_owned())],
                size: GridSize::new(112, 34),
                cell_pixels: (9, 18),
                name: "review".to_owned(),
                agent: "claude".to_owned(),
                worktree: None,
                palette: Some(Palette::marble()),
                proposal: 1_798_000_000_001,
                choice: Some(AgentChoice {
                    agent: "codex".to_owned(),
                    model: "gpt-6-luna".to_owned(),
                    effort: "low".to_owned(),
                }),
                conversation: true,
                trusted: true,
                fresh: true,
                topic: "wheel".to_owned(),
            }),
            ClientRequest::CreateSession(CreateSession {
                worktree: Some(InWorktree {
                    repository: "gypaete".to_owned(),
                    branch: "feat/scroll".to_owned(),
                    base: "origin/main".to_owned(),
                }),
                ..CreateSession::default()
            }),
            // A worktree that says nothing more is still one.
            ClientRequest::CreateSession(CreateSession {
                worktree: Some(InWorktree::default()),
                ..CreateSession::default()
            }),
            ClientRequest::Attach(id.clone()),
            ClientRequest::Detach(id.clone()),
            ClientRequest::NextFrame(id.clone()),
            ClientRequest::Input {
                session: id.clone(),
                input: input(),
            },
            ClientRequest::Resize {
                session: id.clone(),
                resize: resize(),
            },
            ClientRequest::Scroll {
                session: id.clone(),
                lines: -3,
            },
            ClientRequest::SetPalette {
                session: id.clone(),
                palette: Palette::porphyry(),
            },
            ClientRequest::ReadLines {
                session: id.clone(),
                read: read(),
            },
            ClientRequest::CloseSession(id.clone()),
            ClientRequest::AgentEvent {
                session: id.clone(),
                event: blocked(),
                takes_note: true,
            },
            ClientRequest::AgentEvent {
                session: id,
                event: AgentEvent::new(AgentEventKind::Unknown),
                takes_note: false,
            },
            ClientRequest::TellAgent {
                session: SessionId::new("3"),
                words: "Rename it.".to_owned(),
                besides: "src/a.rs, line 3\n+let x = 1;\n".to_owned(),
            },
            ClientRequest::AddRepository {
                path: "/home/someone/Code/gypaete/docs".to_owned(),
                name: String::new(),
            },
            ClientRequest::AddRepository {
                path: "/srv/checkout".to_owned(),
                name: "site".to_owned(),
            },
            ClientRequest::RemoveRepository {
                name: "site".to_owned(),
            },
            ClientRequest::Propose {
                session: SessionId::new("3"),
                proposal: Proposal {
                    name: "falling-bones".to_owned(),
                    message: "Draw it first.".to_owned(),
                    ..Proposal::default()
                },
            },
            ClientRequest::DismissProposal {
                id: 7,
                reason: "Done here already.".to_owned(),
                started: true,
            },
            ClientRequest::HandOver {
                from: SessionId::new("3"),
                to: SessionId::new("4"),
                summary: "Turn the bones".to_owned(),
                message: "Slowly.\nAnd once.".to_owned(),
                at_once: true,
            },
            ClientRequest::HoldProposal { id: 7, held: true },
            ClientRequest::EndHandover {
                id: 8,
                withdraw: true,
            },
            ClientRequest::UpdateWorktree {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
            },
            ClientRequest::LeaveWorktree {
                repository: "gypaete".to_owned(),
                name: String::new(),
            },
            ClientRequest::ListRepositories,
            ClientRequest::ListWorktrees {
                repository: String::new(),
            },
            ClientRequest::ListWorktrees {
                repository: "gypaete".to_owned(),
            },
            ClientRequest::RemoveWorktree {
                repository: "/home/someone/Code/gypaete".to_owned(),
                name: "fix-scroll".to_owned(),
                force: true,
                close: Vec::new(),
                delete_branch: false,
                finished_at: "1090fda".to_owned(),
            },
            ClientRequest::RemoveWorktree {
                repository: "gypaete".to_owned(),
                name: "fix-scroll".to_owned(),
                force: false,
                close: vec![SessionId::new("3"), SessionId::new("12")],
                delete_branch: true,
                finished_at: String::new(),
            },
            ClientRequest::RelocateRepository {
                name: "gypaete".to_owned(),
                path: "/srv/code/gypaete".to_owned(),
            },
            ClientRequest::MoveRepository {
                name: "gypaete".to_owned(),
                before: "site".to_owned(),
            },
            ClientRequest::MoveRepository {
                name: "gypaete".to_owned(),
                before: String::new(),
            },
            ClientRequest::MoveWorktree {
                repository: "gypaete".to_owned(),
                name: "fix-scroll".to_owned(),
                before: "tarn".to_owned(),
            },
            ClientRequest::MoveWorktree {
                repository: "gypaete".to_owned(),
                name: "fix-scroll".to_owned(),
                before: String::new(),
            },
            ClientRequest::ProposeWorktree {
                repository: "gypaete".to_owned(),
            },
            ClientRequest::CompareWorktree {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
            },
            ClientRequest::ListChanges {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
            },
            ClientRequest::PushBranch {
                repository: "gypaete".to_owned(),
                name: String::new(),
                commit: "16e6af1".to_owned(),
            },
            ClientRequest::PullBranch {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
            },
            ClientRequest::FetchRemotes {
                repository: "gypaete".to_owned(),
                unless_within_seconds: 0,
            },
            ClientRequest::FetchRemotes {
                repository: String::new(),
                unless_within_seconds: 300,
            },
            ClientRequest::ReadPicture(crate::ReadPicture {
                repository: "gypaete".to_owned(),
                kept: "0123456789abcdef".to_owned(),
                scene: "merge".to_owned(),
            }),
            ClientRequest::ReadOverview {
                repository: "gypaete".to_owned(),
            },
            ClientRequest::ReadDecisions {
                repository: "gypaete".to_owned(),
                other_mains: vec!["0f1e2d".to_owned()],
            },
            ClientRequest::ReadDecisionDocument(ReadDecisionDocument {
                repository: "gypaete".to_owned(),
                worktree: "tarn".to_owned(),
                document: "docs/study.md".to_owned(),
            }),
            ClientRequest::Setup(SetupRequest {
                repository: "gypaete".to_owned(),
                about: SetupAbout::Read,
            }),
            ClientRequest::Setup(SetupRequest {
                repository: "gypaete".to_owned(),
                about: SetupAbout::Skip {
                    key: "licence".to_owned(),
                    skipped: true,
                },
            }),
            ClientRequest::Setup(SetupRequest {
                repository: "gypaete".to_owned(),
                about: SetupAbout::Settle {
                    key: "licence".to_owned(),
                    seen: "1f".to_owned(),
                },
            }),
            ClientRequest::Setup(SetupRequest {
                repository: "gypaete".to_owned(),
                about: SetupAbout::PlanVersion {
                    name: "v0.3.0".to_owned(),
                },
            }),
            ClientRequest::Setup(SetupRequest {
                repository: "gypaete".to_owned(),
                about: SetupAbout::MakeVersion(VersionMade {
                    name: "v0.3.0".to_owned(),
                    seen: "9c".to_owned(),
                    notes: "The third.".to_owned(),
                    push: true,
                }),
            }),
            ClientRequest::LookForLeaks(LookForLeaks {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
                push: true,
                env: vec![("LANG".to_owned(), "C".to_owned())],
            }),
            ClientRequest::SetLeaks {
                repository: "gypaete".to_owned(),
                on: true,
            },
            ClientRequest::ReadLeakSettings,
            ClientRequest::NextActivity { seen: 7 },
            ClientRequest::AgentEvent {
                session: SessionId::new("3"),
                event: AgentEvent::new(AgentEventKind::Active).doing("Edits view.rs"),
                takes_note: false,
            },
            ClientRequest::ReadChange(ReadChange {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
                base: "1090fda".to_owned(),
                head: "16e6af1".to_owned(),
                file: changed_files().remove(1),
                skip: 2000,
            }),
            ClientRequest::CommitChanges(CommitChanges {
                repository: "gypaete".to_owned(),
                name: String::new(),
                head: "16e6af1".to_owned(),
                paths: vec!["README.md".to_owned(), "docs/old.md".to_owned()],
                message: "docs: what was left\n\nTwo lines.".to_owned(),
            }),
            ClientRequest::MarkReady {
                directory: "/data/worktrees/gypaete/tarn".to_owned(),
                summary: "the wheel scrolls the right way".to_owned(),
                session: None,
                answers: Vec::new(),
                card: Card {
                    for_you: "The wheel scrolls the page.".to_owned(),
                    not_done: "Nothing for touchpads.".to_owned(),
                    ..Card::default()
                },
            },
            ClientRequest::MarkReady {
                directory: "/data/worktrees/gypaete/tarn".to_owned(),
                summary: String::new(),
                session: Some(SessionId::new("s7")),
                answers: Vec::new(),
                card: Card::default(),
            },
            ClientRequest::MergeWorktree {
                repository: "gypaete".to_owned(),
                name: "tarn".to_owned(),
                head: "16e6af1".to_owned(),
                close: vec![SessionId::new("s7"), SessionId::new("s8")],
                delete_branch: true,
            },
            ClientRequest::UnmarkReady {
                directory: "/data/worktrees/gypaete/tarn".to_owned(),
            },
            together(TogetherRequest::Try(candidates())),
            together(TogetherRequest::Merge(MergeTogether {
                worktrees: candidates(),
                close: vec![SessionId::new("s7")],
                delete_branches: true,
                start: start(),
                then: vec![Candidate {
                    name: "wren".to_owned(),
                    head: "aa01".to_owned(),
                }],
                seen: vec!["16e6af1".to_owned()],
                unanswered: vec![27, 31],
            })),
            together(TogetherRequest::Cancel),
            auto(AutoRequest::Begin(BeginAuto {
                topics: vec!["one".to_owned(), "two".to_owned()],
                choice: AgentChoice {
                    agent: "claude".to_owned(),
                    model: "opus".to_owned(),
                    effort: "high".to_owned(),
                },
                keep_going: true,
                start: start(),
            })),
            auto(AutoRequest::Stop { now: true }),
            auto(AutoRequest::SetMost(4)),
            auto(AutoRequest::Dismiss),
            auto(AutoRequest::Foresee(ForeseeTopics {
                topics: vec!["wheel".to_owned()],
                start: StartSession::default(),
                mark: 7,
            })),
            auto(AutoRequest::Unknown),
            ClientRequest::Foreseen {
                session: SessionId::new("s7"),
                topics: vec![
                    ForeseenTopic {
                        name: "one".to_owned(),
                        files: Some(vec!["src/a.rs".to_owned()]),
                    },
                    ForeseenTopic {
                        name: "two".to_owned(),
                        files: None,
                    },
                ],
            },
            together(TogetherRequest::Repair(start())),
            together(TogetherRequest::Agree {
                head: "16e6af1".to_owned(),
            }),
            together(TogetherRequest::WriteCheck(StartSession::default())),
            together(TogetherRequest::OnceReviewed {
                worktree: Candidate {
                    name: "tarn".to_owned(),
                    head: "16e6af1".to_owned(),
                },
                start: start(),
            }),
            together(TogetherRequest::NotOnceReviewed(Candidate {
                name: "tarn".to_owned(),
                head: "16e6af1".to_owned(),
            })),
            together(TogetherRequest::Unknown),
            pull_request(PullRequestRequest::Read),
            pull_request(PullRequestRequest::Open(OpenPullRequest {
                head: "16e6af1".to_owned(),
                title: "The wheel scrolls".to_owned(),
                text: "It *does*.".to_owned(),
                draft: true,
            })),
            pull_request(PullRequestRequest::ReadLog {
                job: "149".to_owned(),
            }),
            pull_request(PullRequestRequest::ReadDiscussions),
            pull_request(PullRequestRequest::TellCheck {
                job: "149".to_owned(),
            }),
            pull_request(PullRequestRequest::TellDiscussions {
                ids: vec!["T1".to_owned(), "C2".to_owned()],
            }),
            pull_request(PullRequestRequest::Prepare),
            pull_request(PullRequestRequest::Unknown),
            ClientRequest::SetPullRequests {
                repository: "app".to_owned(),
                on: true,
            },
            ClientRequest::RenameBranch {
                repository: "gypaete".to_owned(),
                worktree: "marmot".to_owned(),
                branch: "fix/scroll".to_owned(),
            },
            ClientRequest::ListAgents {
                path: String::new(),
            },
            ClientRequest::ListAgents {
                path: "/usr/local/bin:/usr/bin".to_owned(),
            },
            ClientRequest::SetAgents {
                offered: vec!["claude".to_owned(), "codex".to_owned()],
                preferred: "claude".to_owned(),
            },
            ClientRequest::ReportUsage {
                session: SessionId::new("s1"),
                usage: Usage {
                    agent: "claude".to_owned(),
                    limits: vec![crate::UsageLimit {
                        minutes: crate::UsageLimit::FIVE_HOURS,
                        used_percent: 23.5,
                        resets_at: 1_798_161_000,
                    }],
                    mark: "1293".to_owned(),
                    told_at: 0,
                },
            },
            ClientRequest::ListUsage,
            ClientRequest::SetAgents {
                offered: Vec::new(),
                preferred: String::new(),
            },
            ClientRequest::StopDaemon,
            ClientRequest::Quit,
            ClientRequest::ListMains { follow: true },
            ClientRequest::ListMains { follow: false },
            ClientRequest::JoinMain {
                repository: "gypaete".to_owned(),
                computer: "desktop".to_owned(),
                start: start(),
            },
            ClientRequest::ComesFrom {
                computer: "desktop".to_owned(),
            },
            ClientRequest::StartSession {
                session: SessionId::new("s1"),
                start: start(),
            },
            ClientRequest::StartSession {
                session: SessionId::new("s2"),
                start: StartSession::default(),
            },
            ClientRequest::SwitchSession {
                session: SessionId::new("s2"),
                switch: SwitchSession {
                    conversation: true,
                    start: start(),
                    trusted: true,
                },
            },
            ClientRequest::Unknown,
        ];
        let questions = questions::tests::requests();
        let conversation = conversation::tests::requests().into_iter().map(|request| {
            ClientRequest::Conversation {
                session: SessionId::new("s1"),
                request,
            }
        });
        round_trip(
            requests
                .into_iter()
                .chain(questions.into_iter().map(ClientRequest::Questions))
                .chain(conversation)
                .zip(1..)
                .map(|(request, id)| ClientMessage { id, request })
                .collect(),
        );
    }

    fn start() -> StartSession {
        StartSession {
            env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
            size: GridSize::new(132, 43),
            cell_pixels: (9, 18),
            palette: Some(Palette::porphyry()),
        }
    }

    fn pull_request(request: PullRequestRequest) -> ClientRequest {
        ClientRequest::PullRequest {
            repository: "gypaete".to_owned(),
            name: "tarn".to_owned(),
            request,
        }
    }

    /// Pull requests in every state, with every decision and every outcome.
    fn pull_requests() -> Vec<PullRequest> {
        let decided = [
            (PullRequestState::Unknown, Approval::None),
            (PullRequestState::Draft, Approval::Awaited),
            (PullRequestState::Open, Approval::Approved),
            (PullRequestState::Merged, Approval::ChangesAsked),
            (PullRequestState::Closed, Approval::None),
        ];
        let outcomes = [
            CheckOutcome::Unknown,
            CheckOutcome::Running,
            CheckOutcome::Passed,
            CheckOutcome::Failed,
            CheckOutcome::Skipped,
            CheckOutcome::Cancelled,
        ];
        let checks = outcomes.map(|outcome| Check {
            name: "tests".to_owned(),
            workflow: "CI".to_owned(),
            outcome,
            url: "https://example.org/run".to_owned(),
            job: "149".to_owned(),
        });
        decided
            .map(|(state, decision)| PullRequest {
                number: 12,
                url: "https://example.org/12".to_owned(),
                title: "The wheel scrolls".to_owned(),
                state,
                head: "16e6af1".to_owned(),
                base: "main".to_owned(),
                decision,
                conflicts: state == PullRequestState::Draft,
                can_be_merged: state == PullRequestState::Open,
                told: 2,
                told_of_head: state == PullRequestState::Open,
                checks: checks.to_vec(),
            })
            .to_vec()
    }

    fn auto(request: AutoRequest) -> ClientRequest {
        ClientRequest::Auto {
            repository: "gypaete".to_owned(),
            request,
        }
    }

    fn together(request: TogetherRequest) -> ClientRequest {
        ClientRequest::Together {
            repository: "gypaete".to_owned(),
            request,
        }
    }

    fn candidates() -> Vec<Candidate> {
        let one = |name: &str, head: &str| Candidate {
            name: name.to_owned(),
            head: head.to_owned(),
        };
        vec![one("tarn", "16e6af1"), one("ibex", "1090fda")]
    }

    /// Worktrees that are being merged, at one step after the other.
    fn being_merged() -> Vec<WorktreeInfo> {
        let steps = [
            TogetherStep::Unknown,
            TogetherStep::Testing,
            TogetherStep::Merging,
            TogetherStep::Failed("exit code 1".to_owned()),
            TogetherStep::Repairing,
            TogetherStep::Reviewing,
            TogetherStep::Passed(String::new()),
            TogetherStep::Stopped("main has another branch".to_owned()),
        ];
        let at = |step| WorktreeInfo {
            repository: "gypaete".to_owned(),
            together: Some(Together {
                step,
                base: "main".to_owned(),
                members: vec![TogetherMember {
                    name: "tarn".to_owned(),
                    branch: "tarn".to_owned(),
                    summary: "the wheel scrolls".to_owned(),
                    commits: 3,
                }],
                tests: Some(SessionId::new("s9")),
                agent: None,
                repairs: 1,
                leaks: vec![crate::Leak {
                    path: "src/tabs.rs".to_owned(),
                    line: 12,
                    kind: "e-mail address".to_owned(),
                    commit: "16e6af1".to_owned(),
                }],
                more_leaks: 4,
                review: Some(crate::Review {
                    round: 2,
                    head: "bb".to_owned(),
                    ..crate::Review::default()
                }),
            }),
            ..WorktreeInfo::default()
        };
        steps.map(at).into()
    }

    /// One of each kind.
    fn changed_files() -> Vec<ChangedFile> {
        let file = ChangedFile {
            path: "src/lib.rs".to_owned(),
            old_path: String::new(),
            kind: FileChange::Modified,
            extent: FileExtent::Lines {
                added: 12,
                removed: 3,
            },
            uncommitted: false,
            untracked: false,
            modes: (0o100_644, 0o100_755),
        };
        vec![
            file.clone(),
            ChangedFile {
                old_path: "src/main.rs".to_owned(),
                kind: FileChange::Renamed,
                ..file.clone()
            },
            ChangedFile {
                kind: FileChange::Deleted,
                extent: FileExtent::Binary,
                modes: (0o120_000, 0),
                ..file.clone()
            },
            ChangedFile {
                kind: FileChange::Added,
                extent: FileExtent::Large,
                uncommitted: true,
                untracked: true,
                ..file.clone()
            },
            ChangedFile {
                kind: FileChange::Conflicted,
                extent: FileExtent::default(),
                uncommitted: true,
                ..file
            },
        ]
    }

    #[test]
    fn server_messages_round_trip() {
        let id = SessionId::new("s1");
        let mut replies = vec![
            ServerReply::Ok,
            ServerReply::Error(ErrorReply::new(ErrorCode::NotFound, "no such session: s9")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Unsupported, "")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Failed, "program not found")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Invalid, "bad")),
            ServerReply::Error(ErrorReply::new(ErrorCode::NotTrusted, "not yet")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Unknown, "?")),
            ServerReply::Sessions(vec![
                session("s1"),
                exited("s2", Some(1)),
                exited("s3", None),
                stopped("s4"),
                with_status("s4", Status::Idle, ""),
                with_status("s5", Status::Working, ""),
                with_status("s6", Status::Waiting, "Which color do you prefer?"),
                with_status("s7", Status::Done, "ok"),
                in_a_worktree("s8"),
            ]),
            ServerReply::Sessions(Vec::new()),
            ServerReply::Session(Box::new(session("s1"))),
            ServerReply::Frame(frame()),
            ServerReply::Repository(repository()),
            ServerReply::Repositories(vec![repository()]),
            ServerReply::Repositories(Vec::new()),
            ServerReply::ProposedName("marmot".to_owned()),
            ServerReply::Note("It was dismissed.".to_owned()),
            ServerReply::Mains(mains()),
            ServerReply::Mains(Vec::new()),
            ServerReply::Lines(some_lines()),
            ServerReply::Questions(questions::tests::list()),
            ServerReply::Number(12),
            ServerReply::Document(Document {
                name: "0043.md".to_owned(),
                text: "# ADR\n".to_owned(),
                path: String::new(),
            }),
            ServerReply::Lines(Vec::new()),
            ServerReply::Comparison(Comparison {
                branch: "tarn".to_owned(),
                base: "main".to_owned(),
                ahead: 3,
                review: 0,
                unanswered: vec![27],
            }),
            ServerReply::Changes(WorktreeChanges::default()),
            ServerReply::Changes(WorktreeChanges {
                branch: "tarn".to_owned(),
                base_branch: "main".to_owned(),
                base: "1090fda".to_owned(),
                head: "16e6af1".to_owned(),
                commits: 3,
                files: changed_files(),
                left_out: 12,
                touches: vec!["the window".to_owned()],
                untouched: vec!["the daemon".to_owned()],
                areas_named: true,
                checked: true,
                since_reviewed: 2,
            }),
            ServerReply::Overview(Box::default()),
            ServerReply::VersionPlan(Box::default()),
            ServerReply::VersionPlan(Box::new(VersionPlan {
                name: "v0.3.0".to_owned(),
                names: vec![VersionName {
                    name: "v0.3.0".to_owned(),
                    what: "Something new".to_owned(),
                }],
                last: "v0.2.0".to_owned(),
                head: "16e6af1".to_owned(),
                branch: "main".to_owned(),
                notes: "v0.3.0\n\n- feat: more\n".to_owned(),
                remarks: vec!["Cargo.toml says 0.2.0.".to_owned()],
                trouble: "It is there already.".to_owned(),
                leaves: "It goes to host.example.".to_owned(),
                starts: "Nothing starts.".to_owned(),
                agent: Some(SetupAgent {
                    branch: "version".to_owned(),
                    request: "Change the number.".to_owned(),
                }),
                seen: "9c".to_owned(),
            })),
            ServerReply::SetupDone(SetupDone {
                said: "It is written.".to_owned(),
                worktree: "licence".to_owned(),
            }),
            ServerReply::Setup(Setup::default()),
            ServerReply::Setup(Setup {
                lines: vec![
                    SetupLine::default(),
                    SetupLine {
                        key: "licence".to_owned(),
                        group: "The project".to_owned(),
                        title: "What others may do with it".to_owned(),
                        technical: "LICENSE".to_owned(),
                        state: SetupState::ToCorrect,
                        found: "It is empty".to_owned(),
                        brings: "Others know.".to_owned(),
                        implies: vec!["One file".to_owned()],
                        needs: "Choose one.".to_owned(),
                        skipped: true,
                        agent: Some(SetupAgent {
                            branch: "licence".to_owned(),
                            request: "Ask which one.".to_owned(),
                        }),
                        direct: Some(SetupDirect {
                            what: "In a worktree.".to_owned(),
                            writes: vec![SetupWrite {
                                what: "LICENSE, a new file".to_owned(),
                                text: "Do as you like.".to_owned(),
                            }],
                            runs: vec!["true".to_owned()],
                            leaves: "Nothing.".to_owned(),
                            label: "Write it".to_owned(),
                            seen: "1f".to_owned(),
                        }),
                        under_way: "licence".to_owned(),
                        places: vec!["a key · src/a.rs, line 3".to_owned()],
                    },
                ],
            }),
            ServerReply::Decisions(DecisionList {
                decisions: vec![crate::Decision::default(), decisions::tests::decision()],
                left_out: 3,
                settled: vec!["phone: Where?".to_owned()],
            }),
            ServerReply::Activity(Activity::default()),
            ServerReply::Activity(Activity {
                number: 7,
                doing: vec![(SessionId::new("3"), "Edits view.rs".to_owned())],
            }),
            ServerReply::Overview(Box::new(Overview {
                repository: "gypaete".to_owned(),
                branch: "main".to_owned(),
                commits: 412,
                days: vec![0, 3, 12],
                branches: [None, Some(String::new()), Some("tarn".to_owned())]
                    .map(|worktree| BranchOverview {
                        name: "tarn".to_owned(),
                        committed_at: 1_798_759_800,
                        subject: "fix: the scroll".to_owned(),
                        apart: worktree.is_some().then_some(Apart {
                            ahead: 2,
                            behind: 5,
                        }),
                        worktree,
                    })
                    .into(),
                left_out: 7,
                readme: Some(Readme {
                    name: "README.md".to_owned(),
                    text: "# Gypaete\n".to_owned(),
                    cut: true,
                }),
                topics: Some(TopicFiles {
                    files: vec![TopicFile {
                        name: "phone".to_owned(),
                        branch: "feat/phone".to_owned(),
                        text: "# The phone\n".to_owned(),
                    }],
                    left_out: 3,
                }),
            })),
            ServerReply::ChangedLines(ChangedLines::default()),
            ServerReply::Picture(vec![137, 80, 78, 71]),
            ServerReply::Leaks(Leaks {
                looked: crate::Looked::WithBetterleaks,
                found: vec![crate::Leak {
                    path: "src/tabs.rs".to_owned(),
                    line: 12,
                    kind: "e-mail address".to_owned(),
                    commit: "16e6af1".to_owned(),
                }],
                more: 2,
                trouble: "it took too long".to_owned(),
                head: "16e6af1".to_owned(),
                rules: vec![".gitleaks.toml".to_owned()],
                unread: vec!["logo.png".to_owned()],
                more_unread: 3,
                unusual: 1,
                left_out: 4,
            }),
            ServerReply::Pushed { left: 2 },
            ServerReply::LeakSettings(LeakSettings {
                on: true,
                betterleaks: "/usr/bin/betterleaks".to_owned(),
                words_file: "/etc/words".to_owned(),
                words: 3,
            }),
            ServerReply::ChangedLines(ChangedLines {
                lines: [
                    LineChange::Hunk,
                    LineChange::Context,
                    LineChange::Removed,
                    LineChange::Added,
                    LineChange::Note,
                ]
                .into_iter()
                .zip(7..)
                .map(|(kind, number)| ChangedLine {
                    kind,
                    old: number,
                    new: number + 1,
                    text: "\tlet été = 1;".to_owned(),
                    cut: number == 8,
                })
                .collect(),
                more: true,
            }),
            ServerReply::Worktrees(vec![
                WorktreeInfo {
                    repository: "gypaete".to_owned(),
                    name: String::new(),
                    path: "/home/someone/Code/gypaete".to_owned(),
                    branch: "main".to_owned(),
                    head: "1090fda".to_owned(),
                    locked: false,
                    missing: false,
                    readiness: None,
                    update: None,
                    remote: Some(RemoteBranch {
                        remote: "origin".to_owned(),
                        exists: true,
                        ahead: 2,
                        behind: 1,
                        trouble: "no route to host".to_owned(),
                    }),
                    together: None,
                    auto: Some(Auto {
                        most: 4,
                        run: Some(AutoRun {
                            step: AutoStep::Working,
                            words: String::new(),
                            keep_going: true,
                            stopping: false,
                            batch: 1,
                            topics: vec![AutoTopic {
                                name: "wheel".to_owned(),
                                title: "The wheel".to_owned(),
                                worktree: "wheel".to_owned(),
                                state: AutoState::NeedsYou,
                                words: "its agent waits for you".to_owned(),
                            }],
                            until: 0,
                        }),
                        foresight: None,
                    }),
                    reviewed: true,
                    proposals: vec![Proposal {
                        id: 7,
                        name: "round-tray".to_owned(),
                        summary: "Make the tray round".to_owned(),
                        message: "Round it.".to_owned(),
                        agent: "claude".to_owned(),
                        from_worktree: "scroll".to_owned(),
                        ..Proposal::default()
                    }],
                    leaks: Some(false),
                    pull_request: None,
                    by_pull_request: false,
                    remains: None,
                    topic: "wheel".to_owned(),
                    mains: vec![OtherMain {
                        computer: "desktop".to_owned(),
                        ahead: 2,
                        behind: 3,
                        trouble: "desktop does not answer".to_owned(),
                    }],
                },
                WorktreeInfo {
                    repository: "gypaete".to_owned(),
                    name: "tarn".to_owned(),
                    readiness: Some(Readiness {
                        summary: "the wheel scrolls the right way".to_owned(),
                        ahead: 3,
                        behind: 1,
                        session: Some(SessionId::new("s7")),
                        goes_with_main: true,
                        in_the_way_of: Some(vec!["ibex".to_owned()]),
                        review: None,
                        card: Card {
                            how_to_see: "Scroll a long page.".to_owned(),
                            ..Card::default()
                        },
                        pictures: Some(crate::Pictures {
                            step: crate::PicturesStep::Compared,
                            scenes: 249,
                            changed: vec![crate::ChangedScene {
                                name: "merge".to_owned(),
                                x: 4,
                                y: 5,
                                width: 6,
                                height: 7,
                            }],
                            added: vec!["new".to_owned()],
                            before: "0123456789abcdef".to_owned(),
                            after: "fedcba9876543210".to_owned(),
                            ..crate::Pictures::default()
                        }),
                    }),
                    update: Some(Update {
                        step: UpdateStep::After("ibex".to_owned()),
                        session: Some(SessionId::new("s7")),
                    }),
                    leaks: Some(true),
                    ..WorktreeInfo::default()
                },
                WorktreeInfo {
                    repository: "gypaete".to_owned(),
                    name: "fix-scroll".to_owned(),
                    path: "/data/worktrees/gypaete/fix-scroll".to_owned(),
                    branch: String::new(),
                    head: "16e6af1".to_owned(),
                    locked: true,
                    missing: true,
                    readiness: None,
                    update: Some(Update {
                        step: UpdateStep::Asked,
                        session: None,
                    }),
                    remote: None,
                    together: None,
                    auto: None,
                    reviewed: true,
                    proposals: Vec::new(),
                    leaks: None,
                    pull_request: None,
                    by_pull_request: false,
                    topic: String::new(),
                    remains: Some(Remains {
                        commits: 2,
                        files: 1,
                        changed_unix_ms: 1_798_826_493_000,
                        lately: true,
                        programs: vec![
                            ProgramThere {
                                name: "cargo".to_owned(),
                                session: None,
                            },
                            ProgramThere {
                                name: "claude".to_owned(),
                                session: Some(SessionId::new("12")),
                            },
                        ],
                    }),
                    mains: Vec::new(),
                },
            ]),
            ServerReply::Worktrees(Vec::new()),
            ServerReply::Worktrees(being_merged()),
            ServerReply::Combination(Combination {
                base: "main".to_owned(),
                has_check: true,
                members: vec![
                    CombinedMember {
                        name: "tarn".to_owned(),
                        conflict: None,
                    },
                    CombinedMember {
                        name: "ibex".to_owned(),
                        conflict: Some(Conflict {
                            with: vec!["tarn".to_owned()],
                            files: vec!["src/lib.rs".to_owned()],
                        }),
                    },
                    CombinedMember {
                        name: "fix".to_owned(),
                        conflict: Some(Conflict::default()),
                    },
                ],
            }),
            ServerReply::Agents(vec![
                AgentInfo {
                    name: "claude".to_owned(),
                    label: "Claude Code".to_owned(),
                    program: "claude".to_owned(),
                    installed: true,
                    offered: true,
                    preferred: true,
                    reports_status: true,
                    can_be_told: true,
                    models: vec![AgentModel {
                        name: "opus".to_owned(),
                        label: "Opus".to_owned(),
                        about: "Most coding".to_owned(),
                        efforts: vec!["low".to_owned(), "high".to_owned()],
                        usual_effort: "high".to_owned(),
                    }],
                    takes_a_request: true,
                    converses: true,
                },
                AgentInfo {
                    name: "codex".to_owned(),
                    label: "Codex".to_owned(),
                    program: "codex".to_owned(),
                    ..AgentInfo::default()
                },
            ]),
            ServerReply::Agents(Vec::new()),
            ServerReply::Usage(vec![Usage {
                agent: "claude".to_owned(),
                limits: vec![crate::UsageLimit {
                    minutes: crate::UsageLimit::WEEK,
                    used_percent: 12.,
                    resets_at: 1_798_664_400,
                }],
                mark: String::new(),
                told_at: 1_798_156_587,
            }]),
            ServerReply::Usage(Vec::new()),
            ServerReply::PullRequest(None),
            ServerReply::PullRequestDraft(Box::new(PullRequestDraft {
                head: "16e6af1".to_owned(),
                title: "One".to_owned(),
                text: "Two\n\nThree".to_owned(),
                base: "main".to_owned(),
                besides: 3,
                repository: "ada/app".to_owned(),
                audience: Audience::Everyone,
            })),
            ServerReply::PullRequestDraft(Box::new(PullRequestDraft {
                audience: Audience::Company,
                ..PullRequestDraft::default()
            })),
            ServerReply::PullRequestDraft(Box::new(PullRequestDraft {
                audience: Audience::Members,
                ..PullRequestDraft::default()
            })),
            ServerReply::PullRequestDraft(Box::default()),
            ServerReply::CheckLog(CheckLog {
                text: "it broke".to_owned(),
                cut: true,
            }),
            ServerReply::Discussions(vec![
                Discussion {
                    id: "T1".to_owned(),
                    url: "https://example.org/12#1".to_owned(),
                    file: "src/lib.rs".to_owned(),
                    line: Some(4),
                    resolved: true,
                    words: vec![DiscussionWords {
                        author: "ada".to_owned(),
                        has_rights: true,
                        text: "Why?".to_owned(),
                    }],
                },
                Discussion::default(),
            ]),
            ServerReply::Worktrees(
                pull_requests()
                    .into_iter()
                    .map(|pull_request| WorktreeInfo {
                        pull_request: Some(pull_request),
                        by_pull_request: true,
                        ..WorktreeInfo::default()
                    })
                    .collect(),
            ),
        ];
        replies.extend(
            pull_requests()
                .into_iter()
                .map(|found| ServerReply::PullRequest(Some(Box::new(found)))),
        );
        let mut messages: Vec<ServerMessage> = replies
            .into_iter()
            .zip(1..)
            .map(|(reply, to)| ServerMessage::Reply { to, reply })
            .collect();
        messages.extend(
            [
                ServerEvent::SessionAdded(Box::new(session("s1"))),
                ServerEvent::SessionChanged(Box::new(exited("s1", Some(0)))),
                ServerEvent::SessionChanged(Box::new(stopped("s1"))),
                ServerEvent::SessionRemoved(id.clone()),
                ServerEvent::Bell(id.clone()),
                ServerEvent::ClipboardStore {
                    session: id,
                    text: "copied".to_owned(),
                },
                ServerEvent::WorktreesChanged,
                ServerEvent::AgentsChanged,
                ServerEvent::QuestionsChanged,
                ServerEvent::UsageChanged,
                ServerEvent::MainsChanged(mains()),
                ServerEvent::MergedTogether(MergedTogether {
                    repository: "gypaete".to_owned(),
                    base: "main".to_owned(),
                    names: vec!["tarn".to_owned(), "ibex".to_owned()],
                    left: vec!["ibex has 1 commit since".to_owned()],
                    round: 1,
                    resolved: vec!["tarn: its agent resolved src/tabs.rs".to_owned()],
                    looked: crate::Looked::WithScript,
                    trouble: "it took too long".to_owned(),
                    would_go: vec!["tarn".to_owned()],
                }),
                ServerEvent::Quitting,
            ]
            .map(ServerMessage::Event),
        );
        messages.push(ServerMessage::Unknown);
        round_trip(messages);
    }

    fn read() -> ReadLines {
        ReadLines {
            numbering: 3,
            first: u64::from(u32::MAX) + 7,
            count: 1000,
        }
    }

    fn some_lines() -> Vec<LineText> {
        let mut emulator = gypaete_term::Emulator::new(
            GridSize::new(10, 4),
            gypaete_term::EmulatorConfig::default(),
        );
        emulator.advance("a\u{301}b  日本日本語\r\n\r\n  x".as_bytes());
        let lines = emulator.read_lines(1, 0, 10);
        assert_eq!(lines.len(), 4);
        lines
    }

    #[test]
    fn host_messages_round_trip() {
        round_trip(vec![
            HostRequest::NextFrame { subscription: 7 },
            HostRequest::Unsubscribe { subscription: 7 },
            HostRequest::Input {
                subscription: 7,
                input: input(),
            },
            // From a daemon that knows one view for all its clients.
            HostRequest::Input {
                subscription: 0,
                input: Input {
                    bytes: b"\x1b[<64;3;2M".to_vec(),
                    report: true,
                },
            },
            HostRequest::Resize(resize()),
            HostRequest::Scroll {
                subscription: 7,
                lines: 5,
            },
            HostRequest::Scroll {
                subscription: 0,
                lines: -5,
            },
            HostRequest::SetPalette {
                subscription: 7,
                palette: Palette::marble(),
            },
            HostRequest::ReadLines {
                subscription: 7,
                read: read(),
            },
            HostRequest::Conversation {
                subscription: 7,
                ticket: 12,
                request: ConversationRequest::Interrupt,
            },
            HostRequest::Close,
            HostRequest::AgentEvent(blocked()),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::Started)),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::TurnStarted)),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::Active)),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::Unblocked).key("a96863dc")),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::TurnEnded).detail("ok")),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::TurnEnded).background_tasks(2)),
            HostRequest::AgentEvent(AgentEvent::new(AgentEventKind::Ended)),
            HostRequest::Unknown,
        ]);
        round_trip(vec![
            HostMessage::Info(Box::new(session("s1"))),
            HostMessage::Info(Box::new(exited("s1", Some(130)))),
            HostMessage::Frame {
                subscription: 7,
                frame: frame(),
            },
            HostMessage::Bell,
            HostMessage::ClipboardStore("copied".to_owned()),
            HostMessage::Lines {
                subscription: 7,
                lines: some_lines(),
            },
            HostMessage::Conversation {
                subscription: 7,
                ticket: 12,
                reply: ConversationReply::Ok,
            },
            HostMessage::Usage(Usage::default()),
            HostMessage::Unknown,
        ]);
    }

    #[test]
    fn a_request_about_a_session_must_name_it() {
        let proto = wire::ClientMessage {
            id: 1,
            session: String::new(),
            body: Some(wire::client_message::Body::Attach(wire::Attach {})),
        };
        assert!(matches!(
            ClientMessage::from_proto(proto),
            Err(ProtocolError::Malformed(_))
        ));
    }

    #[test]
    fn sizes_that_are_not_sizes_are_refused() {
        for (cols, rows) in [(0, 24), (80, 0), (70_000, 24)] {
            let proto = wire::ToHost {
                subscription: 0,
                body: Some(wire::to_host::Body::Resize(wire::Resize {
                    size: Some(wire::GridSize { cols, rows }),
                    cell_width: 0,
                    cell_height: 0,
                })),
            };
            assert!(
                matches!(
                    HostRequest::from_proto(proto),
                    Err(ProtocolError::Malformed(_))
                ),
                "{cols} by {rows}"
            );
        }
    }

    #[test]
    fn a_new_session_without_a_size_gets_the_default() {
        let proto = wire::ClientMessage {
            id: 1,
            session: String::new(),
            body: Some(wire::client_message::Body::CreateSession(
                wire::CreateSession::default(),
            )),
        };
        let message = ClientMessage::from_proto(proto).expect("decodes");
        assert_eq!(
            message.request,
            ClientRequest::CreateSession(CreateSession::default())
        );
    }

    #[test]
    fn a_session_is_called_by_its_name_then_its_title_then_its_program() {
        let mut info = session("s1");
        assert_eq!(info.label(), "review");
        info.name.clear();
        assert_eq!(info.label(), "✳ Review the parser");
        info.title.clear();
        assert_eq!(info.label(), "claude");
    }
}
