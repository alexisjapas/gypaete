//! What the window says of the pull request of a worktree, in a repository
//! that is merged by pull request (ADR 0065): on the line of the worktree,
//! and what is to be done with it next.

use gypaete_client::{Approval, Audience, CheckOutcome, PullRequest, PullRequestState};

use crate::status::commits_in_words;

/// How many times the daemon tells an agent by itself that a check failed.
/// After that, it is for the user.
const TOLD_BY_ITSELF: u32 = 3;

/// What the user can do next with a worktree that is ready, where "Merge"
/// would be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// There is no pull request: one can be opened.
    Open,
    /// GitHub, or somebody there, has to do something first.
    Follow,
    /// The worktree has commits that its pull request does not have.
    Push,
    Merge,
}

impl Step {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Open => "Open pull request",
            Self::Follow => "Show",
            Self::Push => "Push",
            Self::Merge => "Merge",
        }
    }

    pub(crate) fn tip(self) -> &'static str {
        match self {
            Self::Open => {
                "Ready: shows what GitHub would be given. Nothing is sent before you agree"
            }
            Self::Follow => "Shows its checks, and what was said of it",
            Self::Push => "Sends what was committed since to its pull request",
            Self::Merge => "Nothing is in the way on GitHub: merge it, and remove this worktree",
        }
    }
}

/// What comes next for a worktree whose last commit is `head`. `pushes` is
/// whether its branch can be pushed as it is.
pub(crate) fn step(pull_request: Option<&PullRequest>, head: &str, pushes: bool) -> Step {
    let Some(pull_request) = pull_request else {
        return Step::Open;
    };
    let brings_it = pull_request.head == head;
    match pull_request.state {
        PullRequestState::Closed => Step::Open,
        // Merged on GitHub: what is left is to take it in here.
        PullRequestState::Merged if brings_it => Step::Merge,
        PullRequestState::Merged => Step::Open,
        _ if !brings_it && pushes => Step::Push,
        PullRequestState::Open if brings_it && pull_request.can_be_merged => Step::Merge,
        _ => Step::Follow,
    }
}

/// Whether it is still open, and so is what is to be shown.
pub(crate) fn is_open(pull_request: &PullRequest) -> bool {
    !matches!(
        pull_request.state,
        PullRequestState::Merged | PullRequestState::Closed
    )
}

pub(crate) fn failed(pull_request: &PullRequest) -> usize {
    count(pull_request, CheckOutcome::Failed)
}

fn count(pull_request: &PullRequest, outcome: CheckOutcome) -> usize {
    let checks = pull_request.checks.iter();
    checks.filter(|check| check.outcome == outcome).count()
}

fn failures_in_words(failed: usize) -> String {
    match failed {
        1 => "1 check failed".to_owned(),
        _ => format!("{failed} checks failed"),
    }
}

/// Whether what failed is for the user: its agent was told as many times as
/// it is by itself.
pub(crate) fn is_for_the_user(pull_request: &PullRequest) -> bool {
    failed(pull_request) > 0
        && pull_request.told >= TOLD_BY_ITSELF
        && !pull_request.told_of_head
        && is_open(pull_request)
}

/// How it goes, in a few words: "#12 · checks running".
/// `head` is the last commit of the worktree, and `pushes` whether its branch
/// has something to push.
pub(crate) fn on_the_line(pull_request: &PullRequest, head: &str, pushes: bool) -> String {
    let failed = failed(pull_request);
    let state = match pull_request.state {
        PullRequestState::Merged => "merged on GitHub".to_owned(),
        PullRequestState::Closed => "closed on GitHub".to_owned(),
        // What GitHub says is still of what was there before.
        _ if pull_request.head != head && !pushes => "just pushed".to_owned(),
        _ if pull_request.conflicts => "conflicts".to_owned(),
        _ if is_for_the_user(pull_request) => {
            format!("{}, for you to look at", failures_in_words(failed))
        }
        _ if failed > 0 && !pull_request.can_be_merged => failures_in_words(failed),
        _ if pull_request.head != head => "not all pushed".to_owned(),
        PullRequestState::Draft => "draft".to_owned(),
        _ if pull_request.can_be_merged => "can be merged".to_owned(),
        _ if pull_request.decision == Approval::ChangesAsked => "changes asked".to_owned(),
        _ if count(pull_request, CheckOutcome::Running) > 0 => "checks running".to_owned(),
        _ if pull_request.decision == Approval::Awaited => "waits for an approval".to_owned(),
        _ => "open".to_owned(),
    };
    format!("#{} · {state}", pull_request.number)
}

/// The same in sentences, on its page.
pub(crate) fn in_sentences(pull_request: &PullRequest, head: &str, pushes: bool) -> Vec<String> {
    let base = &pull_request.base;
    let mut said = Vec::new();
    match pull_request.state {
        PullRequestState::Merged => {
            said.push(format!("GitHub merged it into {base}."));
            return said;
        }
        PullRequestState::Closed => {
            said.push("It was closed on GitHub without being merged.".to_owned());
            return said;
        }
        PullRequestState::Draft => {
            said.push("It is a draft: it is said to be ready on GitHub.".to_owned());
        }
        PullRequestState::Open | PullRequestState::Unknown => {}
    }
    if pull_request.head != head {
        said.push(if pushes {
            "What was committed since is not on GitHub yet.".to_owned()
        } else {
            "GitHub has not taken in yet what was pushed since: ask it again in a moment."
                .to_owned()
        });
    }
    if pull_request.conflicts {
        said.push(format!(
            "It conflicts with {base}: its agent has to merge {base} into it."
        ));
    }
    let failed = failed(pull_request);
    if failed > 0 {
        let failures = failures_in_words(failed);
        said.push(if is_for_the_user(pull_request) {
            format!(
                "{failures}, and its agent was told {TOLD_BY_ITSELF} times already: Gypaete does \
                 not tell it again by itself. It is for you to look at."
            )
        } else if pull_request.told_of_head {
            format!("{failures}. Its agent was told, and what it corrects is pushed by itself.")
        } else {
            format!("{failures}.")
        });
    }
    match count(pull_request, CheckOutcome::Running) {
        0 => {}
        1 => said.push("1 check still runs.".to_owned()),
        running => said.push(format!("{running} checks still run.")),
    }
    match pull_request.decision {
        Approval::ChangesAsked => said.push("Somebody asked for changes.".to_owned()),
        Approval::Awaited => said.push("Somebody has to approve it on GitHub.".to_owned()),
        Approval::Approved => said.push("It was approved.".to_owned()),
        Approval::None => {}
    }
    if pull_request.can_be_merged {
        said.push("GitHub says that it can be merged.".to_owned());
    }
    if said.is_empty() {
        said.push("GitHub has not said yet whether it can be merged.".to_owned());
    }
    said
}

/// What opening one does, before the user agrees to it: where the branch
/// goes and who can read it there, then what goes with it.
pub(crate) fn before_opening(
    branch: &str,
    repository: &str,
    audience: Audience,
    base: &str,
    besides: u64,
) -> Vec<String> {
    let who = match audience {
        Audience::Everyone => "It is public: everyone can read it there",
        Audience::Company => "Everyone in its organization can read it there",
        Audience::Members => "Those who have access to it can read it there",
        Audience::Unknown => "Who can read it there is not known",
    };
    let mut said = vec![format!(
        "The branch {branch} is sent to {repository} on GitHub. {who}."
    )];
    if besides > 0 {
        let (commits, is) = (
            commits_in_words(besides),
            if besides == 1 { "is" } else { "are" },
        );
        said.push(format!(
            "{commits} of {base} that {is} not on GitHub yet can go with it."
        ));
    }
    said
}

#[cfg(test)]
mod tests {
    use gypaete_client::Check;

    use super::*;

    fn open() -> PullRequest {
        PullRequest {
            number: 12,
            state: PullRequestState::Open,
            head: "aaa".to_owned(),
            base: "main".to_owned(),
            ..PullRequest::default()
        }
    }

    fn with(outcomes: &[CheckOutcome]) -> PullRequest {
        let check = |outcome: &CheckOutcome| Check {
            outcome: *outcome,
            ..Check::default()
        };
        PullRequest {
            checks: outcomes.iter().map(check).collect(),
            ..open()
        }
    }

    #[test]
    fn the_line_of_a_worktree_says_how_its_pull_request_goes() {
        let line = |pull_request: &PullRequest| on_the_line(pull_request, "aaa", false);
        assert_eq!(line(&open()), "#12 · open");
        let running = with(&[CheckOutcome::Running, CheckOutcome::Passed]);
        assert_eq!(line(&running), "#12 · checks running");
        let one = with(&[CheckOutcome::Running, CheckOutcome::Failed]);
        assert_eq!(line(&one), "#12 · 1 check failed");
        let two = with(&[CheckOutcome::Failed, CheckOutcome::Failed]);
        assert_eq!(line(&two), "#12 · 2 checks failed");
        let asked = PullRequest {
            decision: Approval::ChangesAsked,
            ..running
        };
        assert_eq!(line(&asked), "#12 · changes asked");
        let good = PullRequest {
            can_be_merged: true,
            ..with(&[CheckOutcome::Passed])
        };
        assert_eq!(line(&good), "#12 · can be merged");
        assert_eq!(on_the_line(&good, "bbb", true), "#12 · not all pushed");
        assert_eq!(on_the_line(&good, "bbb", false), "#12 · just pushed");
        let state = |state| PullRequest { state, ..open() };
        assert_eq!(
            line(&state(PullRequestState::Merged)),
            "#12 · merged on GitHub"
        );
        assert_eq!(line(&state(PullRequestState::Draft)), "#12 · draft");
    }

    #[test]
    fn what_fails_is_for_the_user_once_its_agent_was_told_enough() {
        let told = |told, told_of_head| PullRequest {
            told,
            told_of_head,
            ..with(&[CheckOutcome::Failed])
        };
        // The third time is still for its agent.
        assert!(!is_for_the_user(&told(3, true)));
        assert!(in_sentences(&told(3, true), "aaa", false)[0].contains("Its agent was told"));
        assert!(is_for_the_user(&told(3, false)));
        assert!(!is_for_the_user(&told(2, false)));
        assert_eq!(
            on_the_line(&told(3, false), "aaa", false),
            "#12 · 1 check failed, for you to look at"
        );
        assert!(in_sentences(&told(3, false), "aaa", false)[0].contains("3 times already"));
    }

    #[test]
    fn merge_comes_back_once_nothing_is_in_the_way_of_what_is_there() {
        assert_eq!(step(None, "aaa", true), Step::Open);
        assert_eq!(step(Some(&open()), "aaa", false), Step::Follow);
        let good = PullRequest {
            can_be_merged: true,
            ..open()
        };
        assert_eq!(step(Some(&good), "aaa", false), Step::Merge);
        // Not what GitHub said it of.
        assert_eq!(step(Some(&good), "bbb", true), Step::Push);
        assert_eq!(step(Some(&good), "bbb", false), Step::Follow);
        let state = |state| PullRequest { state, ..open() };
        let merged = state(PullRequestState::Merged);
        assert_eq!(step(Some(&merged), "aaa", false), Step::Merge);
        assert_eq!(step(Some(&merged), "bbb", true), Step::Open);
        let closed = state(PullRequestState::Closed);
        assert_eq!(step(Some(&closed), "aaa", false), Step::Open);
    }

    #[test]
    fn who_can_read_it_is_said_before_it_is_opened() {
        let said = before_opening("fix", "someone/app", Audience::Everyone, "main", 2);
        assert_eq!(
            said,
            [
                "The branch fix is sent to someone/app on GitHub. It is public: everyone can read \
                 it there.",
                "2 commits of main that are not on GitHub yet can go with it.",
            ]
        );
        let said = before_opening("fix", "someone/app", Audience::Members, "main", 0);
        assert_eq!(said.len(), 1);
    }
}
