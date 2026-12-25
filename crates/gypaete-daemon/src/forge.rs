//! The pull requests of the worktrees, on the forge their repository is
//! shared on (ADR 0009).
//!
//! The forge is only asked when a client asks. What it answered last is kept
//! in memory, for the worktrees to be listed with it: the next daemon knows
//! nothing until it asks. As all that runs a program, it is called from a
//! thread of its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gypaete_agents::pull_request::{end_of, told_of_discussions, told_of_failure};
use gypaete_git::{
    CheckOutcome as ForgeOutcome, PullRequest as Told, PullRequestReview as Review,
    PullRequestState as State,
};
use gypaete_git::{Forge, ForgeError, NewPullRequest, Published, Worktree};
use gypaete_proto::{
    Check, CheckLog, CheckOutcome, Decision, Discussion, DiscussionWords, ErrorCode, ErrorReply,
    OpenPullRequest, PullRequest, PullRequestState, SessionId,
};

use crate::launcher::Report;
use crate::repositories::{Known, Repositories, called, failed, git_error, invalid};

/// The longest end of a log a client is given, in bytes.
const LONGEST_LOG: usize = 256 << 10;

/// What the forge answered last, by worktree, with the branch that was asked
/// about: another one may be checked out since.
#[derive(Debug, Default)]
pub(crate) struct PullRequests(Mutex<HashMap<PathBuf, (String, PullRequest)>>);

impl PullRequests {
    pub(crate) fn of(&self, worktree: &Worktree) -> Option<PullRequest> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (branch, pull_request) = known.get(&worktree.path)?;
        (worktree.branch.as_ref() == Some(branch)).then(|| pull_request.clone())
    }

    /// Notes what was answered, and says whether it is other than before.
    fn note(&self, path: &Path, branch: &str, found: Option<&PullRequest>) -> bool {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = found.map(|found| (branch.to_owned(), found.clone()));
        if known.get(path) == found.as_ref() {
            return false;
        }
        match found {
            Some(found) => known.insert(path.to_owned(), found),
            None => known.remove(path),
        };
        true
    }
}

/// A worktree, on a branch that can have a pull request.
struct Work {
    known: Known,
    /// The branch the main working tree has checked out: where the work goes.
    base: Option<String>,
    worktree: Worktree,
    branch: String,
    /// Where the branch is pushed, when that can be told.
    published: Option<Published>,
}

impl Work {
    /// Whether a pull request is that of this worktree. Another one can have
    /// a branch of the same name: in a fork that is somebody else's, or
    /// before this branch was made.
    fn is_of(&self, told: &Told) -> bool {
        let pushed = self
            .published
            .as_ref()
            .and_then(|there| there.commit.as_ref());
        let same = told.head == self.worktree.head || pushed == Some(&told.head);
        let open = matches!(told.state, State::Open | State::Draft);
        same || (open && !told.from_elsewhere)
    }
}

/// What the agent of a worktree is to be told.
#[derive(Debug)]
pub(crate) struct ToTell {
    pub(crate) repository: String,
    pub(crate) worktree: String,
    /// The session that said the work was ready, if one did.
    pub(crate) said_ready: Option<SessionId>,
    /// What is asked of it, and what others wrote.
    pub(crate) words: String,
    pub(crate) besides: String,
}

impl Repositories {
    fn work(&self, repository: &str, name: &str) -> Result<Work, ErrorReply> {
        let known = self.resolve(repository, None)?;
        if name.is_empty() {
            return Err(invalid(format!(
                "the main working tree of {} has no pull request: its other worktrees do",
                known.name
            )));
        }
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, name)?.clone();
        let Some(branch) = worktree.branch.clone() else {
            return Err(failed(format!(
                "{name} is on no branch: there is none to open a pull request for"
            )));
        };
        let published = self.git.published(&known.path).map_err(git_error)?;
        Ok(Work {
            base: listed[0].branch.clone(),
            published: published.into_iter().find(|there| there.branch == branch),
            known,
            worktree,
            branch,
        })
    }

    /// Asks the forge for the pull request of a worktree. Answers whether
    /// there is anything new, too.
    pub(crate) fn read_pull_request(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<(Option<PullRequest>, bool), ErrorReply> {
        let work = self.work(repository, name)?;
        self.find_pull_request(&work)
    }

    fn find_pull_request(&self, work: &Work) -> Result<(Option<PullRequest>, bool), ErrorReply> {
        let forge = self.forge.as_ref();
        let found = the_one(forge, work).and_then(|told| {
            told.map(|told| {
                let settled = matches!(told.state, State::Merged | State::Closed);
                let checks = if told.has_checks && !settled {
                    forge.checks(&work.known.path, told.number)?
                } else {
                    Vec::new()
                };
                Ok(described(told, checks))
            })
            .transpose()
        });
        let found = found.map_err(forge_error)?;
        let news = self
            .pull_requests
            .note(&work.worktree.path, &work.branch, found.as_ref());
        Ok((found, news))
    }

    /// Sends the branch of a worktree to its remote, and opens a pull request
    /// for it into the branch that the main working tree has checked out.
    /// `pushed` is called once the remote has it, whatever comes next.
    pub(crate) fn open_pull_request(
        &self,
        repository: &str,
        name: &str,
        open: &OpenPullRequest,
        pushed: impl FnOnce(),
    ) -> Result<PullRequest, ErrorReply> {
        let work = self.work(repository, name)?;
        let title = open.title.trim();
        if title.is_empty() {
            return Err(invalid("a pull request needs a title"));
        }
        if work.worktree.head != open.head {
            return Err(failed(format!(
                "{name} has another commit than the one that was agreed to: look at it again"
            )));
        }
        let Some(base) = &work.base else {
            return Err(failed(format!(
                "the main working tree of {} is on no branch: there is none for the pull request \
                 to go into",
                work.known.name
            )));
        };
        let Some(there) = &work.published else {
            return Err(failed(format!(
                "nothing says which remote of {} the branch {} goes to",
                work.known.name, work.branch
            )));
        };
        // Nothing is sent when it cannot be opened: the forge cannot be
        // reached, or it has one already.
        let before = the_one(self.forge.as_ref(), &work).map_err(forge_error)?;
        if let Some(before) = before.filter(|told| matches!(told.state, State::Open | State::Draft))
        {
            return Err(failed(format!(
                "{} has a pull request already: {}",
                work.branch, before.url
            )));
        }
        if there.commit.as_ref() != Some(&open.head) {
            self.git.push(&work.known.path, there).map_err(git_error)?;
            pushed();
        }
        let new = NewPullRequest {
            head: &work.branch,
            base,
            title,
            text: open.text.trim(),
            draft: open.draft,
        };
        let number = self.forge.open(&work.known.path, new).map_err(|error| {
            failed(format!(
                "{} is on {}, but no pull request was opened: {}",
                work.branch,
                there.remote,
                Report(&error)
            ))
        })?;
        // It is there, whether it can be read now or not.
        let read = self.read_pull_request(repository, name);
        if let Ok((Some(found), _)) = read
            && found.number == number
        {
            return Ok(found);
        }
        let opened = PullRequest {
            number,
            title: title.to_owned(),
            state: if open.draft {
                PullRequestState::Draft
            } else {
                PullRequestState::Open
            },
            head: open.head.clone(),
            base: base.clone(),
            ..PullRequest::default()
        };
        self.pull_requests
            .note(&work.worktree.path, &work.branch, Some(&opened));
        Ok(opened)
    }

    /// What a check of a worktree's pull request that failed printed.
    pub(crate) fn read_check_log(
        &self,
        repository: &str,
        name: &str,
        job: &str,
    ) -> Result<CheckLog, ErrorReply> {
        let work = self.work(repository, name)?;
        let log = self.log_of(&work, job)?;
        let (text, cut) = end_of(&log, LONGEST_LOG);
        Ok(CheckLog {
            text: text.to_owned(),
            cut,
        })
    }

    fn log_of(&self, work: &Work, job: &str) -> Result<String, ErrorReply> {
        if job.is_empty() {
            return Err(invalid(
                "GitHub has no log of this check: another service runs it, and its page has more",
            ));
        }
        self.forge
            .failed_log(&work.known.path, job)
            .map_err(forge_error)
    }

    /// What people say of a worktree's pull request.
    pub(crate) fn read_discussions(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<Vec<Discussion>, ErrorReply> {
        let work = self.work(repository, name)?;
        let (pull_request, _) = self.has_one(&work)?;
        self.discussions_of(&work, &pull_request)
    }

    fn discussions_of(
        &self,
        work: &Work,
        pull_request: &PullRequest,
    ) -> Result<Vec<Discussion>, ErrorReply> {
        let told = self
            .forge
            .discussions(&work.known.path, pull_request.number)
            .map_err(forge_error)?;
        Ok(told
            .into_iter()
            .map(|one| Discussion {
                id: one.id,
                url: one.url,
                file: one.file,
                line: one.line,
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
            .collect())
    }

    /// The pull request of a worktree, which is to have one.
    fn has_one(&self, work: &Work) -> Result<(PullRequest, bool), ErrorReply> {
        let (found, news) = self.find_pull_request(work)?;
        let found = found.ok_or_else(|| {
            ErrorReply::new(
                ErrorCode::NotFound,
                format!("{} has no pull request", work.branch),
            )
        })?;
        Ok((found, news))
    }

    /// What the agent of a worktree is to be told of a check that failed.
    pub(crate) fn tell_check(
        &self,
        repository: &str,
        name: &str,
        job: &str,
    ) -> Result<ToTell, ErrorReply> {
        let work = self.work(repository, name)?;
        let (pull_request, _) = self.has_one(&work)?;
        let check = pull_request
            .checks
            .iter()
            .find(|check| !job.is_empty() && check.job == job);
        let Some(check) = check else {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                format!(
                    "this check is no longer among those of pull request {}, or has no log",
                    pull_request.number
                ),
            ));
        };
        if check.outcome != CheckOutcome::Failed {
            return Err(failed(format!("{} has not failed", check.name)));
        }
        let log = self.log_of(&work, job)?;
        Ok(self.to_tell(&work, name, told_of_failure(&pull_request, check, &log)))
    }

    /// What it is to be told of what people say, by the names of the
    /// discussions.
    pub(crate) fn tell_discussions(
        &self,
        repository: &str,
        name: &str,
        ids: &[String],
    ) -> Result<ToTell, ErrorReply> {
        let work = self.work(repository, name)?;
        let (pull_request, _) = self.has_one(&work)?;
        let mut chosen = self.discussions_of(&work, &pull_request)?;
        chosen.retain(|one| ids.contains(&one.id));
        if chosen.is_empty() || ids.iter().any(|id| chosen.iter().all(|one| one.id != *id)) {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                "what was chosen is no longer said there: read it again",
            ));
        }
        Ok(self.to_tell(&work, name, told_of_discussions(&pull_request, &chosen)))
    }

    fn to_tell(&self, work: &Work, name: &str, (words, besides): (String, String)) -> ToTell {
        // Whatever was committed since, its author is the same.
        let said_ready = self.marks().ok().and_then(|marks| {
            let mark = marks
                .into_iter()
                .find(|mark| mark.path == work.worktree.path);
            mark?.session
        });
        ToTell {
            repository: work.known.name.clone(),
            worktree: name.to_owned(),
            said_ready,
            words,
            besides,
        }
    }
}

/// The pull request of a worktree: the one that is open, or else the last
/// one that was.
fn the_one(forge: &dyn Forge, work: &Work) -> Result<Option<Told>, ForgeError> {
    let mut told = forge.pull_requests(&work.known.path, &work.branch)?;
    told.retain(|told| work.is_of(told));
    // The first of those that are alike stays the first: the newest.
    told.sort_by_key(|told| !matches!(told.state, State::Open | State::Draft));
    Ok(told.into_iter().next())
}

fn described(told: Told, checks: Vec<gypaete_git::Check>) -> PullRequest {
    PullRequest {
        number: told.number,
        url: told.url,
        title: told.title,
        state: match told.state {
            State::Unknown => PullRequestState::Unknown,
            State::Draft => PullRequestState::Draft,
            State::Open => PullRequestState::Open,
            State::Merged => PullRequestState::Merged,
            State::Closed => PullRequestState::Closed,
        },
        head: told.head,
        base: told.base,
        decision: match told.review {
            Review::None => Decision::None,
            Review::Awaited => Decision::Awaited,
            Review::Approved => Decision::Approved,
            Review::ChangesAsked => Decision::ChangesAsked,
        },
        conflicts: told.conflicts,
        can_be_merged: told.can_be_merged,
        checks: checks
            .into_iter()
            .map(|check| Check {
                name: check.name,
                workflow: check.workflow,
                outcome: match check.outcome {
                    ForgeOutcome::Unknown => CheckOutcome::Unknown,
                    ForgeOutcome::Running => CheckOutcome::Running,
                    ForgeOutcome::Passed => CheckOutcome::Passed,
                    ForgeOutcome::Failed => CheckOutcome::Failed,
                    ForgeOutcome::Skipped => CheckOutcome::Skipped,
                    ForgeOutcome::Cancelled => CheckOutcome::Cancelled,
                },
                url: check.url,
                job: check.job,
            })
            .collect(),
    }
}

fn forge_error(error: ForgeError) -> ErrorReply {
    failed(Report(&error).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(head: &str, pushed: Option<&str>) -> Work {
        Work {
            known: Known {
                name: "app".to_owned(),
                path: PathBuf::from("/app"),
                order: Vec::new(),
                review: true,
                first_commits: Vec::new(),
            },
            base: Some("main".to_owned()),
            worktree: Worktree {
                path: PathBuf::from("/trees/fix"),
                head: head.to_owned(),
                branch: Some("fix".to_owned()),
                bare: false,
                locked: false,
                prunable: false,
            },
            branch: "fix".to_owned(),
            published: Some(Published {
                branch: "fix".to_owned(),
                remote: "origin".to_owned(),
                commit: pushed.map(str::to_owned),
                follows: true,
            }),
        }
    }

    #[test]
    fn a_pull_request_of_somebody_else_is_not_that_of_the_worktree() {
        let told = |state, head: &str, from_elsewhere| Told {
            state,
            head: head.to_owned(),
            from_elsewhere,
            ..Told::default()
        };
        let mine = work("b2", Some("a1"));
        // Pushed to by another hand, or not fetched yet.
        assert!(mine.is_of(&told(State::Open, "c3", false)));
        assert!(!mine.is_of(&told(State::Open, "c3", true)));
        assert!(!mine.is_of(&told(State::Merged, "c3", false)));
        // From a fork of the user, and one that was merged as it is here.
        assert!(mine.is_of(&told(State::Draft, "a1", true)));
        assert!(mine.is_of(&told(State::Merged, "b2", false)));
        assert!(!work("b2", None).is_of(&told(State::Closed, "a1", false)));
    }

    #[test]
    fn what_is_known_is_that_of_the_branch_that_is_checked_out() {
        let known = PullRequests::default();
        let mut worktree = work("b2", None).worktree;
        let one = PullRequest {
            number: 1,
            ..PullRequest::default()
        };
        assert!(known.note(&worktree.path, "fix", Some(&one)));
        assert!(!known.note(&worktree.path, "fix", Some(&one)));
        assert_eq!(known.of(&worktree), Some(one));
        worktree.branch = Some("other".to_owned());
        assert_eq!(known.of(&worktree), None);
        assert!(known.note(&worktree.path, "other", None));
        assert!(!known.note(&worktree.path, "other", None));
    }
}
