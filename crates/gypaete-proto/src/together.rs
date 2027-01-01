//! Worktrees that are merged at once (ADR 0044).

use crate::leaks::{Leak, Looked, leak_from_wire, leak_to_wire, looked_from_wire, looked_to_wire};
use crate::message::{SessionId, StartSession, start_from_wire, start_to_wire};
use crate::review::{Review, review_from_wire, review_to_wire};
use crate::{ProtocolError, wire};

/// A worktree to merge, by its name, at the commit the user knows of.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Candidate {
    pub name: String,
    pub head: String,
}

/// What is asked about the worktrees of a repository that go together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TogetherRequest {
    /// Which of these can be merged at once: the most of them, merged in
    /// this order, and of sets as large the one of those that come first.
    /// Nothing is changed. Answered with [`crate::ServerReply::Combination`].
    Try(Vec<Candidate>),
    /// Puts them together in a folder apart and tests the result there. What
    /// the main working tree has checked out is then brought forward to it,
    /// and the worktrees are removed.
    Merge(MergeTogether),
    /// Gives up: nothing is merged, and the folder apart goes away.
    Cancel,
    /// The tests failed: an agent is to repair, in the folder apart.
    Repair(StartSession),
    /// The user agrees to what was tested and that they had not seen before:
    /// the commit that the folder apart has.
    Agree { head: String },
    /// An agent is to write the script that runs the tests. Answered with
    /// [`crate::ServerReply::Session`].
    WriteCheck(StartSession),
    /// Merges this worktree by itself once its review is over, if it ends
    /// well (ADR 0064): the agreement is for that very commit.
    OnceReviewed {
        worktree: Candidate,
        start: StartSession,
    },
    /// Takes back that agreement, for the worktree at that commit.
    NotOnceReviewed(Candidate),
    /// From a newer client.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeTogether {
    /// In the order they are merged.
    pub worktrees: Vec<Candidate>,
    /// The sessions there that the user knows of, which are closed once it is
    /// merged.
    pub close: Vec<SessionId>,
    /// Their branches are deleted too.
    pub delete_branches: bool,
    /// What the session that runs the tests is given.
    pub start: StartSession,
    /// Those that conflict, at the commits the user saw: they are merged
    /// after, once their agents resolved it, within the bounds of ADR 0056.
    pub then: Vec<Candidate>,
    /// The commits whose leaks the user was told of
    /// ([`crate::ClientRequest::LookForLeaks`]): what they hold is not a
    /// reason to ask again.
    pub seen: Vec<String>,
    /// The questions asked from any of these that the user knows they have
    /// not answered: they agreed to merge all the same. Another one stops
    /// the merge.
    pub unanswered: Vec<u64>,
}

/// Which worktrees can be merged at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Combination {
    /// The branch they would be merged into; empty when the main working tree
    /// is on none.
    pub base: String,
    /// The repository has the script that runs its tests.
    pub has_check: bool,
    /// In the order that was asked for.
    pub members: Vec<CombinedMember>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CombinedMember {
    pub name: String,
    /// Why it is left out, when it is.
    pub conflict: Option<Conflict>,
}

/// What a worktree conflicts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conflict {
    /// The names of worktrees that go, before or after it in the list.
    /// Several when it is only with all of them together, and none when it
    /// is with what the main working tree has.
    pub with: Vec<String>,
    /// The files both changed.
    pub files: Vec<String>,
}

/// Worktrees that are being merged at once, as the folder where they are put
/// together says it ([`crate::WorktreeInfo::together`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Together {
    pub step: TogetherStep,
    /// The branch they are merged into.
    pub base: String,
    pub members: Vec<TogetherMember>,
    /// The session that runs the tests, or ran them.
    pub tests: Option<SessionId>,
    /// That of the agent that repairs, or did.
    pub agent: Option<SessionId>,
    /// How many commits that agent made.
    pub repairs: u64,
    /// What was found in it that should perhaps not leave the computer, which
    /// the user was not told of: they are asked before it goes on.
    pub leaks: Vec<Leak>,
    /// How many more there are.
    pub more_leaks: u32,
    /// Where the review of them is, when they are reviewed (ADR 0058).
    pub review: Option<Review>,
}

/// How far that is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TogetherStep {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    Testing,
    /// The main working tree is brought forward, and the worktrees go.
    Merging,
    /// The tests failed, in this way. An agent can be asked to repair.
    Failed(String),
    Repairing,
    /// The tests succeeded, and an agent that did not write what was
    /// repaired reads it.
    Reviewing,
    /// The tests succeeded, and the user has to agree: for this reason, or
    /// for what an agent repaired when there is none.
    Passed(String),
    /// Nothing goes on, for this reason: it can only be given up.
    Stopped(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TogetherMember {
    pub name: String,
    pub branch: String,
    /// What was said to be done there. Can be empty.
    pub summary: String,
    /// How many commits it brings.
    pub commits: u64,
}

/// Worktrees were merged at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergedTogether {
    pub repository: String,
    /// The branch they were merged into.
    pub base: String,
    /// The names of the worktrees that were merged.
    pub names: Vec<String>,
    /// For each that is still there, a sentence that says why.
    pub left: Vec<String>,
    /// How many sets went by themselves before this one (ADR 0056).
    pub round: u32,
    /// For each whose agent resolved a conflict, a sentence that names the
    /// files.
    pub resolved: Vec<String>,
    /// Who looked at it for what should not leave the computer, and why not
    /// all of it could be: nobody was asked before it went. Unknown from a
    /// daemon that does not look.
    pub looked: Looked,
    pub trouble: String,
    /// The names of those that would have been merged without the user, by
    /// the rule that is tried without being followed (ADR 0058).
    pub would_go: Vec<String>,
}

fn candidates_to_wire(candidates: &[Candidate]) -> Vec<wire::Candidate> {
    let one = |candidate: &Candidate| wire::Candidate {
        name: candidate.name.clone(),
        head: candidate.head.clone(),
    };
    candidates.iter().map(one).collect()
}

fn candidates_from_wire(candidates: Vec<wire::Candidate>) -> Vec<Candidate> {
    let one = |candidate: wire::Candidate| Candidate {
        name: candidate.name,
        head: candidate.head,
    };
    candidates.into_iter().map(one).collect()
}

pub(crate) fn request_to_wire(
    repository: &str,
    request: &TogetherRequest,
) -> wire::TogetherRequest {
    use wire::together_request::Body;
    let body = match request {
        TogetherRequest::Try(candidates) => Some(Body::Try(wire::Candidates {
            worktrees: candidates_to_wire(candidates),
        })),
        TogetherRequest::Merge(merge) => Some(Body::Merge(wire::MergeTogether {
            worktrees: candidates_to_wire(&merge.worktrees),
            close: merge.close.iter().map(ToString::to_string).collect(),
            delete_branches: merge.delete_branches,
            start: Some(start_to_wire(&merge.start)),
            then: candidates_to_wire(&merge.then),
            seen: merge.seen.clone(),
            unanswered: merge.unanswered.clone(),
        })),
        TogetherRequest::Cancel => Some(Body::Cancel(wire::CancelTogether {})),
        TogetherRequest::Repair(start) => Some(Body::Repair(start_to_wire(start))),
        TogetherRequest::Agree { head } => {
            Some(Body::Agree(wire::AgreeTogether { head: head.clone() }))
        }
        TogetherRequest::WriteCheck(start) => Some(Body::WriteCheck(start_to_wire(start))),
        TogetherRequest::OnceReviewed { worktree, start } => {
            Some(Body::OnceReviewed(wire::OnceReviewed {
                worktree: candidates_to_wire(std::slice::from_ref(worktree)).pop(),
                start: Some(start_to_wire(start)),
            }))
        }
        TogetherRequest::NotOnceReviewed(worktree) => Some(Body::NotOnceReviewed(
            candidates_to_wire(std::slice::from_ref(worktree))
                .pop()
                .unwrap_or_default(),
        )),
        TogetherRequest::Unknown => None,
    };
    wire::TogetherRequest {
        repository: repository.to_owned(),
        body,
    }
}

pub(crate) fn request_from_wire(
    request: wire::TogetherRequest,
) -> Result<(String, TogetherRequest), ProtocolError> {
    use wire::together_request::Body;
    let body = match request.body {
        Some(Body::Try(candidates)) => {
            TogetherRequest::Try(candidates_from_wire(candidates.worktrees))
        }
        Some(Body::Merge(merge)) => TogetherRequest::Merge(MergeTogether {
            worktrees: candidates_from_wire(merge.worktrees),
            close: merge.close.into_iter().map(SessionId::new).collect(),
            delete_branches: merge.delete_branches,
            start: start_from_wire(merge.start.unwrap_or_default())?,
            then: candidates_from_wire(merge.then),
            seen: merge.seen,
            unanswered: merge.unanswered,
        }),
        Some(Body::Cancel(_)) => TogetherRequest::Cancel,
        Some(Body::Repair(start)) => TogetherRequest::Repair(start_from_wire(start)?),
        Some(Body::Agree(agree)) => TogetherRequest::Agree { head: agree.head },
        Some(Body::WriteCheck(start)) => TogetherRequest::WriteCheck(start_from_wire(start)?),
        Some(Body::OnceReviewed(once)) => TogetherRequest::OnceReviewed {
            worktree: candidates_from_wire(once.worktree.into_iter().collect())
                .pop()
                .unwrap_or_default(),
            start: start_from_wire(once.start.unwrap_or_default())?,
        },
        Some(Body::NotOnceReviewed(worktree)) => TogetherRequest::NotOnceReviewed(
            candidates_from_wire(vec![worktree])
                .pop()
                .unwrap_or_default(),
        ),
        None => TogetherRequest::Unknown,
    };
    Ok((request.repository, body))
}

pub(crate) fn combination_to_wire(combination: &Combination) -> wire::Combination {
    let member = |member: &CombinedMember| {
        let conflict = member.conflict.clone();
        wire::combination::Member {
            name: member.name.clone(),
            conflicts: conflict.is_some(),
            with: conflict
                .as_ref()
                .map(|conflict| conflict.with.clone())
                .unwrap_or_default(),
            files: conflict.map(|conflict| conflict.files).unwrap_or_default(),
        }
    };
    wire::Combination {
        base: combination.base.clone(),
        has_check: combination.has_check,
        members: combination.members.iter().map(member).collect(),
    }
}

pub(crate) fn combination_from_wire(combination: wire::Combination) -> Combination {
    let member = |member: wire::combination::Member| CombinedMember {
        name: member.name,
        conflict: member.conflicts.then_some(Conflict {
            with: member.with,
            files: member.files,
        }),
    };
    Combination {
        base: combination.base,
        has_check: combination.has_check,
        members: combination.members.into_iter().map(member).collect(),
    }
}

pub(crate) fn together_to_wire(together: &Together) -> wire::Together {
    use wire::together::Step;
    let (step, words) = match &together.step {
        TogetherStep::Unknown => (Step::Unspecified, ""),
        TogetherStep::Testing => (Step::Testing, ""),
        TogetherStep::Merging => (Step::Merging, ""),
        TogetherStep::Failed(how) => (Step::Failed, how.as_str()),
        TogetherStep::Repairing => (Step::Repairing, ""),
        TogetherStep::Reviewing => (Step::Reviewing, ""),
        TogetherStep::Passed(why) => (Step::Passed, why.as_str()),
        TogetherStep::Stopped(why) => (Step::Stopped, why.as_str()),
    };
    let member = |member: &TogetherMember| wire::together::Member {
        name: member.name.clone(),
        branch: member.branch.clone(),
        summary: member.summary.clone(),
        commits: member.commits,
    };
    let session = |session: &Option<SessionId>| {
        let name = session.as_ref().map(ToString::to_string);
        name.unwrap_or_default()
    };
    wire::Together {
        step: step as i32,
        words: words.to_owned(),
        base: together.base.clone(),
        members: together.members.iter().map(member).collect(),
        tests: session(&together.tests),
        agent: session(&together.agent),
        repairs: together.repairs,
        leaks: together.leaks.iter().map(leak_to_wire).collect(),
        more_leaks: together.more_leaks,
        review: together.review.as_ref().map(review_to_wire),
    }
}

pub(crate) fn together_from_wire(together: wire::Together) -> Together {
    use wire::together::Step;
    let words = together.words;
    let step = match Step::try_from(together.step).unwrap_or(Step::Unspecified) {
        Step::Unspecified => TogetherStep::Unknown,
        Step::Testing => TogetherStep::Testing,
        Step::Merging => TogetherStep::Merging,
        Step::Failed => TogetherStep::Failed(words),
        Step::Repairing => TogetherStep::Repairing,
        Step::Reviewing => TogetherStep::Reviewing,
        Step::Passed => TogetherStep::Passed(words),
        Step::Stopped => TogetherStep::Stopped(words),
    };
    let member = |member: wire::together::Member| TogetherMember {
        name: member.name,
        branch: member.branch,
        summary: member.summary,
        commits: member.commits,
    };
    let session = |name: String| (!name.is_empty()).then(|| SessionId::new(name));
    Together {
        step,
        base: together.base,
        members: together.members.into_iter().map(member).collect(),
        tests: session(together.tests),
        agent: session(together.agent),
        repairs: together.repairs,
        leaks: together.leaks.into_iter().map(leak_from_wire).collect(),
        more_leaks: together.more_leaks,
        review: together.review.map(review_from_wire),
    }
}

pub(crate) fn merged_to_wire(merged: &MergedTogether) -> wire::MergedTogether {
    wire::MergedTogether {
        repository: merged.repository.clone(),
        base: merged.base.clone(),
        names: merged.names.clone(),
        left: merged.left.clone(),
        round: merged.round,
        resolved: merged.resolved.clone(),
        looked: looked_to_wire(merged.looked),
        trouble: merged.trouble.clone(),
        would_go: merged.would_go.clone(),
    }
}

pub(crate) fn merged_from_wire(merged: wire::MergedTogether) -> MergedTogether {
    MergedTogether {
        repository: merged.repository,
        base: merged.base,
        names: merged.names,
        left: merged.left,
        round: merged.round,
        resolved: merged.resolved,
        looked: looked_from_wire(merged.looked),
        trouble: merged.trouble,
        would_go: merged.would_go,
    }
}
