//! Auto-mode (ADR 0070): topics that the user ticked, started in batches that
//! should merge without a conflict, and merged once they are reviewed and
//! tested.
//!
//! What takes git is done on threads, by [`crate::auto::look`], and what comes
//! next is decided here, after each event. Where each topic is comes from its
//! session, its review and the listing of the worktrees, never from what was
//! last thought of it: it does not matter who merged it, closed it or went on
//! with it, nor which daemon saw it.

mod foresight;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use gypaete_agents::foresee::{self, ToForesee};
use gypaete_agents::{Agent, topic};
use gypaete_proto::{
    AgentEvent, AgentEventKind, Auto, AutoRequest, AutoState, AutoStep, BeginAuto, Candidate,
    Combination, CreateSession, ErrorCode, ErrorReply, ForeseenTopic, InWorktree, MOST_OF_A_BATCH,
    MergeTogether, ServerEvent, ServerReply, SessionId, StartSession, Status, WorktreeInfo,
};
use gypaete_term::GridSize;
use gypaete_topics::first_request;

use super::reviews::ForASet;
use super::updates::Listing;
use super::{Event, Registry, Request, now_ms, now_s};
use crate::auto::batch::{self, Forecast};
use crate::auto::look::{Checked, Planned, Ready, ToCheck, Why};
use crate::auto::{Kept, Known, Member, Run};
use crate::messages::Topic;
use crate::proposals::checked_choice;
use crate::repositories::Repositories;
use crate::together::{Carry, Step};

/// How much of a limit of the account is used, in percent, when no batch is
/// started before it starts again.
const CLOSE_TO_A_LIMIT: f64 = 90.;

/// How many times worktrees that are ready are put together in vain before
/// it is left to the user.
const TRIES: u32 = 3;

/// What is said of a topic whose agent was started and did nothing yet.
const STARTING: &str = "its agent is starting";

/// What an agent is told of what it foresaw.
const TAKEN: &str = "Taken: end your turn now.";

/// What a thread did for the auto-mode of a repository.
#[derive(Debug)]
pub(crate) enum AutoDone {
    /// Whether one can run there was looked at.
    Allowed {
        request: Request,
        begin: BeginAuto,
        allowed: Result<(), ErrorReply>,
    },
    Planned(Result<Planned, ErrorReply>),
    /// The same, for topics that the user starts.
    ToForesee {
        number: u64,
        planned: Result<Planned, ErrorReply>,
    },
    /// The worktrees that are ready were looked at: what keeps each, and
    /// which of the others go together.
    Checked(Result<(Checked, Combination), ErrorReply>),
    /// What was repaired up to this commit was looked at: what keeps it.
    Judged {
        tested: String,
        why: Result<Option<String>, ErrorReply>,
    },
    /// A limit that was waited for starts again.
    Wake,
}

/// The auto-modes of the repositories.
pub(super) struct Autos {
    kept: Kept,
    known: Known,
    /// What is known of each of them besides, by repository, which is not
    /// kept.
    now: HashMap<String, Now>,
    /// How many were begun by this daemon.
    begun: u64,
    /// The repositories where the merge under way goes no further: their
    /// auto-mode was stopped while it was being made.
    dropped: Dropped,
    /// What is foreseen for the topics that the user starts.
    foresights: foresight::Foresights,
}

/// The same is looked at by the thread that moves a main branch.
type Dropped = Arc<Mutex<HashSet<String>>>;

pub(super) fn is_in(dropped: &Dropped, repository: &str) -> bool {
    let dropped = dropped.lock().unwrap_or_else(PoisonError::into_inner);
    dropped.contains(repository)
}

#[derive(Default)]
struct Now {
    /// What tells it from the one before in the same repository.
    number: u64,
    /// What its sessions are started with. Not kept: a daemon that starts
    /// has its own environment only.
    start: StartSession,
    /// A thread works for it.
    busy: bool,
    /// What the next batch can be made of, while it is being foreseen.
    planned: Option<Planned>,
    /// The session that foresaw, which is closed once its turn ends.
    answered: Option<SessionId>,
    /// The last listing of the repository, and its number: one that was
    /// begun before `fresh_from` tells nothing.
    listed: Vec<WorktreeInfo>,
    ticket: u64,
    fresh_from: u64,
    /// The sessions that were asked something, and were not seen at work
    /// since: their status comes after what their agent reports.
    to_begin: HashSet<SessionId>,
    /// The request that puts worktrees together.
    putting: Option<Request>,
    tries: u32,
    /// How many topics were merged when it was last found that none can
    /// start.
    none_since: Option<usize>,
    /// The repair that was looked at, and why it is for the user.
    judged: Option<(String, String)>,
    /// When the thread that waits for a limit ends.
    wakes_at: i64,
}

impl Autos {
    /// Those that ran when the last daemon stopped.
    pub(super) fn open(directory: &Path) -> Self {
        let (kept, known) = Kept::open(directory);
        Self {
            kept,
            known,
            now: HashMap::new(),
            begun: 0,
            dropped: Dropped::default(),
            foresights: foresight::Foresights::default(),
        }
    }

    /// Says of the main working tree of each repository what there is to say
    /// of its auto-mode.
    pub(super) fn describe(&self, worktrees: &mut [WorktreeInfo]) {
        for worktree in worktrees {
            if worktree.name.is_empty() && worktree.together.is_none() {
                let foresight = self.foresights.get(&worktree.repository);
                worktree.auto = Some(Auto {
                    foresight: foresight.map(foresight::Known::described),
                    ..self.known.described(&worktree.repository)
                });
            }
        }
    }

    /// Whether the merge under way in a repository goes no further.
    pub(super) fn drops(&self, repository: &str) -> bool {
        is_in(&self.dropped, repository)
    }

    pub(super) fn dropped(&self) -> Dropped {
        Arc::clone(&self.dropped)
    }

    fn change_dropped(&self) -> MutexGuard<'_, HashSet<String>> {
        self.dropped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The repositories where one runs.
    fn live(&self) -> Vec<String> {
        let runs = self.known.runs.iter().filter(|run| !run.is_over());
        runs.map(|run| run.repository.clone()).collect()
    }

    /// The topic that a worktree is for, when auto-mode started it.
    pub(super) fn topic_of(&self, repository: &str, worktree: &str) -> Option<&str> {
        let run = self.known.of(repository).filter(|run| !run.is_over())?;
        let member = run.left().find(|member| member.worktree == worktree)?;
        Some(&member.topic)
    }

    /// The run that is waiting for what the session `id` foresees.
    fn foreseen_by(&self, id: &SessionId) -> Option<String> {
        let mut runs = self.known.runs.iter();
        let run = runs.find(|run| !run.is_over() && run.foresees.as_ref() == Some(id))?;
        Some(run.repository.clone())
    }

    fn now(&mut self, repository: &str) -> &mut Now {
        self.now.entry(repository.to_owned()).or_default()
    }
}

/// Ends a run, for this reason.
fn end(run: &mut Run, why: impl Into<String>) {
    run.step = AutoStep::Over;
    run.words = why.into();
    run.until = 0;
}

fn topics_in_words(count: usize) -> String {
    match count {
        1 => "1 topic".to_owned(),
        count => format!("{count} topics"),
    }
}

/// What was said of each of these topics, or what the agent that said it is to
/// say again.
fn forecasts(asked: &[Ready], said: &[ForeseenTopic]) -> Result<Vec<Forecast>, String> {
    let of = |name: &str| said.iter().find(|topic| topic.name == name);
    let missing: Vec<&str> = (asked.iter())
        .map(|topic| topic.name.as_str())
        .filter(|name| of(name).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "nothing was taken: say it again with a line for each topic. Missing: {}",
            missing.join(", ")
        ));
    }
    let forecast = |topic: &Ready| Forecast {
        name: topic.name.clone(),
        files: of(&topic.name).and_then(|topic| topic.files.clone()),
    };
    Ok(asked.iter().map(forecast).collect())
}

/// What a run came to.
fn came_to(run: &Run) -> String {
    let left = run.left().count();
    let merged = run.members.len() - left;
    let mut words = format!("{} merged", topics_in_words(merged));
    if left > 0 {
        words.push_str(&format!(", {left} left to you"));
    }
    words
}

impl Registry {
    // ----------------------------------------------------------- Requests

    pub(super) fn auto(&mut self, request: Request, repository: String, asked: AutoRequest) {
        let known = self.repositories.load().unwrap_or_default();
        if !known.iter().any(|known| known.name == repository) {
            let why = format!("there is no repository {repository}");
            self.fail(request, ErrorCode::NotFound, why);
            return;
        }
        match asked {
            AutoRequest::Begin(begin) => self.ask_to_begin(request, repository, begin),
            AutoRequest::Stop { now } => {
                self.stop_auto(&repository, now);
                self.reply(request, ServerReply::Ok);
            }
            AutoRequest::SetMost(most) if (1..=MOST_OF_A_BATCH).contains(&most) => {
                self.autos.known.most.insert(repository, most);
                self.tell_autos();
                self.reply(request, ServerReply::Ok);
            }
            AutoRequest::SetMost(_) => {
                let why = format!("a batch has from 1 to {MOST_OF_A_BATCH} topics");
                self.fail(request, ErrorCode::Invalid, why);
            }
            AutoRequest::Dismiss => {
                let is_read = |run: &Run| run.repository == repository && run.is_over();
                self.autos.known.runs.retain(|run| !is_read(run));
                self.tell_autos();
                self.reply(request, ServerReply::Ok);
            }
            AutoRequest::Foresee(asked) => self.foresee_for_the_user(request, &repository, asked),
            AutoRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", *crate::SOFTWARE),
            ),
        }
    }

    fn ask_to_begin(&mut self, request: Request, repository: String, begin: BeginAuto) {
        if self.quitting.is_some() {
            let why = "the daemon was asked to stop every session and to stop";
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        if begin.topics.is_empty() {
            self.fail(request, ErrorCode::Invalid, "no topic was chosen");
            return;
        }
        if let Err(error) = checked_choice(&begin.choice) {
            self.reply(request, ServerReply::Error(error));
            return;
        }
        let of = repository.clone();
        let begun = self.aside_for_auto(&repository, None, move |all| AutoDone::Allowed {
            request,
            begin,
            allowed: all.can_run_auto(&of),
        });
        if let Err(why) = begun {
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    fn begin_auto(&mut self, request: Request, repository: &str, begin: BeginAuto) {
        let known = self.autos.known.of(repository);
        if known.is_some_and(|run| !run.is_over()) {
            let why = format!("auto-mode runs in {repository} already");
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        let runs = &mut self.autos.known.runs;
        runs.retain(|run| run.repository != repository);
        let mut topics: Vec<String> = Vec::new();
        for topic in begin.topics {
            if !topics.contains(&topic) {
                topics.push(topic);
            }
        }
        runs.push(Run {
            repository: repository.to_owned(),
            topics,
            choice: begin.choice,
            keep_going: begin.keep_going,
            step: AutoStep::Foreseeing,
            ..Run::default()
        });
        self.autos.begun += 1;
        let now = Now {
            number: self.autos.begun,
            start: begin.start,
            ..Now::default()
        };
        self.autos.now.insert(repository.to_owned(), now);
        self.list_for_auto(repository);
        self.tell_autos();
        self.reply(request, ServerReply::Ok);
    }

    fn stop_auto(&mut self, repository: &str, at_once: bool) {
        let Some(run) = self.autos.known.of_mut(repository) else {
            return;
        };
        if run.is_over() {
            return;
        }
        run.stopping = true;
        let between = matches!(run.step, AutoStep::Foreseeing | AutoStep::Limited);
        let waits = run.members.iter().any(|member| !member.is_merged());
        if !at_once && between && waits {
            // What was begun is brought to its end.
            run.step = AutoStep::Working;
            run.until = 0;
        }
        let foresees = run.foresees.take();
        let merges = run.step == AutoStep::Merging;
        if at_once || (between && !waits) {
            let words = format!("you stopped it: {}", came_to(run));
            end(run, words);
        }
        if let Some(id) = foresees {
            self.close(&id);
        }
        self.autos.now(repository).planned = None;
        // What is being merged for it goes with it, as soon as nothing is
        // being done there. A main branch that already moves is not held back.
        let is_putting = self.autos.now(repository).putting.is_some();
        if at_once && merges && (is_putting || self.is_of_auto(repository)) {
            self.autos.change_dropped().insert(repository.to_owned());
        }
        self.tell_autos();
    }

    /// Gives up the merges whose auto-mode was stopped, once nothing is being
    /// done for them.
    fn drop_merges(&mut self) {
        let dropped: Vec<String> = self.autos.change_dropped().iter().cloned().collect();
        for repository in dropped {
            if let Some((merge, is_busy)) = self.merges.under_way_in(&repository) {
                let of_it = [&merge.tests, &merge.agent];
                let mut starting = self.starting.iter();
                let starts = starting.any(|(_, id, _)| of_it.contains(&&Some(id.clone())));
                if is_busy || starts {
                    continue;
                }
                let request = self.merges.own_request();
                self.give_up(request, &repository);
            } else if self.merges.has(&repository) {
                continue;
            }
            self.autos.change_dropped().remove(&repository);
        }
    }

    /// Takes what the agent of a session foresees of the topics it was asked
    /// about, as `gypaete foreseen` says it.
    pub(super) fn foreseen(
        &mut self,
        request: Request,
        session: &SessionId,
        topics: Vec<ForeseenTopic>,
    ) {
        let Some(topics) = self.foreseen_for_the_user(request, session, topics) else {
            return;
        };
        let repository = self.autos.foreseen_by(session);
        let planned = repository.as_ref().and_then(|repository| {
            let planned = self.autos.now.get(repository)?.planned.clone()?;
            Some((repository.clone(), planned))
        });
        let Some((repository, planned)) = planned else {
            let why = "nothing is to be foreseen in this session: `gypaete foreseen` is for the \
                       agent that Gypaete starts before topics are";
            self.fail(request, ErrorCode::Invalid, why);
            return;
        };
        let forecasts = match forecasts(&planned.ready, &topics) {
            Ok(forecasts) => forecasts,
            Err(why) => {
                self.fail(request, ErrorCode::Invalid, why);
                return;
            }
        };
        let most = self.autos.known.most_of(&repository) as usize;
        let mut batch = batch::next(&forecasts, &planned.taken, most);
        // Work under way takes what each of them needs: one goes all the
        // same, and its agent resolves what conflicts.
        batch.extend(
            (forecasts.first().filter(|_| batch.is_empty())).map(|topic| topic.name.clone()),
        );
        let now = self.autos.now(&repository);
        now.planned = None;
        now.answered = Some(session.clone());
        self.reply(request, ServerReply::Note(TAKEN.to_owned()));
        if let Some(mut run) = self.autos.known.of(&repository).cloned() {
            run.foresees = None;
            self.start_batch(&mut run, &planned, &batch);
            self.put_run(run);
        }
    }

    // ------------------------------------------------------------- Events

    /// Takes in what the agent of a session reports.
    pub(super) fn auto_heard(&mut self, session: &SessionId, event: &AgentEvent) {
        match event.kind {
            AgentEventKind::TurnEnded | AgentEventKind::Ended => {
                for now in self.autos.now.values_mut() {
                    now.to_begin.remove(session);
                }
                // What it did in its turn is in the listing that follows.
                let next = self.next_ticket.load(Ordering::Relaxed);
                let of = self.sessions.get(session);
                let of = of.map(|session| session.info.repository.clone());
                if let Some(now) = of.and_then(|of| self.autos.now.get_mut(&of)) {
                    now.fresh_from = next;
                }
                if event.background_tasks > 0 && event.kind == AgentEventKind::TurnEnded {
                    return;
                }
                let answered = (self.autos.now.values_mut())
                    .find(|now| now.answered.as_ref() == Some(session))
                    .and_then(|now| now.answered.take());
                if let Some(id) = answered {
                    self.close(&id);
                }
                let why = "the agent that says what each topic would change ended its turn without \
                           saying it";
                self.could_not_foresee(session, why);
                self.foresight_turn_ended(session);
            }
            _ => {}
        }
    }

    /// A session could not be started, for this reason.
    pub(super) fn auto_session_failed(&mut self, id: &SessionId, why: &str) {
        let what = "the agent that says what each topic would change could not be started";
        self.could_not_foresee(id, &format!("{what}: {why}"));
        self.foresight_failed(
            id,
            &format!("the agent that looks at it did not start: {why}"),
        );
        for run in &mut self.autos.known.runs {
            let mut members = run.members.iter_mut();
            if let Some(member) = members.find(|member| member.session.as_ref() == Some(id)) {
                member.session = None;
                member.state = AutoState::LeftOut;
                member.words = format!("its agent could not be started: {why}");
                self.tell_autos();
                return;
            }
        }
    }

    fn could_not_foresee(&mut self, session: &SessionId, why: &str) {
        let Some(repository) = self.autos.foreseen_by(session) else {
            return;
        };
        if let Some(run) = self.autos.known.of_mut(&repository) {
            // It stays, for the user to read what it said.
            run.foresees = None;
            end(run, why);
        }
        self.autos.now(&repository).planned = None;
        self.tell_autos();
    }

    /// Takes note of a listing of a repository where one runs. `gone` is a
    /// worktree that was asked to be merged.
    pub(super) fn listed_for_auto(
        &mut self,
        repository: &str,
        ticket: u64,
        listed: &[WorktreeInfo],
        merged: Option<&str>,
    ) {
        let is_live = self.autos.known.of(repository);
        if !is_live.is_some_and(|run| !run.is_over()) {
            return;
        }
        let now = self.autos.now(repository);
        if ticket >= now.ticket {
            now.ticket = ticket;
            listed.clone_into(&mut now.listed);
        }
        let gone = |name: &&str| listed.iter().all(|worktree| worktree.name != **name);
        if let Some(name) = merged.filter(gone) {
            self.merged_for_auto(repository, &[name.to_owned()]);
        }
    }

    /// The repository is not known any more.
    pub(super) fn forget_auto(&mut self, repository: &str) {
        self.forget_foresight(repository);
        let runs = &mut self.autos.known.runs;
        let was = runs.len();
        runs.retain(|run| run.repository != repository);
        if runs.len() != was {
            self.autos.now.remove(repository);
            self.tell_autos();
        }
    }

    /// These worktrees were merged, whoever asked for it.
    pub(super) fn merged_for_auto(&mut self, repository: &str, names: &[String]) {
        let Some(run) = self.autos.known.of_mut(repository) else {
            return;
        };
        if run.is_over() {
            return;
        }
        let members = run.members.iter_mut();
        for member in members.filter(|member| names.contains(&member.worktree)) {
            member.state = AutoState::Merged;
            member.words.clear();
        }
        run.repaired = false;
        self.autos.now(repository).tries = 0;
        self.tell_autos();
    }

    /// What is listed until now tells nothing more of a repository: a listing
    /// follows.
    pub(super) fn listed_next_for_auto(&mut self, repository: &str) {
        let next = self.next_ticket.load(Ordering::Relaxed);
        if let Some(now) = self.autos.now.get_mut(repository) {
            now.fresh_from = next;
        }
    }

    /// Worktrees were put together, or could not be, for this reason. Returns
    /// whether it was for an auto-mode.
    pub(super) fn put_together_for_auto(
        &mut self,
        repository: &str,
        request: Request,
        why: Option<&str>,
    ) -> bool {
        let now = self.autos.now.get_mut(repository);
        let Some(now) = now.filter(|now| now.putting == Some(request)) else {
            return false;
        };
        now.putting = None;
        if let (Some(why), Some(run)) = (why, self.autos.known.of_mut(repository)) {
            let words = format!("they could not be put together: {why}");
            end(run, words);
            self.tell_autos();
        }
        true
    }

    /// The user gave a merge up.
    pub(super) fn merge_given_up(&mut self, repository: &str) {
        let Some(run) = self.autos.known.of_mut(repository) else {
            return;
        };
        if run.step == AutoStep::Merging {
            let words = format!("you gave its merge up: {}", came_to(run));
            end(run, words);
            self.tell_autos();
        }
    }

    pub(super) fn take_auto(&mut self, repository: &str, run: Option<u64>, done: AutoDone) {
        if let AutoDone::Allowed {
            request,
            begin,
            allowed,
        } = done
        {
            match allowed {
                Ok(()) => self.begin_auto(request, repository, begin),
                Err(error) => self.reply(request, ServerReply::Error(error)),
            }
            return;
        }
        if matches!(done, AutoDone::Wake) {
            self.autos.now(repository).wakes_at = 0;
            return;
        }
        if let AutoDone::ToForesee { number, planned } = done {
            self.take_to_foresee(repository, number, planned);
            return;
        }
        // What was done for one that was stopped tells nothing of the next.
        let now = self.autos.now(repository);
        if run != Some(now.number) {
            return;
        }
        now.busy = false;
        let known = self.autos.known.of(repository).cloned();
        let Some(mut run) = known.filter(|run| !run.is_over()) else {
            return;
        };
        match done {
            AutoDone::Planned(planned) if run.step == AutoStep::Foreseeing => match planned {
                Ok(planned) => self.take_planned(&mut run, planned),
                Err(error) => end(&mut run, error.message),
            },
            AutoDone::Checked(checked) if run.step != AutoStep::Foreseeing => match checked {
                Ok((checked, combination)) => self.take_ready(&mut run, checked, &combination),
                Err(error) => end(&mut run, error.message),
            },
            AutoDone::Judged { tested, why } => {
                let is_held = self.holds_the_repair(repository);
                let why = match why {
                    // It is looked at again once nothing holds it.
                    Ok(None) if is_held.is_some() => None,
                    Ok(None) => {
                        let request = self.merges.own_request();
                        self.agree(request, repository, &tested);
                        None
                    }
                    Ok(Some(why)) => Some(why),
                    Err(error) => Some(error.message),
                };
                if let Some(why) = why {
                    self.autos.now(repository).judged = Some((tested, why));
                }
            }
            _ => {}
        }
        self.put_run(run);
    }

    /// Does something for an auto-mode on a thread, which reports with an
    /// event.
    fn aside_for_auto(
        &self,
        repository: &str,
        run: Option<u64>,
        job: impl FnOnce(&Repositories) -> AutoDone + Send + 'static,
    ) -> Result<(), String> {
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        let repository = repository.to_owned();
        thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let done = Box::new(job(&repositories));
                let _ = events.send(Event::Auto {
                    repository,
                    run,
                    done,
                });
            })
            .map(drop)
            .map_err(|error| format!("failed to start a thread for auto-mode: {error}"))
    }

    /// The same for one that runs, which ends when there is no thread for it.
    fn go_on_aside(
        &mut self,
        run: &mut Run,
        job: impl FnOnce(&Repositories) -> AutoDone + Send + 'static,
    ) {
        let number = self.autos.now(&run.repository).number;
        match self.aside_for_auto(&run.repository, Some(number), job) {
            Ok(()) => self.autos.now(&run.repository).busy = true,
            Err(why) => end(run, why),
        }
    }

    fn list_for_auto(&mut self, repository: &str) {
        let next = self.next_ticket.load(Ordering::Relaxed);
        self.autos.now(repository).fresh_from = next;
        self.list_to_update(repository.to_owned(), Listing::Changed);
    }

    /// Something changed in the worktrees: those where one runs are listed
    /// again, but for those that are `listed` already.
    pub(super) fn worktrees_changed_for_auto(&mut self, listed: &[String]) {
        let next = self.next_ticket.load(Ordering::Relaxed);
        for repository in self.autos.live() {
            self.autos.now(&repository).fresh_from = next;
            if !listed.contains(&repository) {
                self.list_for_auto(&repository);
            }
        }
    }

    /// Has them kept as they are, and told to the clients.
    fn tell_autos(&mut self) {
        self.autos.kept.write(&self.autos.known);
        self.announce(&ServerEvent::WorktreesChanged, Vec::new());
    }

    /// Puts a run in the place of what it was.
    fn put_run(&mut self, run: Run) {
        if let Some(known) = self.autos.known.of_mut(&run.repository)
            && *known != run
        {
            *known = run;
            self.tell_autos();
        }
    }

    // -------------------------------------------------------- What is next

    /// Goes as far as it can with each auto-mode, after something happened.
    pub(super) fn go_on_with_autos(&mut self) {
        if self.quitting.is_some() {
            return;
        }
        self.drop_merges();
        self.look_at_foresights();
        for repository in self.autos.live() {
            let Some(mut run) = self.autos.known.of(&repository).cloned() else {
                continue;
            };
            self.place_members(&mut run);
            if !self.autos.now(&repository).busy {
                match run.step {
                    AutoStep::Foreseeing => self.foresee(&mut run),
                    AutoStep::Limited => self.wait_for_the_limit(&mut run),
                    AutoStep::Working | AutoStep::Merging => self.go_on_with_a_batch(&mut run),
                    AutoStep::Over | AutoStep::Unknown => {}
                }
            }
            self.put_run(run);
        }
    }

    /// Says of each topic that was started where it is.
    fn place_members(&mut self, run: &mut Run) {
        // Those whose session is there now have a worktree.
        let mut entered = false;
        for member in &mut run.members {
            let session = member.session.as_ref();
            let session = session.and_then(|id| self.sessions.get(id));
            if let Some(session) = session.filter(|_| member.worktree.is_empty()) {
                member.worktree.clone_from(&session.info.worktree);
                entered = true;
            }
        }
        let never = self.autos.now(&run.repository).ticket == 0
            && self.autos.now(&run.repository).fresh_from == 0;
        if entered || never {
            self.list_for_auto(&run.repository);
        }
        // One that is gone begins nothing.
        let (sessions, starting) = (&self.sessions, &self.starting);
        let is_at_rest = |id: &SessionId| match sessions.get(id).map(|session| &session.info) {
            Some(info) => {
                info.exit.is_none() && !matches!(info.status, Status::Working | Status::Waiting)
            }
            None => starting.iter().any(|(_, starting, _)| starting == id),
        };
        let now = self.autos.now.entry(run.repository.clone()).or_default();
        now.to_begin.retain(is_at_rest);
        if now.ticket < now.fresh_from {
            return;
        }
        let Some(now) = self.autos.now.get(&run.repository) else {
            return;
        };
        for member in &mut run.members {
            if !member.is_merged() {
                let (state, words) = self.place_of(&run.repository, member, now);
                member.state = state;
                member.words = words;
            }
        }
        // One whose agent has not begun when another of its batch went as far
        // as it can is most often asked something in its terminal: it holds
        // no other.
        let went_on = |member: &&Member| member.state != AutoState::Working;
        let last = run.members.iter().filter(went_on);
        let last = last.map(|member| member.batch).max().unwrap_or(0);
        let last = if run.step == AutoStep::Merging {
            run.batch
        } else {
            last
        };
        for member in &mut run.members {
            if member.state == AutoState::Working
                && member.words == STARTING
                && member.batch <= last
            {
                member.state = AutoState::NeedsYou;
                "its agent has not begun: look at its terminal".clone_into(&mut member.words);
            }
        }
    }

    /// Whether a program that is no agent runs in a worktree: it may hold
    /// what the user has not saved.
    fn has_a_program(&self, repository: &str, worktree: &str) -> bool {
        self.sessions.values().any(|session| {
            let info = &session.info;
            info.repository == repository
                && info.worktree == worktree
                && info.exit.is_none()
                && info.agent.is_empty()
        })
    }

    fn place_of(&self, repository: &str, member: &Member, now: &Now) -> (AutoState, String) {
        let say = |state, words: &str| (state, words.to_owned());
        let Some(id) = &member.session else {
            return (AutoState::LeftOut, member.words.clone());
        };
        if self.starting.iter().any(|(_, starting, _)| starting == id) {
            return say(AutoState::Working, STARTING);
        }
        if member.worktree.is_empty() {
            return say(AutoState::LeftOut, "its agent could not be started");
        }
        let mut listed = now.listed.iter();
        let worktree = listed.find(|known| known.name == member.worktree && !known.missing);
        let Some(worktree) = worktree else {
            return say(AutoState::LeftOut, "its worktree is gone");
        };
        let readiness = worktree.readiness.as_ref();
        if readiness.is_some_and(gypaete_proto::Readiness::is_merged) {
            return say(AutoState::Merged, "");
        }
        // Whoever works there: its agent, or one the user opened beside.
        let statuses = || {
            let there = self.sessions.values().map(|session| &session.info);
            there
                .filter(|info| info.repository == repository && info.worktree == member.worktree)
                .filter(|info| info.exit.is_none() && !info.is_reviewer())
                .map(|info| info.status)
        };
        if statuses().any(|status| status == Status::Waiting) {
            return say(AutoState::NeedsYou, "its agent waits for you");
        }
        let own = self.sessions.get(id).map(|session| &session.info);
        if own.is_some_and(|info| info.exit.is_none() && info.status == Status::None) {
            return say(AutoState::Working, STARTING);
        }
        if now.to_begin.contains(id) || statuses().any(|status| status == Status::Working) {
            return say(AutoState::Working, "");
        }
        let asked = self.questions.that_stops(repository, &member.worktree, &[]);
        if let Some(question) = asked {
            return if self.is_being_given(question) {
                say(AutoState::Working, "")
            } else {
                let words = format!("it asks you: {}", question.title);
                (AutoState::NeedsYou, words)
            };
        }
        if self.updates.waits_for(repository, &member.worktree) {
            return say(AutoState::Working, "it takes in what was merged");
        }
        if let Some(readiness) = readiness {
            if !readiness.is_ready() {
                let why = "it conflicts with what was merged, and its agent did not resolve it";
                return say(AutoState::LeftOut, why);
            }
            let path = Path::new(&worktree.path);
            return match self.review_for_auto(path, &worktree.head) {
                ForASet::Waits => say(AutoState::Working, "it is being reviewed"),
                ForASet::Stops(why) => (AutoState::LeftOut, why),
                ForASet::Goes => match &member.held {
                    Some((head, why)) if *head == worktree.head => {
                        (AutoState::LeftOut, why.clone())
                    }
                    _ if self.has_a_program(repository, &member.worktree) => say(
                        AutoState::NeedsYou,
                        "a program of yours runs in it, and would be closed: end it first",
                    ),
                    _ => say(AutoState::Ready, ""),
                },
            };
        }
        match self.sessions.get(id).map(|session| &session.info) {
            Some(info) if info.exit.is_none() => say(
                AutoState::NeedsYou,
                "its agent stopped without saying that the work is ready",
            ),
            _ if self.records.get(id).is_some() => say(AutoState::NeedsYou, "its agent is stopped"),
            _ => say(
                AutoState::LeftOut,
                "its agent was closed before the work was ready",
            ),
        }
    }

    // --------------------------------------------------------- A new batch

    /// When the limit of the account that is nearly used up starts again.
    fn limited_until(&self, agent: &str) -> Option<i64> {
        let usages = self.usages.list();
        let usage = usages.iter().find(|usage| usage.agent == agent)?;
        let close = usage
            .limits
            .iter()
            .filter(|limit| limit.used_percent >= CLOSE_TO_A_LIMIT && limit.resets_at > now_s());
        close.map(|limit| limit.resets_at).max()
    }

    fn wait_for_the_limit(&mut self, run: &mut Run) {
        let left = run.until.saturating_sub(now_s());
        if left <= 0 {
            run.step = AutoStep::Foreseeing;
            run.words.clear();
            run.until = 0;
            self.foresee(run);
            return;
        }
        let now = self.autos.now(&run.repository);
        if now.wakes_at == run.until {
            return;
        }
        now.wakes_at = run.until;
        let events = self.events.clone();
        let repository = run.repository.clone();
        let waits = Duration::from_secs(left.unsigned_abs());
        // It waits once for a moment that is known, and looks at nothing.
        let spawned = thread::Builder::new()
            .name("gypaete-limit".to_owned())
            .spawn(move || {
                thread::sleep(waits);
                let done = Box::new(AutoDone::Wake);
                let _ = events.send(Event::Auto {
                    repository,
                    run: None,
                    done,
                });
            });
        if let Err(error) = spawned {
            log::warn!("nothing waits for the limit of the account: {error}");
        }
    }

    /// Looks for what the next batch is made of.
    fn foresee(&mut self, run: &mut Run) {
        let is_planned = self.autos.now(&run.repository).planned.is_some();
        if let Some(id) = run.foresees.clone() {
            let is_there = self.sessions.contains_key(&id)
                || self.starting.iter().any(|(_, starting, _)| *starting == id);
            match (is_planned, is_there) {
                (true, true) => return,
                (true, false) => {
                    run.foresees = None;
                    self.autos.now(&run.repository).planned = None;
                    end(
                        run,
                        "the agent that says what each topic would change was stopped",
                    );
                    return;
                }
                // Of a daemon that stopped: it is asked again.
                (false, _) => {
                    run.foresees = None;
                    self.close(&id);
                }
            }
        }
        if let Some(until) = self.limited_until(&run.choice.agent) {
            run.step = AutoStep::Limited;
            run.until = until;
            run.words = "a limit of the subscription is nearly used up".to_owned();
            self.wait_for_the_limit(run);
            return;
        }
        let busy = self.busy_worktrees(&run.repository);
        let (repository, topics) = (run.repository.clone(), run.topics.clone());
        self.go_on_aside(run, move |all| {
            AutoDone::Planned(all.plan_batch(&repository, &topics, &busy))
        });
    }

    /// The worktrees of a repository that have an agent.
    fn busy_worktrees(&self, repository: &str) -> Vec<String> {
        (self.sessions.values())
            .map(|session| &session.info)
            .filter(|info| info.repository == repository && info.exit.is_none())
            .filter(|info| !info.agent.is_empty() && !info.is_reviewer())
            .map(|info| info.worktree.clone())
            .collect()
    }

    fn take_planned(&mut self, run: &mut Run, planned: Planned) {
        // The others are done, or are no topic any more.
        run.topics.retain(|name| {
            planned.ready.iter().any(|topic| topic.name == *name)
                || planned.later.iter().any(|(later, _)| later == name)
        });
        let Planned { ready, later, .. } = &planned;
        match &ready[..] {
            [] => {
                let words = match &later[..] {
                    [] => came_to(run),
                    [(name, why), others @ ..] => {
                        let more = match others.len() {
                            0 => String::new(),
                            count => format!(", and {count} more"),
                        };
                        format!(
                            "{}; nothing else can start: {name}, {why}{more}",
                            came_to(run)
                        )
                    }
                };
                if run.left().any(|member| member.state == AutoState::NeedsYou) {
                    // What waits for the user can still be merged, and let
                    // others start.
                    let merged = run.members.len() - run.left().count();
                    self.autos.now(&run.repository).none_since = Some(merged);
                    run.step = AutoStep::Working;
                    run.words.clear();
                } else {
                    end(run, words);
                }
            }
            [one] => {
                let batch = [one.name.clone()];
                self.start_batch(run, &planned, &batch);
            }
            _ => self.ask_what_changes(run, planned),
        }
    }

    /// Starts the agent that says which files each topic would change.
    fn launch_foreseer(
        &mut self,
        planned: &Planned,
        env: Vec<(String, String)>,
    ) -> Result<SessionId, String> {
        let program = self.program.to_string_lossy().into_owned();
        let topics: Vec<ToForesee<'_>> = (planned.ready.iter())
            .map(|topic| ToForesee {
                name: &topic.name,
                title: &topic.title,
                branch: if topic.has_begun { &topic.branch } else { "" },
            })
            .collect();
        let message = foresee::asked(&topics, &program);
        let args = foresee::args(&program, &message);
        let size = GridSize::new(100, 30);
        let claude = Agent::Claude.name();
        self.launch_reader(&planned.root, claude, foresee::TAB_NAME, args, size, env)
    }

    fn ask_what_changes(&mut self, run: &mut Run, planned: Planned) {
        let env = self.autos.now(&run.repository).start.env.clone();
        match self.launch_foreseer(&planned, env) {
            Ok(id) => {
                run.foresees = Some(id);
                self.autos.now(&run.repository).planned = Some(planned);
            }
            Err(why) => end(
                run,
                format!("the agent that says what each topic would change did not start: {why}"),
            ),
        }
    }

    /// Starts an agent on each topic of a batch, in a worktree of its own.
    fn start_batch(&mut self, run: &mut Run, planned: &Planned, batch: &[String]) {
        run.batch += 1;
        run.step = AutoStep::Working;
        run.words.clear();
        run.repaired = false;
        let now = self.autos.now(&run.repository);
        now.none_since = None;
        now.tries = 0;
        let start = now.start.clone();
        for name in batch {
            let Some(topic) = planned.ready.iter().find(|topic| topic.name == *name) else {
                continue;
            };
            run.topics.retain(|waiting| waiting != name);
            let session = self.start_topic(run, &planned.root, topic, &start);
            let words = if session.is_some() {
                String::new()
            } else {
                "its agent could not be started".to_owned()
            };
            run.members.push(Member {
                topic: topic.name.clone(),
                title: topic.title.clone(),
                branch: topic.branch.clone(),
                session,
                batch: run.batch,
                state: AutoState::Working,
                words,
                ..Member::default()
            });
        }
    }

    fn start_topic(
        &mut self,
        run: &Run,
        root: &Path,
        topic: &Ready,
        start: &StartSession,
    ) -> Option<SessionId> {
        let request = self.merges.own_request();
        let message =
            topic::asked_by_auto_mode(&first_request(&topic.name, &topic.title, topic.is_idea));
        let create = CreateSession {
            args: vec![message],
            cwd: root.to_string_lossy().into_owned(),
            env: start.env.clone(),
            size: start.size,
            cell_pixels: start.cell_pixels,
            palette: start.palette.clone(),
            worktree: Some(InWorktree {
                repository: run.repository.clone(),
                branch: topic.branch.clone(),
                base: String::new(),
            }),
            choice: Some(run.choice.clone()),
            topic: topic.name.clone(),
            ..CreateSession::default()
        };
        if !self.create_chosen(request, create) {
            return None;
        }
        let mut starting = self.starting.iter();
        let id = starting.find(|(by, _, _)| *by == request)?.1.clone();
        let now = self.autos.now(&run.repository);
        now.to_begin.insert(id.clone());
        Some(id)
    }

    // ------------------------------------------------- A batch under way

    fn go_on_with_a_batch(&mut self, run: &mut Run) {
        if self.merges.has(&run.repository) {
            self.follow_its_merge(run);
            return;
        }
        let now = self.autos.now(&run.repository);
        if now.ticket < now.fresh_from || now.putting.is_some() {
            return;
        }
        let none_since = now.none_since;
        run.step = AutoStep::Working;
        run.words.clear();
        // What the user agreed to goes on by itself first (ADR 0056).
        let carried = self.merges.carried();
        if carried.iter().any(|(of, _)| *of == run.repository) {
            return;
        }
        let any = |state| run.left().any(|member| member.state == state);
        if any(AutoState::Working) {
            return;
        }
        if any(AutoState::Ready) {
            self.look_at_what_is_ready(run);
            return;
        }
        let waits = any(AutoState::NeedsYou);
        let merged = run.members.len() - run.left().count();
        if run.keep_going && !run.stopping && run.has_merged() && none_since != Some(merged) {
            run.step = AutoStep::Foreseeing;
            self.foresee(run);
        } else if !waits {
            let words = if run.keep_going && !run.stopping && !run.has_merged() {
                format!("nothing of the last batch was merged: {}", came_to(run))
            } else {
                came_to(run)
            };
            end(run, words);
        }
    }

    /// Has git look at the worktrees that are ready, before they are merged.
    fn look_at_what_is_ready(&mut self, run: &mut Run) {
        let now = self.autos.now(&run.repository);
        let ready: Vec<ToCheck> = (run.left())
            .filter(|member| member.state == AutoState::Ready)
            .filter_map(|member| {
                let mut listed = now.listed.iter();
                let worktree = listed.find(|worktree| worktree.name == member.worktree)?;
                Some(ToCheck {
                    worktree: Candidate {
                        name: worktree.name.clone(),
                        head: worktree.head.clone(),
                    },
                    topic: member.topic.clone(),
                })
            })
            .collect();
        let repository = run.repository.clone();
        self.go_on_aside(run, move |all| {
            AutoDone::Checked(all.check_for_auto(&repository, &ready))
        });
    }

    /// Takes what git told of the worktrees that are ready: those that lack
    /// something go back to their agents, and the others are put together.
    fn take_ready(&mut self, run: &mut Run, checked: Checked, combination: &Combination) {
        let program = self.program.to_string_lossy().into_owned();
        let mut going = Vec::new();
        let mut is_told = false;
        for (one, why) in checked {
            let name = &one.worktree.name;
            let mut members = run.members.iter_mut();
            let Some(member) = members.find(|member| member.worktree == *name) else {
                continue;
            };
            let why = match why {
                None => {
                    let mut all = combination.members.iter();
                    let tried = all.find(|member| member.name == *name);
                    match tried {
                        Some(tried) if tried.conflict.is_none() => {
                            // Opened while it was being looked at.
                            if !self.has_a_program(&run.repository, name) {
                                going.push(one.worktree);
                            }
                        }
                        // With another that goes: once that one is merged,
                        // its agent is asked to take it in.
                        _ => {}
                    }
                    continue;
                }
                Some(Why::ForTheUser(why)) => why,
                Some(Why::ForItsAgent(why)) => {
                    let session = member.session.clone().filter(|id| {
                        let known = self.sessions.get(id).map(|session| &session.info);
                        known.is_some_and(|info| {
                            let agent = Agent::from_name(&info.agent);
                            info.exit.is_none() && agent.is_some_and(Agent::takes_messages)
                        })
                    });
                    // It is told once.
                    if let Some(id) = session.filter(|_| member.told.is_none()) {
                        let text = topic::told_what_is_missing(&why, &program);
                        self.messages.post(&id, Topic::Auto, &text);
                        member.told = Some((now_ms(), why.clone()));
                        self.autos.now(&run.repository).to_begin.insert(id);
                        is_told = true;
                    }
                    why
                }
            };
            member.held = Some((one.worktree.head, why));
        }
        // What was sent back comes with the others.
        if is_told {
            return;
        }
        if going.is_empty() {
            for member in &mut run.members {
                let mut all = combination.members.iter();
                let tried = all.find(|tried| tried.name == member.worktree);
                if let Some(tried) = tried.filter(|tried| tried.conflict.is_some()) {
                    let now = self.autos.now.get(&run.repository);
                    let listed = now.map(|now| now.listed.as_slice()).unwrap_or_default();
                    let head = listed.iter().find(|one| one.name == tried.name);
                    let head = head.map(|one| one.head.clone()).unwrap_or_default();
                    member.held = Some((head, "it conflicts with the main branch".to_owned()));
                }
            }
            return;
        }
        let close: Vec<SessionId> = (self.listed().into_iter())
            .filter(|session| {
                session.repository == run.repository
                    && going.iter().any(|one| one.name == session.worktree)
            })
            .map(|session| session.id)
            .collect();
        let start = self.autos.now(&run.repository).start.clone();
        let request = self.merges.own_request();
        let merge = MergeTogether {
            worktrees: going,
            close,
            delete_branches: true,
            start,
            then: Vec::new(),
            unanswered: Vec::new(),
            seen: Vec::new(),
        };
        let put = self.put_together(request, &run.repository, merge, Carry::default());
        let now = self.autos.now(&run.repository);
        match put {
            Ok(()) => {
                now.putting = Some(request);
                run.step = AutoStep::Merging;
            }
            // Something began there meanwhile: it is looked at again.
            Err(why) => {
                now.tries += 1;
                if now.tries >= TRIES {
                    end(run, format!("they could not be put together: {why}"));
                }
            }
        }
    }

    /// Why a merge that passed waits: something was asked in it that is not
    /// answered, or an agent still works there.
    fn holds_the_repair(&self, repository: &str) -> Option<String> {
        if let Some(asked) = self.asked_meanwhile(repository) {
            return Some(format!("its merge waits for you: {asked}"));
        }
        let folder = gypaete_proto::local::MERGING_FOLDER;
        let asks = self.sessions.values().any(|session| {
            let info = &session.info;
            info.repository == repository
                && info.worktree == folder
                && info.exit.is_none()
                && info.status == Status::Waiting
        });
        if asks {
            let why = "its merge waits for you: the agent that repaired asks you something";
            return Some(why.to_owned());
        }
        self.is_at_work(repository, folder)
            .then(|| "the agent that repaired is still at work".to_owned())
    }

    /// Whether the merge under way in a repository is one that its auto-mode
    /// began, and not the user, nor an auto-mode before it.
    fn is_of_auto(&self, repository: &str) -> bool {
        let merge = self.merges.under_way_in(repository);
        let run = self.autos.known.of(repository);
        merge.zip(run).is_some_and(|((merge, _), run)| {
            merge.by_auto
                && (merge.members.iter()).all(|member| {
                    let mut ours = run.members.iter();
                    ours.any(|one| one.worktree == member.about.name)
                })
        })
    }

    /// Goes on with the merge of what was ready, as far as it may without the
    /// user: a check that fails is repaired once, and what was repaired goes
    /// when its review finds nothing.
    fn follow_its_merge(&mut self, run: &mut Run) {
        let repository = run.repository.clone();
        if !self.is_of_auto(&repository) {
            // One the user asked for, or one that is being put together.
            if self.merges.under_way_in(&repository).is_some() {
                "another merge is under way in this project: it waits for its end"
                    .clone_into(&mut run.words);
            }
            return;
        }
        let Some((merge, is_busy)) = self.merges.under_way_in(&repository) else {
            return;
        };
        run.step = AutoStep::Merging;
        if is_busy {
            return;
        }
        let merge = merge.clone();
        match merge.step {
            Step::Testing | Step::Merging | Step::Removing => run.words.clear(),
            Step::Repairing | Step::Reviewing => {
                "the tests failed: an agent repairs".clone_into(&mut run.words);
            }
            Step::Failed if !run.repaired && merge.failure.starts_with("exit code") => {
                run.repaired = true;
                "the tests failed: an agent repairs".clone_into(&mut run.words);
                let start = self.autos.now(&repository).start.clone();
                let request = self.merges.own_request();
                self.repair(request, &repository, start);
            }
            Step::Failed => {
                let words = format!(
                    "the tests failed ({}): have it repaired, or give this merge up",
                    merge.failure
                );
                if run.repaired {
                    end(run, words);
                } else {
                    run.words = words;
                }
            }
            Step::Stopped => run.words = format!("its merge stopped: {}", merge.failure),
            Step::Passed => {
                let is_clean = merge.repairs > 0
                    && merge.ask.is_empty()
                    && merge.leaks.is_empty()
                    && (merge.review.as_ref()).is_some_and(|kept| {
                        kept.review.head == merge.tested && crate::reviews::ended_well(&kept.review)
                    });
                let judged = self.autos.now(&repository).judged.clone();
                let judged = judged.filter(|(tested, _)| *tested == merge.tested);
                if let Some(why) = self.holds_the_repair(&repository) {
                    run.words = why;
                } else if let Some((_, why)) = judged {
                    run.words = format!("its merge waits for you: {why}");
                } else if is_clean {
                    self.go_on_aside(run, move |all| AutoDone::Judged {
                        tested: merge.tested.clone(),
                        why: all.what_keeps_the_repair(&merge),
                    });
                } else {
                    let why = if merge.ask.is_empty() {
                        "look at what it holds"
                    } else {
                        &merge.ask
                    };
                    run.words = format!("its merge waits for you: {why}");
                }
            }
        }
    }
}
