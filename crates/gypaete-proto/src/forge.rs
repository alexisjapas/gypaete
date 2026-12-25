//! The pull requests of worktrees (ADR 0009).

use crate::wire;

/// What is asked about the pull request of a worktree. Each asks the forge,
/// which takes a moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullRequestRequest {
    /// How it goes. Answered with [`crate::ServerReply::PullRequest`].
    Read,
    /// Sends the branch of the worktree to its remote, and opens a pull
    /// request for it. Answered with [`crate::ServerReply::PullRequest`].
    Open(OpenPullRequest),
    /// What a check that failed printed, by its [job](Check::job). Answered
    /// with [`crate::ServerReply::CheckLog`].
    ReadLog { job: String },
    /// What people say of it. Answered with
    /// [`crate::ServerReply::Discussions`].
    ReadDiscussions,
    /// Has the agent of the worktree told that a check failed, by its
    /// [job](Check::job), with the end of its log, once it is at rest.
    TellCheck { job: String },
    /// The same, with what people say, by [`Discussion::id`].
    TellDiscussions { ids: Vec<String> },
    /// From a newer client.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenPullRequest {
    /// The commit the user agreed to send.
    pub head: String,
    pub title: String,
    /// What it says of itself, in Markdown. Can be empty.
    pub text: String,
    /// Others see that it is not to be merged yet.
    pub draft: bool,
}

/// The pull request of a worktree, as of the last time the forge was asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    /// Where a browser shows it.
    pub url: String,
    pub title: String,
    pub state: PullRequestState,
    /// The commit it brings, as the forge has it: the worktree can have
    /// others that were not pushed.
    pub head: String,
    /// The branch it goes into.
    pub base: String,
    pub decision: Decision,
    /// It conflicts with that branch.
    pub conflicts: bool,
    /// The forge finds nothing in the way of its merge.
    pub can_be_merged: bool,
    /// Empty once it is merged or closed.
    pub checks: Vec<Check>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullRequestState {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    Draft,
    Open,
    Merged,
    /// Closed without having been merged.
    Closed,
}

/// What the people who review a pull request decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decision {
    /// Nothing, and nobody has to.
    #[default]
    None,
    /// It has to be approved, and is not yet.
    Awaited,
    Approved,
    ChangesAsked,
}

/// Something that is run on what a pull request brings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    /// What it is a part of. Empty for one that is run by another service.
    pub workflow: String,
    pub outcome: CheckOutcome,
    /// Where a browser shows it.
    pub url: String,
    /// What its log is asked for with. Empty when the forge has none.
    pub job: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckOutcome {
    /// From a newer daemon, or a newer forge: this version cannot tell.
    #[default]
    Unknown,
    /// It runs, or waits for its turn.
    Running,
    Passed,
    Failed,
    Skipped,
    Cancelled,
}

/// What a check that failed printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckLog {
    /// The end of it, up to the failure.
    pub text: String,
    /// There was more before.
    pub cut: bool,
}

/// Something people say of a pull request, with the answers to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discussion {
    pub id: String,
    /// Where a browser shows it.
    pub url: String,
    /// The file it is about; empty when it is about the whole.
    pub file: String,
    /// The line there, unless it is about none or about one that is gone.
    pub line: Option<u64>,
    /// Somebody said that it is settled.
    pub resolved: bool,
    /// The first words, then the answers.
    pub words: Vec<DiscussionWords>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscussionWords {
    /// The account of who wrote them; empty for one that is gone.
    pub author: String,
    /// The forge says that they have rights on the repository. Anyone can
    /// write on a public one: what they ask is not what its owner asks.
    pub has_rights: bool,
    /// In Markdown.
    pub text: String,
}

pub(crate) fn request_to_wire(
    repository: &str,
    name: &str,
    request: &PullRequestRequest,
) -> wire::PullRequestRequest {
    use wire::pull_request_request::Body;
    let body = match request {
        PullRequestRequest::Read => Some(Body::Read(wire::ReadPullRequest {})),
        PullRequestRequest::Open(open) => Some(Body::Open(wire::OpenPullRequest {
            head: open.head.clone(),
            title: open.title.clone(),
            text: open.text.clone(),
            draft: open.draft,
        })),
        PullRequestRequest::ReadLog { job } => {
            Some(Body::ReadLog(wire::ReadCheckLog { job: job.clone() }))
        }
        PullRequestRequest::ReadDiscussions => {
            Some(Body::ReadDiscussions(wire::ReadDiscussions {}))
        }
        PullRequestRequest::TellCheck { job } => {
            Some(Body::TellCheck(wire::TellCheck { job: job.clone() }))
        }
        PullRequestRequest::TellDiscussions { ids } => {
            Some(Body::TellDiscussions(wire::TellDiscussions {
                ids: ids.clone(),
            }))
        }
        PullRequestRequest::Unknown => None,
    };
    wire::PullRequestRequest {
        repository: repository.to_owned(),
        name: name.to_owned(),
        body,
    }
}

/// The repository, the worktree and what is asked.
pub(crate) fn request_from_wire(
    request: wire::PullRequestRequest,
) -> (String, String, PullRequestRequest) {
    use wire::pull_request_request::Body;
    let body = match request.body {
        Some(Body::Read(_)) => PullRequestRequest::Read,
        Some(Body::Open(open)) => PullRequestRequest::Open(OpenPullRequest {
            head: open.head,
            title: open.title,
            text: open.text,
            draft: open.draft,
        }),
        Some(Body::ReadLog(read)) => PullRequestRequest::ReadLog { job: read.job },
        Some(Body::ReadDiscussions(_)) => PullRequestRequest::ReadDiscussions,
        Some(Body::TellCheck(tell)) => PullRequestRequest::TellCheck { job: tell.job },
        Some(Body::TellDiscussions(tell)) => PullRequestRequest::TellDiscussions { ids: tell.ids },
        None => PullRequestRequest::Unknown,
    };
    (request.repository, request.name, body)
}

pub(crate) fn pull_request_to_wire(pull_request: &PullRequest) -> wire::PullRequest {
    use wire::pull_request::{Decision as WireDecision, State};
    let state = match pull_request.state {
        PullRequestState::Unknown => State::Unspecified,
        PullRequestState::Draft => State::Draft,
        PullRequestState::Open => State::Open,
        PullRequestState::Merged => State::Merged,
        PullRequestState::Closed => State::Closed,
    };
    let decision = match pull_request.decision {
        Decision::None => WireDecision::Unspecified,
        Decision::Awaited => WireDecision::Awaited,
        Decision::Approved => WireDecision::Approved,
        Decision::ChangesAsked => WireDecision::ChangesAsked,
    };
    wire::PullRequest {
        number: pull_request.number,
        url: pull_request.url.clone(),
        title: pull_request.title.clone(),
        state: state.into(),
        head: pull_request.head.clone(),
        base: pull_request.base.clone(),
        decision: decision.into(),
        conflicts: pull_request.conflicts,
        can_be_merged: pull_request.can_be_merged,
        checks: pull_request.checks.iter().map(check_to_wire).collect(),
    }
}

pub(crate) fn pull_request_from_wire(pull_request: wire::PullRequest) -> PullRequest {
    use wire::pull_request::{Decision as WireDecision, State};
    PullRequest {
        state: match pull_request.state() {
            State::Unspecified => PullRequestState::Unknown,
            State::Draft => PullRequestState::Draft,
            State::Open => PullRequestState::Open,
            State::Merged => PullRequestState::Merged,
            State::Closed => PullRequestState::Closed,
        },
        decision: match pull_request.decision() {
            WireDecision::Unspecified => Decision::None,
            WireDecision::Awaited => Decision::Awaited,
            WireDecision::Approved => Decision::Approved,
            WireDecision::ChangesAsked => Decision::ChangesAsked,
        },
        number: pull_request.number,
        url: pull_request.url,
        title: pull_request.title,
        head: pull_request.head,
        base: pull_request.base,
        conflicts: pull_request.conflicts,
        can_be_merged: pull_request.can_be_merged,
        checks: pull_request
            .checks
            .into_iter()
            .map(check_from_wire)
            .collect(),
    }
}

fn check_to_wire(check: &Check) -> wire::Check {
    use wire::check::Outcome;
    let outcome = match check.outcome {
        CheckOutcome::Unknown => Outcome::Unspecified,
        CheckOutcome::Running => Outcome::Running,
        CheckOutcome::Passed => Outcome::Passed,
        CheckOutcome::Failed => Outcome::Failed,
        CheckOutcome::Skipped => Outcome::Skipped,
        CheckOutcome::Cancelled => Outcome::Cancelled,
    };
    wire::Check {
        name: check.name.clone(),
        workflow: check.workflow.clone(),
        outcome: outcome.into(),
        url: check.url.clone(),
        job: check.job.clone(),
    }
}

fn check_from_wire(check: wire::Check) -> Check {
    use wire::check::Outcome;
    Check {
        outcome: match check.outcome() {
            Outcome::Unspecified => CheckOutcome::Unknown,
            Outcome::Running => CheckOutcome::Running,
            Outcome::Passed => CheckOutcome::Passed,
            Outcome::Failed => CheckOutcome::Failed,
            Outcome::Skipped => CheckOutcome::Skipped,
            Outcome::Cancelled => CheckOutcome::Cancelled,
        },
        name: check.name,
        workflow: check.workflow,
        url: check.url,
        job: check.job,
    }
}

pub(crate) fn discussions_to_wire(discussions: &[Discussion]) -> wire::DiscussionList {
    let discussion = |one: &Discussion| wire::Discussion {
        id: one.id.clone(),
        url: one.url.clone(),
        file: one.file.clone(),
        line: one.line.unwrap_or(0),
        resolved: one.resolved,
        words: one
            .words
            .iter()
            .map(|words| wire::discussion::Words {
                author: words.author.clone(),
                has_rights: words.has_rights,
                text: words.text.clone(),
            })
            .collect(),
    };
    wire::DiscussionList {
        discussions: discussions.iter().map(discussion).collect(),
    }
}

pub(crate) fn discussions_from_wire(list: wire::DiscussionList) -> Vec<Discussion> {
    list.discussions
        .into_iter()
        .map(|one| Discussion {
            id: one.id,
            url: one.url,
            file: one.file,
            line: (one.line > 0).then_some(one.line),
            resolved: one.resolved,
            words: one
                .words
                .into_iter()
                .map(|words| DiscussionWords {
                    author: words.author,
                    has_rights: words.has_rights,
                    text: words.text,
                })
                .collect(),
        })
        .collect()
}
