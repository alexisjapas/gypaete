//! The protocols of Gypaete.
//!
//! Two protocols share this crate (see `docs/architecture.md`): the one
//! between a client and the daemon, and the one between the daemon and the
//! host process of a session. Their schema is the files of `proto/`, which are
//! the reference; why it is written that way is in ADR 0014.
//!
//! Nothing generated from the schema leaves this crate. The rest of the code
//! base uses the types defined here, which are checked when they are decoded:
//! what arrives from another process is never trusted to be well formed.
//!
//! - [`handshake`] opens a connection and agrees on a protocol version.
//! - [`Sender`] and [`Receiver`] carry typed messages over a byte stream.
//! - [`ClientMessage`] and [`ServerMessage`] are the client protocol,
//!   [`HostRequest`] and [`HostMessage`] the host protocol.
//! - [`Frame`] describes a terminal screen, or what changed on it (ADR 0015).
//! - [`local`] says where the processes of one machine find each other.
//! - [`software`] is how a program names itself, with its version.

mod auto;
mod changes;
mod conversation;
mod decisions;
mod forge;
mod frame;
mod framing;
pub mod handshake;
mod leaks;
mod lines;
pub mod local;
mod message;
mod overview;
mod pictures;
mod questions;
mod review;
mod setup;
pub mod software;
mod together;
mod usage;

/// The types `prost` generates from the files of `proto/`.
#[allow(
    unreachable_pub,
    missing_debug_implementations,
    clippy::all,
    clippy::pedantic
)]
mod wire {
    include!(concat!(env!("OUT_DIR"), "/gypaete.rs"));
}

pub use auto::{
    Auto, AutoRequest, AutoRun, AutoState, AutoStep, AutoTopic, BeginAuto, ForeseeTopics,
    ForeseenTopic, Foresight, MOST_OF_A_BATCH, TopicForesight,
};
pub use changes::{
    ChangedFile, ChangedLine, ChangedLines, CommitChanges, FileChange, FileExtent, LineChange,
    ReadChange, WorktreeChanges,
};
pub use conversation::{
    AgentCommand, AgentRequest, AskedChoice, AskedQuestion, AskedStep, BackgroundTask,
    ChosenAnswer, ConversationAbilities, ConversationReply, ConversationRequest, ConversationState,
    ConversationUpdate, Entry, EntryKind, Given, Mode, NoticeKind, RequestAnswer, RequestKind,
    SaidByUser, SaidPicture, Say, Step, StepChange, StepKind, StepState, TextAdded, TurnEnd,
    entries_from_bytes, entry_to_bytes,
};
pub use decisions::{
    AnswerDecision, AnswerStep, Decision, DecisionAnswer, DecisionChoice, DecisionList,
    ReadDecisionDocument,
};
pub use forge::{
    Approval, Audience, Check, CheckLog, CheckOutcome, Discussion, DiscussionWords,
    OpenPullRequest, PullRequest, PullRequestDraft, PullRequestRequest, PullRequestState,
};
pub use frame::{Frame, FrameError};
pub use framing::{MAX_MESSAGE_BYTES, ProtocolError, Receiver, Sender, WireMessage};
pub use leaks::{Leak, LeakSettings, Leaks, LookForLeaks, Looked};
pub use lines::ReadLines;
pub use message::{
    Activity, AgentChoice, AgentEvent, AgentEventKind, AgentInfo, AgentModel, ClientMessage,
    ClientRequest, Comparison, CreateSession, ErrorCode, ErrorReply, Exit, Handover, HandoverStep,
    HostMessage, HostRequest, InWorktree, Input, MAIN_WORKING_TREE, MainBranch, OtherMain,
    ProgramThere, Proposal, Readiness, Remains, RemoteBranch, RepositoryInfo, Resize, ServerEvent,
    ServerMessage, ServerReply, SessionId, SessionInfo, SessionReview, StartSession, Status,
    SwitchSession, Update, UpdateStep, WorktreeInfo,
};
pub use overview::{Apart, BranchOverview, Overview, Readme, TopicFile, TopicFiles};
pub use pictures::{ChangedScene, Pictures, PicturesStep, ReadPicture};
pub use questions::{
    Ask, Document, FollowUp, Query, QueryAnswer, Question, QuestionChange, QuestionList,
    QuestionRequest, QuestionStep, Sheet, Tell,
};
pub use review::{
    Asked, Card, NamedTest, Outcome, Point, PointAnswer, Review, ReviewNews, ReviewStep,
    ReviewedTests, Verdict,
};
pub use setup::{
    Setup, SetupAbout, SetupAgent, SetupDirect, SetupDone, SetupLine, SetupRequest, SetupState,
    SetupWrite, VersionMade, VersionName, VersionPlan,
};
pub use together::{
    Candidate, Combination, CombinedMember, Conflict, MergeTogether, MergedTogether, Together,
    TogetherMember, TogetherRequest, TogetherStep,
};
pub use usage::{Usage, UsageLimit};
