//! The pull requests of the worktrees, on the forge their repository is
//! shared on (ADR 0009), for the repositories that chose them (ADR 0065).
//!
//! The forge is asked when a client asks, and with the remotes. What is kept
//! of its answers is in [`crate::followed`]. As all that runs a program, it
//! is called from a thread of its own.

use std::path::Path;

use gypaete_agents::pull_request::{Failure, end_of, told_of_discussions, told_of_failures};
use gypaete_git::{
    Audience as ForgeAudience, CheckOutcome as ForgeOutcome, PullRequest as Told,
    PullRequestReview as Review, PullRequestState as State,
};
use gypaete_git::{Forge, ForgeError, NewPullRequest, Published, Worktree};
use gypaete_proto::{
    Approval, Audience, Card, Check, CheckLog, CheckOutcome, Discussion, DiscussionWords,
    ErrorCode, ErrorReply, OpenPullRequest, PullRequest, PullRequestDraft, PullRequestState,
    SessionId, SessionInfo, WorktreeInfo,
};

use crate::followed::{ToldFailure, is_open};
use crate::launcher::Report;
use crate::repositories::{Known, Repositories, called, failed, git_error, invalid, name_of};
use crate::reviews;
use crate::updates::agent_of;

/// The longest end of a log a client is given, in bytes.
const LONGEST_LOG: usize = 256 << 10;

/// How many logs an agent is given at once, when several checks failed.
const MOST_LOGS: usize = 3;

/// What the thread that owns the state of the daemon knows, for the agents
/// that are to be told by themselves that a check failed.
#[derive(Debug, Default)]
pub(crate) struct Following {
    pub(crate) sessions: Vec<SessionInfo>,
    /// The failures that wait for an agent to be at rest.
    pub(crate) held: Vec<ToldFailure>,
}

/// A worktree, on a branch that can have a pull request.
struct Work {
    known: Known,
    /// The branch the main working tree has checked out: where the work goes.
    base: Option<String>,
    /// The commit the remote has there, and the one that is there here.
    base_there: Option<String>,
    main_head: String,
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
    /// The failure it is about, if it is one.
    pub(crate) failure: Option<ToldFailure>,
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
        let worktree = called(&listed, &known.name, name)?;
        let published = self.git.published(&known.path).map_err(git_error)?;
        work_in(&known, &listed[0], worktree, &published).ok_or_else(|| {
            failed(format!(
                "{name} is on no branch: there is none to open a pull request for"
            ))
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
        let question = self.pull_requests.ask();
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
        let news =
            self.pull_requests
                .note(question, &work.worktree.path, &work.branch, found.as_ref());
        let found = found.map(|found| (self.pull_requests).described(&work.worktree.path, found));
        Ok((found, news))
    }

    /// Asks the forge again about a worktree that has a pull request, after
    /// something was done to it here. Answers whether there is anything new:
    /// a forge that does not answer has none.
    pub(crate) fn refresh_pull_request(&self, repository: &str, name: &str) -> bool {
        let refresh = || -> Result<bool, ErrorReply> {
            let work = self.work(repository, name)?;
            if !work.known.pull_requests || !self.pull_requests.has_one(&work.worktree.path) {
                return Ok(false);
            }
            Ok(self.find_pull_request(&work)?.1)
        };
        // The main working tree has none.
        !name.is_empty()
            && refresh().unwrap_or_else(|error| {
                log::info!("{name}: {}", error.message);
                false
            })
    }

    /// Has the work of the worktrees of a repository merged by pull request,
    /// or on this machine. The forge is asked first: what is missing is said
    /// then, and not when a pull request is wanted.
    pub(crate) fn set_pull_requests(&self, repository: &str, on: bool) -> Result<(), ErrorReply> {
        let known = self.resolve(repository, None)?;
        if on {
            let there = self.forge.repository(&known.path).map_err(forge_error)?;
            if !there.merge_commits {
                return Err(failed(format!(
                    "{} only takes pull requests that are squashed or rebased, and Gypaete merges \
                     with a merge commit: allow those in the settings of the repository on \
                     GitHub",
                    there.name
                )));
            }
        }
        self.choose_pull_requests(&known.name, on)?;
        if on {
            // What is there already is shown at once.
            let (_, _, done) = self.follow_pull_requests(&known, &Following::default());
            if let Err(error) = done {
                log::info!("{}: {}", known.name, error.message);
            }
        }
        Ok(())
    }

    /// Asks the forge about the worktrees of a repository that are ready or
    /// have a pull request. Answers whether there is anything new, what
    /// agents are to be told by themselves, and what went wrong: the forge
    /// is then not asked about the others.
    pub(crate) fn follow_pull_requests(
        &self,
        known: &Known,
        following: &Following,
    ) -> (bool, Vec<ToTell>, Result<(), ErrorReply>) {
        let (mut news, mut to_tell) = (false, Vec::new());
        let done = self.follow_each(known, following, &mut news, &mut to_tell);
        (news, to_tell, done)
    }

    fn follow_each(
        &self,
        known: &Known,
        following: &Following,
        news: &mut bool,
        to_tell: &mut Vec<ToTell>,
    ) -> Result<(), ErrorReply> {
        let listed = self.listed(&known.path)?;
        let marks = self.marks()?;
        let published = self.git.published(&known.path).map_err(git_error)?;
        for worktree in &listed[1..] {
            let is_ready = marks
                .iter()
                .any(|mark| mark.path == worktree.path && mark.head == worktree.head);
            if worktree.prunable || !(is_ready || self.pull_requests.has_one(&worktree.path)) {
                continue;
            }
            let Some(work) = work_in(known, &listed[0], worktree, &published) else {
                continue;
            };
            let (found, changed) = self.find_pull_request(&work)?;
            *news |= changed;
            let Some(found) = found else {
                continue;
            };
            let path = &worktree.path;
            let held = |one: &ToldFailure| one.path == *path && one.head == found.head;
            if !self.pull_requests.is_to_be_told(path, &found) || following.held.iter().any(held) {
                continue;
            }
            // Nothing is read for nobody: it is looked at again with the next
            // fetch, when an agent may be there.
            let name = name_of(1, worktree);
            let there = WorktreeInfo {
                repository: known.name.clone(),
                name: name.clone(),
                ..WorktreeInfo::default()
            };
            if agent_of(&there, None, &following.sessions).is_none() {
                continue;
            }
            to_tell.push(self.failures_of(&work, &name, &found));
        }
        Ok(())
    }

    /// Everything that failed on a commit, with the logs of the first ones.
    fn failures_of(&self, work: &Work, name: &str, pull_request: &PullRequest) -> ToTell {
        let failed: Vec<&Check> = pull_request
            .checks
            .iter()
            .filter(|check| check.outcome == CheckOutcome::Failed)
            .collect();
        let failures: Vec<Failure<'_>> = failed
            .iter()
            .enumerate()
            .map(|(index, check)| {
                let has_log = index < MOST_LOGS && !check.job.is_empty();
                let log = has_log.then(|| self.forge.failed_log(&work.known.path, &check.job));
                let log = log.and_then(|log| {
                    log.inspect_err(|error| log::info!("{}: {}", check.name, Report(error)))
                        .ok()
                });
                Failure { check, log }
            })
            .collect();
        let told = told_of_failures(pull_request, &failures);
        self.to_tell(
            work,
            name,
            told,
            Some(told_failure(work, pull_request, false)),
        )
    }

    /// Pushes what the agent of a worktree committed since it was told by
    /// itself that a check failed, once it says that it is ready again and
    /// no review is in the way. The user agreed to it when they opened the
    /// pull request (ADR 0065). Answers whether there is anything new.
    pub(crate) fn push_correction(&self, path: &Path) -> Result<bool, ErrorReply> {
        let Some(place) = self.locate(path) else {
            return Ok(false);
        };
        if place.worktree.is_empty() || !self.pull_requests.may_await_a_correction(&place.path) {
            return Ok(false);
        }
        let work = self.work(&place.repository, &place.worktree)?;
        let (Some(there), true) = (&work.published, work.known.pull_requests) else {
            return Ok(false);
        };
        let head = &work.worktree.head;
        let is_ready = self.marks()?.iter().any(|mark| {
            mark.path == work.worktree.path
                && mark.head == *head
                && (mark.review.as_ref()).is_none_or(|kept| reviews::ended_well(&kept.review))
        });
        if !is_ready || there.commit.as_ref() == Some(head) {
            return Ok(false);
        }
        // As it is now: it may have been merged, closed or pushed to since.
        let (Some(found), _) = self.find_pull_request(&work)? else {
            return Ok(false);
        };
        let awaits = (self.pull_requests).awaits_a_correction(
            &work.worktree.path,
            found.number,
            &found.head,
        );
        if !is_open(&found) || !awaits {
            return Ok(false);
        }
        self.git
            .push(&work.known.path, there, None)
            .map_err(git_error)?;
        log::info!(
            "{} was pushed to pull request {}, as a correction",
            work.branch,
            found.number
        );
        self.refresh_pull_request(&place.repository, &place.worktree);
        Ok(true)
    }

    /// Has the forge merge the pull request of a worktree, which brings the
    /// commit `head`, and brings the main working tree forward to it.
    /// Whatever can be known to prevent the second is looked for before the
    /// first.
    pub(crate) fn merge_pull_request(
        &self,
        known: &Known,
        main: &Worktree,
        worktree: &Worktree,
        head: &str,
    ) -> Result<(), ErrorReply> {
        let published = self.git.published(&known.path).map_err(git_error)?;
        let name = name_of(1, worktree);
        let Some(work) = work_in(known, main, worktree, &published) else {
            return Err(failed(format!(
                "{name} is on no branch: it has no pull request"
            )));
        };
        // What changes is told once this is over, however it ends.
        let found = self.has_one(&work, &|| {})?;
        let number = found.number;
        if worktree.head != head || found.head != head {
            return Err(failed(format!(
                "pull request {number} does not bring what {name} has now: push it, and look at \
                 it again"
            )));
        }
        if work.base.as_ref() != Some(&found.base) {
            return Err(failed(format!(
                "pull request {number} goes into {}, which the main working tree does not have \
                 checked out",
                found.base
            )));
        }
        let base = |published: &[Published]| -> Result<String, ErrorReply> {
            published
                .iter()
                .find(|there| there.branch == found.base)
                .and_then(|there| there.commit.clone())
                .ok_or_else(|| failed(format!("{} is not on the remote", found.base)))
        };
        let missing = |from: &str, of: &str| {
            self.git
                .commits_missing_from(&known.path, from, of)
                .map_err(git_error)
        };
        let before = base(&published)?;
        if missing(&before, &main.head)? > 0 && missing(head, &main.head)? > 0 {
            return Err(failed(format!(
                "the main working tree has commits that neither GitHub nor pull request {number} \
                 has: push {} first",
                found.base
            )));
        }
        // One that GitHub merged already is only to be taken in.
        if found.state != PullRequestState::Merged {
            if let Some(why) = in_the_way_of(&found) {
                return Err(failed(format!(
                    "pull request {number} cannot be merged: {why}"
                )));
            }
            self.forge
                .merge(&known.path, number, head)
                .map_err(forge_error)?;
            let now = self.has_one(&work, &|| {})?;
            if now.state != PullRequestState::Merged {
                return Err(failed(format!(
                    "GitHub took pull request {number} in, and has not merged it yet, as in a \
                     queue: {name} stays until it is"
                )));
            }
        }
        let taken_in = || -> Result<(), ErrorReply> {
            self.git.fetch(&known.path, true).map_err(git_error)?;
            let now = base(&self.git.published(&known.path).map_err(git_error)?)?;
            if missing(&now, head)? > 0 {
                return Err(failed(format!(
                    "{} does not have it on the remote yet",
                    found.base
                )));
            }
            self.git.fast_forward(&main.path, &now).map_err(git_error)
        };
        taken_in().map_err(|mut error| {
            error.message = format!(
                "GitHub merged it, but the main working tree was not brought forward: {}. {name} \
                 was left as it is",
                error.message
            );
            error
        })
    }

    /// What is to be shown to the user before a pull request is opened.
    pub(crate) fn prepare_pull_request(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<PullRequestDraft, ErrorReply> {
        let work = self.work(repository, name)?;
        let (base, there) = self.goes_into(&work)?;
        let on_forge = (self.forge.repository(&work.known.path)).map_err(forge_error)?;
        let mark = self
            .marks()?
            .into_iter()
            .find(|mark| mark.path == work.worktree.path && mark.head == work.worktree.head);
        let (title, text) = mark.map_or_else(
            || (work.branch.clone(), String::new()),
            |mark| (mark.summary, in_markdown(&mark.card)),
        );
        Ok(PullRequestDraft {
            head: work.worktree.head.clone(),
            title,
            text,
            besides: self
                .git
                .commits_missing_from(&work.known.path, &there, &work.main_head)
                .map_err(git_error)?,
            base,
            repository: on_forge.name,
            audience: match on_forge.audience {
                ForgeAudience::Unknown => Audience::Unknown,
                ForgeAudience::Everyone => Audience::Everyone,
                ForgeAudience::Company => Audience::Company,
                ForgeAudience::Members => Audience::Members,
            },
        })
    }

    /// The branch that a pull request would go into, and the commit the
    /// remote has there.
    fn goes_into(&self, work: &Work) -> Result<(String, String), ErrorReply> {
        let Some(base) = &work.base else {
            return Err(failed(format!(
                "the main working tree of {} is on no branch: there is none for the pull request \
                 to go into",
                work.known.name
            )));
        };
        let Some(there) = &work.base_there else {
            return Err(failed(format!(
                "{base} is not on the remote of {} yet: push it first",
                work.known.name
            )));
        };
        Ok((base.clone(), there.clone()))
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
        let (base, _) = self.goes_into(&work)?;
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
            self.git
                .push(&work.known.path, there, None)
                .map_err(git_error)?;
            pushed();
        }
        let new = NewPullRequest {
            head: &work.branch,
            base: &base,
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
        self.pull_requests.opened(&work.worktree.path, number);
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
            base,
            ..PullRequest::default()
        };
        let question = self.pull_requests.ask();
        self.pull_requests
            .note(question, &work.worktree.path, &work.branch, Some(&opened));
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
        news: &dyn Fn(),
    ) -> Result<Vec<Discussion>, ErrorReply> {
        let work = self.work(repository, name)?;
        let pull_request = self.has_one(&work, news)?;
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

    /// The pull request of a worktree, which is to have one. `news` is called
    /// when it is other than what was known.
    fn has_one(&self, work: &Work, news: &dyn Fn()) -> Result<PullRequest, ErrorReply> {
        let (found, changed) = self.find_pull_request(work)?;
        if changed {
            news();
        }
        found.ok_or_else(|| {
            ErrorReply::new(
                ErrorCode::NotFound,
                format!("{} has no pull request", work.branch),
            )
        })
    }

    /// What the agent of a worktree is to be told of a check that failed.
    pub(crate) fn tell_check(
        &self,
        repository: &str,
        name: &str,
        job: &str,
        news: &dyn Fn(),
    ) -> Result<ToTell, ErrorReply> {
        let work = self.work(repository, name)?;
        let pull_request = self.has_one(&work, news)?;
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
        let failure = Failure {
            check,
            log: Some(log),
        };
        let told = told_of_failures(&pull_request, &[failure]);
        let failure = told_failure(&work, &pull_request, true);
        Ok(self.to_tell(&work, name, told, Some(failure)))
    }

    /// What it is to be told of what people say, by the names of the
    /// discussions.
    pub(crate) fn tell_discussions(
        &self,
        repository: &str,
        name: &str,
        ids: &[String],
        news: &dyn Fn(),
    ) -> Result<ToTell, ErrorReply> {
        let work = self.work(repository, name)?;
        let pull_request = self.has_one(&work, news)?;
        let mut chosen = self.discussions_of(&work, &pull_request)?;
        chosen.retain(|one| ids.contains(&one.id));
        if chosen.is_empty() || ids.iter().any(|id| chosen.iter().all(|one| one.id != *id)) {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                "what was chosen is no longer said there: read it again",
            ));
        }
        let told = told_of_discussions(&pull_request, &chosen);
        Ok(self.to_tell(&work, name, told, None))
    }

    fn to_tell(
        &self,
        work: &Work,
        name: &str,
        (words, besides): (String, String),
        failure: Option<ToldFailure>,
    ) -> ToTell {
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
            failure,
        }
    }
}

/// A worktree with its branch and where that goes; nothing when it is on
/// none.
fn work_in(
    known: &Known,
    main: &Worktree,
    worktree: &Worktree,
    published: &[Published],
) -> Option<Work> {
    let branch = worktree.branch.clone()?;
    let of = |branch: &str| published.iter().find(|there| there.branch == branch);
    let base = main.branch.clone();
    Some(Work {
        base_there: base
            .as_deref()
            .and_then(of)
            .and_then(|there| there.commit.clone()),
        base,
        main_head: main.head.clone(),
        published: of(&branch).cloned(),
        known: known.clone(),
        worktree: worktree.clone(),
        branch,
    })
}

fn told_failure(work: &Work, pull_request: &PullRequest, by_hand: bool) -> ToldFailure {
    ToldFailure {
        path: work.worktree.path.clone(),
        number: pull_request.number,
        head: pull_request.head.clone(),
        by_hand,
    }
}

/// What keeps a pull request from being merged, as far as the forge said.
fn in_the_way_of(pull_request: &PullRequest) -> Option<&'static str> {
    let has = |outcome| {
        let mut checks = pull_request.checks.iter();
        checks.any(|check| check.outcome == outcome)
    };
    match pull_request.state {
        PullRequestState::Closed => Some("it was closed on GitHub"),
        PullRequestState::Draft => Some("it is a draft"),
        _ if pull_request.conflicts => Some("it conflicts with the branch it goes into"),
        _ if pull_request.can_be_merged => None,
        _ if pull_request.decision == Approval::ChangesAsked => Some("somebody asked for changes"),
        _ if has(CheckOutcome::Failed) => Some("a check failed"),
        _ if has(CheckOutcome::Running) => Some("its checks are not over"),
        _ if pull_request.decision == Approval::Awaited => Some("it has to be approved first"),
        _ => Some("GitHub does not say yet that nothing is in its way: ask again in a moment"),
    }
}

/// The card of an agent, as the text of a pull request.
fn in_markdown(card: &Card) -> String {
    let parts = [
        ("", &card.for_you),
        ("## How to see it\n\n", &card.how_to_see),
        ("## What could go wrong\n\n", &card.could_go_wrong),
        ("## Not done\n\n", &card.not_done),
    ];
    let parts: Vec<String> = parts
        .into_iter()
        .filter(|(_, words)| !words.trim().is_empty())
        .map(|(heading, words)| format!("{heading}{}", words.trim()))
        .collect();
    parts.join("\n\n")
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
            Review::None => Approval::None,
            Review::Awaited => Approval::Awaited,
            Review::Approved => Approval::Approved,
            Review::ChangesAsked => Approval::ChangesAsked,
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
        // Whoever keeps it says so.
        told: 0,
        told_of_head: false,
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
                path: Path::new("/app").to_owned(),
                order: Vec::new(),
                review: true,
                pull_requests: true,
                leaks: true,
                first_commits: Vec::new(),
            },
            base: Some("main".to_owned()),
            base_there: None,
            main_head: String::new(),
            worktree: Worktree {
                path: Path::new("/trees/fix").to_owned(),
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
    fn what_keeps_it_from_being_merged_is_said() {
        let mut one = PullRequest {
            state: PullRequestState::Open,
            can_be_merged: true,
            ..PullRequest::default()
        };
        assert_eq!(in_the_way_of(&one), None);
        // Nothing that GitHub requires: it says itself that it can go.
        one.checks.push(Check {
            outcome: CheckOutcome::Failed,
            ..Check::default()
        });
        assert_eq!(in_the_way_of(&one), None);
        one.can_be_merged = false;
        assert_eq!(in_the_way_of(&one), Some("a check failed"));
        one.decision = Approval::ChangesAsked;
        assert_eq!(in_the_way_of(&one), Some("somebody asked for changes"));
        one.state = PullRequestState::Closed;
        assert_eq!(in_the_way_of(&one), Some("it was closed on GitHub"));
        let unsaid = in_the_way_of(&PullRequest::default());
        assert!(unsaid.is_some_and(|why| why.contains("does not say yet")));
    }

    #[test]
    fn a_card_is_the_text_of_the_pull_request() {
        let card = Card {
            for_you: "The bones turn.\n".to_owned(),
            not_done: "- The teeth.".to_owned(),
            ..Card::default()
        };
        assert_eq!(
            in_markdown(&card),
            "The bones turn.\n\n## Not done\n\n- The teeth."
        );
        assert_eq!(in_markdown(&Card::default()), "");
    }
}
