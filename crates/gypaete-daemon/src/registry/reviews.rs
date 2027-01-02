//! The reviews of the work of worktrees, by agents that did not write it
//! (ADR 0058), and what the users asked in the sessions of worktrees, which
//! is what a reviewer reads first.
//!
//! When `gypaete ready` is accepted from Claude Code in a worktree of a
//! repository that has reviews on, a second Claude Code starts in a tab of
//! that worktree. It ends with `gypaete reviewed`; git must then find the
//! worktree as it was. Its blocking points go back to the author while
//! reviews are left; the user hears of it once it is over.
//!
//! What is under way is held here, and kept beside what is ready, in the
//! order it happens, by a thread of its own.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;

use gypaete_agents::review::{self, QuestionAsked, ToReview};
use gypaete_agents::{Agent, Combined};
use gypaete_host::HostConfig;
use gypaete_proto::local::REVIEWER_VARIABLE;
use gypaete_proto::{
    AgentEvent, AgentEventKind, Candidate, Card, ErrorCode, ErrorReply, MergeTogether, PointAnswer,
    Question, QuestionStep, ReviewStep, ServerEvent, ServerReply, SessionId, SessionInfo,
    SessionReview, StartSession, Verdict,
};
use gypaete_term::GridSize;
use gypaete_term::pty::Command;

use crate::combine::CHECK_SCRIPT;
use crate::launcher::Launch;
use crate::messages::Topic;
use crate::others::Refresher;
use crate::repositories::{Plan, Readied, Repositories, Reviewing};
use crate::reviews::{self, Agreed, Kept};
use crate::together::Merge;

use super::starting::{Starting, emulator, environ};
use super::{Event, Registry, Request, now_ms};

/// What the requests that start reviewers are answered to: no client.
const NOBODY: u64 = u64::MAX;

/// What a review of a worktree that is under way is.
#[derive(Debug)]
struct Live {
    /// The commit that was said to be ready, which it belongs to.
    ready: String,
    kept: Kept,
    /// Its blocking points were written to its author.
    written: bool,
    /// What its reviewer found is being checked with git.
    taking: bool,
    /// It is of what an agent repaired in the folder of a merge, in this
    /// repository: it is kept with the merge.
    merge: Option<String>,
    /// What the session of the tests is given, when the user agreed to merge
    /// it once reviewed. Not kept: a daemon that starts has its own
    /// environment only.
    start: Option<StartSession>,
}

/// What the review of a worktree is for a set that goes by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ForASet {
    Goes,
    /// It is not over.
    Waits,
    /// The user is to look at it first, for this reason.
    Stops(String),
}

/// What a thread did for the reviews, for the thread that owns the state.
#[derive(Debug)]
pub(crate) enum ReviewDone {
    /// A worktree was said to be ready, or could not be.
    Readied {
        request: Request,
        summary: String,
        /// The questions of its agent that wait for the user.
        unanswered: Vec<u64>,
        readied: Box<Result<Readied, ErrorReply>>,
    },
    /// What a reviewer found was checked with git, and kept.
    Taken {
        request: Request,
        path: PathBuf,
        ready: String,
        kept: Box<Kept>,
    },
}

/// What the thread that keeps the reviews is given, in the order it is to
/// do it.
enum Job {
    Keep {
        path: PathBuf,
        ready: String,
        kept: Kept,
    },
    Take {
        request: Request,
        path: PathBuf,
        ready: String,
        kept: Kept,
    },
}

pub(crate) struct Reviews {
    live: BTreeMap<PathBuf, Live>,
    /// The sessions whose next request was written by Gypaete, and what it
    /// was about.
    typed: HashMap<SessionId, Topic>,
    next_request: u64,
    jobs: Option<Sender<Job>>,
}

impl std::fmt::Debug for Reviews {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reviews")
            .field("live", &self.live)
            .finish_non_exhaustive()
    }
}

impl Reviews {
    /// Takes up the reviews that are kept, and starts the thread that keeps
    /// them from now on.
    pub(crate) fn open(repositories: &Arc<Repositories>, events: &mpsc::SyncSender<Event>) -> Self {
        let marks = repositories.marks().unwrap_or_else(|error| {
            log::warn!("{}", error.message);
            Vec::new()
        });
        let live = marks
            .into_iter()
            .filter_map(|mark| {
                let kept = mark.review?;
                Some((
                    mark.path,
                    Live {
                        ready: mark.head,
                        // A daemon that stopped may have written its points:
                        // its author is not asked twice.
                        written: kept.review.step == ReviewStep::Returned,
                        kept,
                        taking: false,
                        merge: None,
                        start: None,
                    },
                ))
            })
            .collect();
        let (jobs, to_do) = mpsc::channel::<Job>();
        let repositories = Arc::clone(repositories);
        let events = events.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-reviews".to_owned())
            .spawn(move || {
                while let Ok(job) = to_do.recv() {
                    keep(&repositories, &events, job);
                }
            });
        if let Err(error) = &spawned {
            log::error!("failed to start the thread that keeps the reviews: {error}");
        }
        Self {
            live,
            typed: HashMap::new(),
            next_request: 0,
            jobs: spawned.ok().map(|_| jobs),
        }
    }

    /// What a session has to do with a review.
    pub(crate) fn of(&self, session: &SessionId) -> Option<SessionReview> {
        let mut news = None;
        for live in self.live.values() {
            if live.kept.review.session.as_ref() == Some(session) {
                return Some(SessionReview::Reviewer);
            }
            // What is repaired is told with the merge.
            if live.merge.is_none() && live.kept.author.as_ref() == Some(session) {
                news = Some(SessionReview::Author(live.kept.news()));
            }
        }
        news
    }

    fn reviewed_by(&mut self, session: &SessionId) -> Option<(&PathBuf, &mut Live)> {
        self.live
            .iter_mut()
            .find(|(_, live)| live.kept.review.session.as_ref() == Some(session))
    }

    fn send(&self, job: Job) {
        match &self.jobs {
            Some(jobs) => drop(jobs.send(job)),
            None => log::warn!("a review is not kept: nothing keeps them"),
        }
    }
}

/// Has what corrects a failed check pushed to the pull request of a worktree,
/// if that is what it now has and its review allows it (ADR 0065). It goes
/// to the network: on a thread of its own, which nobody waits for.
fn push_correction(
    repositories: &Arc<Repositories>,
    events: &mpsc::SyncSender<Event>,
    path: PathBuf,
) {
    let (repositories, events) = (Arc::clone(repositories), events.clone());
    let push = move || match repositories.push_correction(&path) {
        Ok(false) => {}
        Ok(true) => drop(events.send(Event::WorktreesChanged)),
        Err(error) => log::warn!("{} was not pushed: {}", path.display(), error.message),
    };
    let spawned = thread::Builder::new()
        .name("gypaete-git".to_owned())
        .spawn(push);
    if let Err(error) = spawned {
        log::warn!("a correction was not pushed: {error}");
    }
}

/// Does what the thread that keeps the reviews is given.
fn keep(repositories: &Arc<Repositories>, events: &mpsc::SyncSender<Event>, job: Job) {
    match job {
        Job::Keep { path, ready, kept } => {
            if let Err(error) = repositories.keep_review(&path, &ready, &kept) {
                log::warn!("{}", error.message);
            }
            push_correction(repositories, events, path);
            let _ = events.send(Event::WorktreesChanged);
        }
        Job::Take {
            request,
            path,
            ready,
            mut kept,
        } => {
            if let Some(why) = repositories.changed_under_review(&path, &kept.review.head) {
                kept.review.step = ReviewStep::Void(why);
                // Its words are not shown: they are of another worktree.
                kept.review.verdict = None;
            }
            if let Err(error) = repositories.keep_review(&path, &ready, &kept) {
                log::warn!("{}", error.message);
            }
            let reviewed = path.clone();
            let done = ReviewDone::Taken {
                request,
                path,
                ready,
                kept: Box::new(kept),
            };
            let _ = events.send(Event::Review(Box::new(done)));
            push_correction(repositories, events, reviewed);
            let _ = events.send(Event::WorktreesChanged);
        }
    }
}

impl Registry {
    /// Takes note that the work of a worktree is ready, as `gypaete ready`
    /// says, and has it reviewed if it is to be.
    pub(super) fn mark_ready(
        &mut self,
        request: Request,
        directory: String,
        summary: String,
        session: Option<SessionId>,
        answers: Vec<PointAnswer>,
        card: Card,
    ) {
        let info = session
            .as_ref()
            .and_then(|id| self.sessions.get(id))
            .map(|session| &session.info);
        if info.is_some_and(SessionInfo::is_reviewer) {
            let why = "this session reviews the work of its worktree: it says what it found with \
                       `gypaete reviewed`, never that the work is ready";
            self.fail(request, ErrorCode::Invalid, why);
            return;
        }
        let reviewing = Reviewing {
            by_an_author: info.is_some_and(|info| {
                info.agent == Agent::Claude.name() && !info.worktree.is_empty()
            }),
            answers,
            now_unix_ms: now_ms(),
        };
        let unanswered = (session.as_ref())
            .map(|session| self.questions.open_of(session))
            .unwrap_or_default();
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let readied =
                    repositories.mark_ready(&directory, &summary, &card, session, &reviewing);
                let done = readied.is_ok();
                let readied = ReviewDone::Readied {
                    request,
                    summary,
                    unanswered,
                    readied: Box::new(readied),
                };
                let _ = events.send(Event::Review(Box::new(readied)));
                if done {
                    let _ = events.send(Event::WorktreesChanged);
                    push_correction(&repositories, &events, PathBuf::from(&directory));
                    // Its pictures are drawn as soon as it is ready, whether a
                    // window lists it or not (ADR 0059).
                    repositories.draw_when_ready(&directory);
                }
            });
        if let Err(error) = spawned {
            let why = format!("failed to start a thread for the request: {error}");
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    pub(super) fn take_review(&mut self, done: ReviewDone) {
        match done {
            ReviewDone::Readied {
                request,
                summary,
                unanswered,
                readied,
            } => match *readied {
                Ok(mut readied) => {
                    readied.comparison.unanswered = unanswered;
                    self.readied(request, &summary, readied);
                }
                Err(error) => self.reply(request, ServerReply::Error(error)),
            },
            ReviewDone::Taken {
                request,
                path,
                ready,
                kept,
            } => self.taken(request, path, &ready, *kept),
        }
    }

    fn readied(&mut self, request: Request, summary: &str, readied: Readied) {
        let Readied {
            comparison,
            path,
            head,
            kept,
            plan,
        } = readied;
        let mut told = Vec::new();
        let before = self.reviews.live.remove(&path);
        if let Some(before) = &before {
            told.extend(before.kept.author.clone());
            // Its reviewer has nothing more to read: another one begins, or
            // there is none.
            if let Some(reviewer) = &before.kept.review.session {
                let kept_as_is = kept
                    .as_ref()
                    .is_some_and(|kept| kept.review.session.as_ref() == Some(reviewer));
                if !kept_as_is {
                    told.push(reviewer.clone());
                    self.close(reviewer);
                }
            }
        }
        if let Some(kept) = kept {
            told.extend(kept.author.clone());
            let written = before.is_some_and(|before| before.written)
                && kept.review.step == ReviewStep::Returned;
            self.reviews.live.insert(
                path.clone(),
                Live {
                    ready: head,
                    kept,
                    written,
                    taking: false,
                    merge: None,
                    start: None,
                },
            );
        }
        self.reply(request, ServerReply::Comparison(comparison));
        if let Some(plan) = plan {
            told.extend(self.start_reviewer(&path, summary, &plan));
        }
        self.tell_reviews(told);
    }

    /// Starts the reviewer of a worktree, in a tab of its own there. Returns
    /// its session, once it is on its way.
    fn start_reviewer(&mut self, path: &PathBuf, summary: &str, plan: &Plan) -> Option<SessionId> {
        let live = self.reviews.live.get(path)?;
        let kept = &live.kept;
        let author = kept.author.clone();
        let put_together = (live.merge.as_ref())
            .map(|repository| self.merges.members_of(repository))
            .unwrap_or_default();
        let put_together: Vec<Combined<'_>> = put_together
            .iter()
            .map(|(branch, summary)| Combined { branch, summary })
            .collect();
        // Nobody but Gypaete asks anything of an agent that repairs.
        let asker = author.as_ref().filter(|_| live.merge.is_none());
        let said = asker
            .map(|author| self.asked.of(author))
            .unwrap_or_default();
        let questions: Vec<QuestionAsked> = asker
            .map(|author| {
                self.questions
                    .list()
                    .questions
                    .iter()
                    .filter(|question| question.session.as_ref() == Some(author))
                    .filter(|question| !question.queries.is_empty())
                    .map(asked_and_answered)
                    .collect()
            })
            .unwrap_or_default();
        let program = self.program.to_string_lossy().into_owned();
        let message = review::asked_to_review(&ToReview {
            program: &program,
            repository: &plan.repository,
            worktree: &plan.worktree,
            branch: &plan.branch,
            base_branch: &plan.base_branch,
            head: &plan.head,
            base: &plan.base,
            main_head: &plan.main_head,
            said: &said,
            questions: &questions,
            summary,
            commits: &plan.commits,
            rules: plan.rules.as_deref(),
            round: kept.review.round,
            since: &kept.since,
            earlier: &kept.earlier,
            resolution: (kept.resolution.as_ref()).map(|resolution| review::Resolution {
                reviewed: &resolution.reviewed,
                merges: &resolution.merges,
                files: &resolution.files,
                again: resolution.again,
            }),
            repair: live.merge.is_some().then_some(put_together.as_slice()),
            topic: self.autos.topic_of(&plan.repository, &plan.worktree),
        });
        // As large as the terminal of its author, which the user sees beside
        // it, and the same Claude Code.
        let by = author
            .as_ref()
            .and_then(|author| self.sessions.get(author))
            .map(|author| &author.info);
        let size = by.map_or(
            GridSize {
                cols: 100,
                rows: 30,
            },
            |author| author.size,
        );
        let claude = by
            .map(|author| author.program.clone())
            .filter(|program| !program.is_empty())
            .unwrap_or_else(|| Agent::Claude.name().to_owned());
        let args = review::reviewer_args(&program, &message);
        let started = self.launch_reader(path, &claude, review::TAB_NAME, args, size, Vec::new());
        match started {
            Ok(id) => {
                let live = self.reviews.live.get_mut(path)?;
                live.kept.review.session = Some(id.clone());
                self.keep_live(path);
                Some(id)
            }
            Err(why) => {
                self.void_review(path, &format!("its reviewer could not be started: {why}"));
                None
            }
        }
    }

    /// Starts a Claude Code that reads, and that its first request tells all
    /// it is to know, in the directory `path`. Its tab is called `name`, and
    /// it gets the environment of the daemon when `env` is empty.
    pub(super) fn launch_reader(
        &mut self,
        path: &Path,
        claude: &str,
        name: &str,
        args: Vec<String>,
        size: GridSize,
        env_of_user: Vec<(String, String)>,
    ) -> Result<SessionId, String> {
        let id = self.allocate_id()?;
        let (Some(socket), Some(agent_dir)) = (
            self.directory.host_socket(&id),
            self.directory.agent_dir(&id),
        ) else {
            return Err("it has nowhere to run".to_owned());
        };
        self.records.forget_terminal(&id);
        let mut env = self.session_env(&id);
        env.push((REVIEWER_VARIABLE.into(), OsString::from("1")));
        let agent = Agent::Claude;
        let starting = Starting {
            launch: Launch {
                config: HostConfig {
                    socket,
                    id: id.clone(),
                    name: name.to_owned(),
                    agent: String::new(),
                    asked: None,
                    repository: String::new(),
                    worktree: String::new(),
                    command: Command {
                        program: Some(claude.into()),
                        args: args.into_iter().map(OsString::from).collect(),
                        cwd: Some(path.to_owned()),
                        env,
                    },
                    size,
                    cell_pixels: (0, 0),
                    emulator: emulator(None),
                    build: String::new(),
                    terminal_file: self.records.terminal_file(&id),
                    conversation: None,
                },
                env: environ(env_of_user),
            },
            agent: Some(agent),
            agent_dir,
            worktree: None,
            topic: String::new(),
            conversation: None,
            setup: None,
            fresh: false,
            again: None,
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            // It runs where something is already.
            refresher: Refresher::default(),
            program: self.program.clone(),
        };
        let pending = crate::repositories::Pending {
            cwd: path.to_string_lossy().into_owned(),
            branch: None,
            topic: String::new(),
        };
        self.reviews.next_request += 1;
        let request = Request {
            client: NOBODY,
            id: self.reviews.next_request,
        };
        if self.launch(request, pending, starting) {
            Ok(id)
        } else {
            Err("its session could not be started".to_owned())
        }
    }

    /// The session of a reviewer could not be started, for this reason.
    pub(super) fn reviewer_failed(&mut self, id: &SessionId, why: &str) {
        let found = self.reviews.reviewed_by(id).map(|(path, _)| path.clone());
        if let Some(path) = found {
            self.void_review(&path, &format!("its reviewer could not be started: {why}"));
        }
    }

    /// Takes what a reviewer found, as `gypaete reviewed` says it.
    pub(super) fn reviewed(&mut self, request: Request, session: &SessionId, verdict: Verdict) {
        let can_go_back = |author: &Option<SessionId>, sessions: &BTreeMap<_, super::Session>| {
            author
                .as_ref()
                .and_then(|author| sessions.get(author))
                .is_some_and(|author: &super::Session| {
                    let info = &author.info;
                    info.exit.is_none()
                        && Agent::from_name(&info.agent).is_some_and(Agent::takes_messages)
                })
        };
        let Some((path, live)) = self
            .reviews
            .live
            .iter()
            .find(|(_, live)| live.kept.review.session.as_ref() == Some(session))
        else {
            let why = "this session reviews nothing: `gypaete reviewed` is for the reviewer that \
                       Gypaete starts when a worktree is ready";
            self.fail(request, ErrorCode::Invalid, why);
            return;
        };
        if live.kept.review.step != ReviewStep::Running || live.taking {
            let why = "what this review found was taken already: end your turn";
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        let path = path.clone();
        let author = live.kept.author.clone();
        let back = can_go_back(&author, &self.sessions);
        let Some(live) = self.reviews.live.get_mut(&path) else {
            return;
        };
        let mut kept = live.kept.clone();
        let (verdict, step) = reviews::settle(
            verdict,
            &live.kept.earlier,
            live.kept.review.round,
            back,
            kept.resolution.as_mut(),
        );
        kept.review.verdict = Some(verdict);
        kept.review.step = step;
        kept.review.since_unix_ms = now_ms();
        live.taking = true;
        let job = Job::Take {
            request,
            path,
            ready: live.ready.clone(),
            kept,
        };
        self.reviews.send(job);
    }

    fn taken(&mut self, request: Request, path: PathBuf, ready: &str, kept: Kept) {
        let Some(live) = self
            .reviews
            .live
            .get_mut(&path)
            .filter(|live| live.ready == ready)
        else {
            self.reply(
                request,
                ServerReply::Note(
                    "Taken, but its worktree was said to be ready again meanwhile: end your turn."
                        .to_owned(),
                ),
            );
            return;
        };
        live.taking = false;
        // What the user agreed to meanwhile holds.
        let agreed = live.kept.agreed.take();
        let once = std::mem::take(&mut live.kept.review.once_reviewed);
        live.kept = kept;
        live.kept.agreed = agreed;
        live.kept.review.once_reviewed = once;
        if live.merge.is_some() {
            self.keep_live(&path);
        }
        let Some(live) = self.reviews.live.get(&path) else {
            return;
        };
        let kept = &live.kept;
        let note = match &kept.review.step {
            ReviewStep::Void(why) => format!(
                "Not taken: {why}. A review must leave the worktree as it found it. End your turn."
            ),
            ReviewStep::Returned => "Taken. Its blocking points go to its author, who corrects \
                                     them or says why not, and you are not asked more: end your \
                                     turn now."
                .to_owned(),
            _ => "Taken. The user reads it before they merge: end your turn now.".to_owned(),
        };
        let mut told: Vec<SessionId> = kept.author.iter().cloned().collect();
        told.extend(kept.review.session.clone());
        if kept.review.step == ReviewStep::Returned
            && let Some(author) = &kept.author
        {
            let blocking = kept.to_give_back();
            let program = self.program.to_string_lossy();
            let (words, besides) = match &kept.resolution {
                Some(resolution) => {
                    review::told_of_resolution(&blocking, &resolution.base_branch, &program)
                }
                None => review::told_of_points(&blocking, kept.review.round, &program),
            };
            self.messages
                .post_with(author, Topic::Review, &words, &besides);
        }
        self.reply(request, ServerReply::Note(note));
        self.tell_reviews(told);
        self.merge_once_reviewed(&path);
    }

    /// The review of the worktree at `path` counts for nothing, for this
    /// reason.
    fn void_review(&mut self, path: &PathBuf, why: &str) {
        let Some(live) = self.reviews.live.get_mut(path) else {
            return;
        };
        if live.kept.review.step != ReviewStep::Running {
            return;
        }
        live.kept.review.step = ReviewStep::Void(why.to_owned());
        live.kept.review.since_unix_ms = now_ms();
        let told: Vec<SessionId> = live.kept.author.iter().cloned().collect();
        self.keep_live(path);
        self.tell_reviews(told);
        self.merge_once_reviewed(path);
    }

    /// Takes in what the agent of a session reports, for the reviews: what
    /// its user asked, a reviewer that ended without a verdict, an author
    /// that had its points and is done.
    pub(super) fn review_heard(&mut self, session: &SessionId, event: &AgentEvent) {
        let kind = event.kind;
        match kind {
            AgentEventKind::TurnStarted => self.keep_what_was_asked(session, &event.prompt),
            AgentEventKind::TurnEnded | AgentEventKind::Ended => {
                // It goes on once what it left in the background ends.
                let background = event.background_tasks > 0;
                let reviewing = self
                    .reviews
                    .reviewed_by(session)
                    .filter(|(_, live)| {
                        live.kept.review.step == ReviewStep::Running && !live.taking
                    })
                    .map(|(path, _)| path.clone());
                if let Some(path) =
                    reviewing.filter(|_| !background || kind == AgentEventKind::Ended)
                {
                    self.void_review(
                        &path,
                        "its reviewer ended its turn without saying what it found",
                    );
                }
                self.author_done(session);
            }
            _ => {}
        }
    }

    /// The author of a worktree whose points were written to it ended its
    /// turn without saying again that it is ready: the review is over, with
    /// what is left open.
    fn author_done(&mut self, session: &SessionId) {
        let found = self.reviews.live.iter_mut().find(|(_, live)| {
            live.kept.author.as_ref() == Some(session)
                && live.kept.review.step == ReviewStep::Returned
                && live.written
                && !live.taking
        });
        let Some((path, live)) = found else {
            return;
        };
        live.kept.review.step = ReviewStep::Over;
        live.kept.review.since_unix_ms = now_ms();
        let path = path.clone();
        self.keep_live(&path);
        self.tell_reviews(vec![session.clone()]);
    }

    /// Keeps where a review that is under way is: with what is ready, or
    /// with the merge it is of.
    fn keep_live(&mut self, path: &Path) {
        let Some(live) = self.reviews.live.get(path) else {
            return;
        };
        let kept = live.kept.clone();
        match live.merge.clone() {
            Some(repository) => self.repair_reviewed(&repository, kept),
            None => {
                let job = Job::Keep {
                    path: path.to_owned(),
                    ready: live.ready.clone(),
                    kept,
                };
                self.reviews.send(job);
            }
        }
    }

    // ---------------------------------------- What was repaired in a merge

    /// Has what an agent repaired in the folder of a merge read by a
    /// reviewer, with what it is to be told.
    pub(super) fn review_a_repair(&mut self, merge: &Merge, kept: Kept, plan: &Plan) {
        self.follow_a_repair(merge, kept);
        let told = self.start_reviewer(&merge.folder, "", plan);
        self.tell_reviews(told.into_iter().collect());
    }

    /// Follows the review of a repair, as it is kept with its merge.
    pub(super) fn follow_a_repair(&mut self, merge: &Merge, kept: Kept) {
        let live = Live {
            ready: merge.tested.clone(),
            // Its points may have been written by a daemon that stopped.
            written: kept.review.step == ReviewStep::Returned,
            kept,
            taking: false,
            merge: Some(merge.repository.clone()),
            start: None,
        };
        self.reviews.live.insert(merge.folder.clone(), live);
    }

    /// The agent that repairs says that it is done: until git was asked,
    /// what else happens there changes nothing of the review. `false` once
    /// it was refused.
    pub(super) fn hold_the_review(&mut self, folder: &Path, held: bool) {
        if let Some(live) = self.reviews.live.get_mut(folder) {
            live.taking = held;
        }
    }

    /// Nobody reads what was repaired in this folder any more: its reviewer
    /// goes.
    pub(super) fn leave_the_repair(&mut self, folder: &Path) {
        let live = self.reviews.live.remove(folder);
        if let Some(reviewer) = live.and_then(|live| live.kept.review.session) {
            self.close(&reviewer);
        }
    }

    /// The agent that repairs is gone while it had points to correct: they
    /// are for the user.
    pub(super) fn end_the_review_of(&mut self, folder: &Path) {
        if let Some(live) = self.reviews.live.get_mut(folder) {
            live.kept.review.step = ReviewStep::Over;
            live.kept.review.since_unix_ms = now_ms();
        }
        self.keep_live(folder);
    }

    /// Whether the reviewer of a repair is there, after the daemon started.
    pub(super) fn find_the_reviewer_of(&mut self, folder: &Path) {
        let reviewer = self.reviews.live.get(folder);
        let reviewer = reviewer.and_then(|live| live.kept.review.session.as_ref());
        let runs = reviewer
            .and_then(|id| self.sessions.get(id))
            .is_some_and(|session| session.info.exit.is_none());
        if !runs {
            let why = "its reviewer was stopped before it said what it found";
            self.void_review(&folder.to_owned(), why);
        }
    }

    /// Keeps what the user asked in a session of a worktree, but what
    /// Gypaete wrote there itself. A handover is the task: it is kept.
    fn keep_what_was_asked(&mut self, session: &SessionId, prompt: &str) {
        let typed = self.reviews.typed.remove(session);
        let Some(info) = self.sessions.get(session).map(|session| &session.info) else {
            return;
        };
        if prompt.is_empty() || info.worktree.is_empty() || info.is_reviewer() {
            return;
        }
        match typed {
            None => self.asked.keep(session, prompt, false),
            Some(Topic::Handover(_)) => self.asked.keep(session, prompt, true),
            Some(_) => {}
        }
    }

    /// Gypaete wrote this in the terminal of a session.
    pub(super) fn written_by_gypaete(&mut self, session: &SessionId, topic: Topic) {
        self.reviews.typed.insert(session.clone(), topic);
        if topic == Topic::Review
            && let Some(live) = self
                .reviews
                .live
                .values_mut()
                .find(|live| live.kept.author.as_ref() == Some(session))
        {
            live.written = true;
        }
    }

    /// A session is gone: stopped, or closed for good.
    pub(super) fn review_session_gone(&mut self, session: &SessionId, closed: bool) {
        let reviewing = self
            .reviews
            .reviewed_by(session)
            .filter(|(_, live)| live.kept.review.step == ReviewStep::Running && !live.taking)
            .map(|(path, _)| path.clone());
        if let Some(path) = reviewing {
            self.void_review(
                &path,
                "its reviewer was stopped before it said what it found",
            );
        }
        self.reviews.typed.remove(session);
        if closed {
            self.asked.forget(session);
            for live in self.reviews.live.values_mut() {
                if live.kept.review.session.as_ref() == Some(session) {
                    live.kept.review.session = None;
                }
            }
        }
    }

    /// The user agrees ahead to merge a worktree once its review is over, if
    /// it ends well (ADR 0064): for that very commit, while its reviewer
    /// reads it.
    pub(super) fn agree_ahead(
        &mut self,
        request: Request,
        repository: String,
        worktree: Candidate,
        start: StartSession,
    ) {
        // It goes through the check, which the repository must have.
        let known = self
            .repositories
            .load()
            .ok()
            .and_then(|known| (known.into_iter()).find(|known| known.name == repository));
        let checked = match &known {
            Some(known) => crate::combine::by_pull_request(known).and_then(|()| {
                let check = (self.repositories).file_of(&known.name, &known.path, CHECK_SCRIPT);
                crate::combine::has_check(&check)
            }),
            None => Err(ErrorReply {
                code: ErrorCode::NotFound,
                message: format!("there is no repository {repository}"),
            }),
        };
        if let Err(error) = checked {
            self.reply(request, ServerReply::Error(error));
            return;
        }
        let asked = self.questions.unanswered(&repository, &worktree.name);
        if let Some(question) = asked.first() {
            let why = format!(
                "{} asks you something, and has not had your answer ({}): it is not merged by \
                 itself before that",
                worktree.name, question.title
            );
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        let found = (self.reviews.live.iter_mut())
            .find(|(_, live)| !worktree.head.is_empty() && live.ready == worktree.head);
        let Some((path, live)) = found else {
            let why = format!(
                "{} is not being reviewed at this commit: merge it, or ask again",
                worktree.name
            );
            self.fail(request, ErrorCode::NotFound, why);
            return;
        };
        if live.kept.review.step != ReviewStep::Running || live.taking {
            let why = format!(
                "the review of {} is not being read any more: merge it, or ask again",
                worktree.name
            );
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        live.kept.review.once_reviewed = worktree.head;
        live.kept.agreed = Some(Agreed {
            repository,
            worktree: worktree.name,
        });
        live.start = Some(start);
        let job = Job::Keep {
            path: path.clone(),
            ready: live.ready.clone(),
            kept: live.kept.clone(),
        };
        self.reviews.send(job);
        self.reply(request, ServerReply::Ok);
    }

    /// The user takes back what they agreed to ahead. Nothing to take back
    /// is no error.
    pub(super) fn take_back_agreement(&mut self, request: Request, worktree: &Candidate) {
        let found = (self.reviews.live.iter_mut())
            .find(|(_, live)| live.ready == worktree.head && live.kept.agreed.is_some());
        if let Some((path, live)) = found {
            live.kept.agreed = None;
            live.kept.review.once_reviewed.clear();
            live.start = None;
            let job = Job::Keep {
                path: path.clone(),
                ready: live.ready.clone(),
                kept: live.kept.clone(),
            };
            self.reviews.send(job);
        }
        self.reply(request, ServerReply::Ok);
    }

    /// What becomes of the agreement to merge a worktree once reviewed, when
    /// its review is not read any more: it is merged if the review ended
    /// well, as a merge together of one is, the check included; the
    /// agreement is spent either way.
    fn merge_once_reviewed(&mut self, path: &PathBuf) {
        let Some(live) = self.reviews.live.get_mut(path) else {
            return;
        };
        if live.kept.agreed.is_none() || live.kept.review.step == ReviewStep::Running {
            return;
        }
        let goes = reviews::goes_once_reviewed(&live.kept.review, &live.ready);
        let agreed = live.kept.agreed.take();
        live.kept.review.once_reviewed.clear();
        let start = live.start.take().unwrap_or_default();
        let head = live.ready.clone();
        let job = Job::Keep {
            path: path.clone(),
            ready: live.ready.clone(),
            kept: live.kept.clone(),
        };
        self.reviews.send(job);
        let Some(agreed) = agreed.filter(|_| goes) else {
            return;
        };
        // Asked since they agreed: the merge is theirs to ask for again.
        let asked = (self.questions).unanswered(&agreed.repository, &agreed.worktree);
        if let Some(question) = asked.first() {
            log::info!(
                "{} of {} is not merged once reviewed: question {} is not answered",
                agreed.worktree,
                agreed.repository,
                question.id
            );
            return;
        }
        let close: Vec<SessionId> = (self.listed().into_iter())
            .filter(|session| {
                session.repository == agreed.repository && session.worktree == agreed.worktree
            })
            .map(|session| session.id)
            .collect();
        log::info!(
            "{} of {} is merged, as agreed once it was reviewed",
            agreed.worktree,
            agreed.repository
        );
        let request = self.merges.own_request();
        let merge = MergeTogether {
            worktrees: vec![Candidate {
                name: agreed.worktree,
                head,
            }],
            close,
            delete_branches: true,
            start,
            then: Vec::new(),
            unanswered: Vec::new(),
            seen: Vec::new(),
        };
        self.begin(request, &agreed.repository, merge);
    }

    /// How far the review of the worktree at `path`, which has the commit
    /// `head`, lets it go with a set that goes by itself (ADR 0058). The
    /// user agreed to the commit `agreed`, reviewed or not.
    pub(super) fn review_for_a_set(&self, path: &Path, head: &str, agreed: &str) -> ForASet {
        let Some(live) = self.reviews.live.get(path).filter(|_| head != agreed) else {
            return ForASet::Goes;
        };
        // It was just said to be ready, and its review is about to begin.
        if live.ready != head || live.taking {
            return ForASet::Waits;
        }
        let kept = &live.kept;
        let by = match kept.review.step {
            ReviewStep::Running => &kept.review.session,
            ReviewStep::Returned => &kept.author,
            // Nothing but what came from the main branch is new since what it
            // read, and the user agreed to that.
            ReviewStep::Over if kept.review.head != head => return ForASet::Goes,
            ReviewStep::Over | ReviewStep::Void(_) => {
                return kept.stops_the_set().map_or(ForASet::Goes, ForASet::Stops);
            }
        };
        let is_there = by.as_ref().is_some_and(|id| {
            let runs = |session: &super::Session| session.info.exit.is_none();
            self.sessions.get(id).is_some_and(runs)
                || self.starting.iter().any(|(_, starting, _)| starting == id)
        });
        if is_there {
            ForASet::Waits
        } else {
            ForASet::Stops("its review was not brought to its end".to_owned())
        }
    }

    /// How far the review of the worktree at `path`, which has the commit
    /// `head`, lets auto-mode merge it: only once it ended well (ADR 0070).
    pub(super) fn review_for_auto(&self, path: &Path, head: &str) -> ForASet {
        let nobody = || ForASet::Stops("its work was not reviewed".to_owned());
        let Some(live) = self.reviews.live.get(path) else {
            return nobody();
        };
        if live.ready != head || live.taking {
            return ForASet::Waits;
        }
        let kept = &live.kept;
        match &kept.review.step {
            ReviewStep::Over if kept.unread => ForASet::Stops(
                "its agent changed it after the last review, and nobody read that".to_owned(),
            ),
            ReviewStep::Over if reviews::ended_well(&kept.review) => ForASet::Goes,
            ReviewStep::Over => ForASet::Stops("its review leaves something to you".to_owned()),
            ReviewStep::Void(why) => ForASet::Stops(format!("its review does not count: {why}")),
            ReviewStep::Running | ReviewStep::Returned => {
                // Whoever has the next word may be gone.
                match self.review_for_a_set(path, head, "") {
                    ForASet::Goes => nobody(),
                    waits_or_stops => waits_or_stops,
                }
            }
        }
    }

    /// Has a repository's worktrees reviewed when they are ready, or not.
    pub(super) fn set_review(&mut self, request: Request, repository: String, on: bool) {
        self.work(request, super::requests::Work::Changes, move |all| {
            all.set_review(&repository, on).map(|()| ServerReply::Ok)
        });
    }

    /// Tells whoever follows these sessions what they now have to do with a
    /// review.
    fn tell_reviews(&mut self, mut sessions: Vec<SessionId>) {
        sessions.sort_unstable();
        sessions.dedup();
        for id in sessions {
            let review = self.reviews.of(&id);
            let Some(session) = self.sessions.get_mut(&id) else {
                continue;
            };
            if session.info.review == review {
                continue;
            }
            session.info.review = review;
            let (info, attached) = (session.info.clone(), session.attached());
            self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
        }
    }
}

/// A question that an author asked the user, and their answer, as its
/// reviewer reads them.
fn asked_and_answered(question: &Question) -> QuestionAsked {
    let mut asked = question.title.clone();
    if !question.context.is_empty() {
        asked.push_str("\n\n");
        asked.push_str(&question.context);
    }
    for query in &question.queries {
        asked.push_str("\n\n? ");
        asked.push_str(&query.text);
        for (index, choice) in query.choices.iter().enumerate() {
            let mark = if query.recommended == Some(index) {
                '*'
            } else {
                '-'
            };
            asked.push_str(&format!("\n{mark} {choice}"));
        }
    }
    let answer = match &question.step {
        QuestionStep::InTerminal(words) => words.clone(),
        _ => question
            .queries
            .iter()
            .zip(&question.answers)
            .filter(|(_, answer)| !answer.is_empty())
            .map(|(query, answer)| {
                let choice = answer
                    .choice
                    .and_then(|index| query.choices.get(index))
                    .map(String::as_str)
                    .unwrap_or("");
                match (choice, answer.note.trim()) {
                    (choice, "") => choice.to_owned(),
                    ("", note) => note.to_owned(),
                    (choice, note) => format!("{choice}: {note}"),
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    QuestionAsked { asked, answer }
}
