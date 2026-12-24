//! The worktrees of a repository that are merged at once (ADR 0044), from
//! the click of the user until they are gone.
//!
//! What takes git is done on threads, by [`crate::combine`], and what comes
//! next is decided here. A merge that such a thread works for is `busy`:
//! nobody else touches it meanwhile. The tests and the agent that repairs run
//! in sessions like any other, which are looked at after each event, so that
//! it does not matter how they end nor which daemon saw it.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::SyncSender;
use std::thread;

use gypaete_agents::{Agent, Combined};
use gypaete_host::HostConfig;
use gypaete_proto::{
    Comparison, CreateSession, ErrorCode, ErrorReply, Frame, HostRequest, InWorktree,
    MergeTogether, MergedTogether, ReadLines, ServerEvent, ServerReply, SessionId, StartSession,
    Status, TogetherRequest, WorktreeInfo,
};
use gypaete_term::pty::Command;
use gypaete_term::{LineText, Snapshot};

use super::{
    Event, Listing, Pending, Registry, Request, Starting, Work, close_and_wait, emulator, environ,
    what_runs,
};
use crate::combine::{CHECK_SCRIPT, Outcome, Repaired};
use crate::launcher::Launch;
use crate::messages::Topic;
use crate::repositories::{Repositories, SETUP_SCRIPT};
use crate::together::{Kept, Merge, Step};

/// What the session that runs the tests is called.
const TESTS: &str = "Tests";

/// The branch of the worktree where an agent writes the script that runs the
/// tests.
const SCRIPT_BRANCH: &str = "check-script";

/// How much of what the tests printed is given to the agent that repairs: the
/// last lines, and no more than so many characters of them.
const PRINTED_LINES: u64 = 200;
const PRINTED_CHARACTERS: usize = 8000;

/// The merges under way.
pub(super) struct Merges {
    under_way: Vec<UnderWay>,
    /// The repositories where one is being put together.
    begun: Vec<String>,
    kept: Kept,
    /// Numbers the requests of this daemon to itself.
    next_request: u64,
}

struct UnderWay {
    merge: Merge,
    /// A thread works on it, or what the tests printed is being read.
    busy: bool,
    /// What the session of the tests is started with. It is not kept: a daemon
    /// that starts has its own environment only.
    start: StartSession,
    reading: Option<Reading>,
}

/// Reading what the tests printed, for the agent that is to repair.
struct Reading {
    subscription: u64,
    screen: Snapshot,
    request: Request,
    start: StartSession,
}

/// What a thread did for a merge.
pub(crate) enum Done {
    Begun {
        request: Request,
        start: StartSession,
        merge: Result<Box<Merge>, ErrorReply>,
    },
    /// The user had `agreed` to it, or it went on by itself.
    Forward {
        outcome: Outcome,
        agreed: bool,
    },
    BuiltAgain(Result<Box<Merge>, ErrorReply>),
    /// The worktrees went, but for those that are `left`.
    Removed {
        left: Vec<String>,
    },
    GivenUp {
        request: Request,
        done: Result<(), ErrorReply>,
    },
    Repaired {
        request: Request,
        done: Result<(Repaired, Comparison), ErrorReply>,
    },
}

impl Merges {
    /// Those that were under way when the last daemon stopped, with where
    /// they are kept.
    pub(super) fn open(directory: &Path) -> Self {
        let (kept, merges) = Kept::open(directory);
        let under_way = merges.into_iter().map(|merge| UnderWay {
            merge,
            busy: false,
            start: StartSession::default(),
            reading: None,
        });
        Self {
            under_way: under_way.collect(),
            begun: Vec::new(),
            kept,
            next_request: 1,
        }
    }

    fn of(&mut self, repository: &str) -> Option<&mut UnderWay> {
        let mut all = self.under_way.iter_mut();
        all.find(|one| one.merge.repository == repository)
    }

    /// Whether one is under way in a repository, or being put together.
    pub(super) fn has(&self, repository: &str) -> bool {
        self.begun.iter().any(|begun| begun == repository)
            || self
                .under_way
                .iter()
                .any(|one| one.merge.repository == repository)
    }

    pub(super) fn repositories(&self) -> Vec<String> {
        let under_way = self.under_way.iter();
        under_way
            .map(|one| one.merge.repository.clone())
            .chain(self.begun.iter().cloned())
            .collect()
    }

    /// Says of the folder of each merge how far it is. A folder nobody knows
    /// anything of is not told of: it is no worktree to work in.
    pub(super) fn describe(&mut self, worktrees: &mut Vec<WorktreeInfo>) {
        worktrees.retain_mut(|worktree| {
            if worktree.together.is_none() {
                return true;
            }
            worktree.together = self
                .of(&worktree.repository)
                .map(|one| one.merge.described());
            worktree.together.is_some()
        });
    }

    /// The commit where the user has begun to read what is in a folder: what
    /// was put together there is what they read already.
    pub(super) fn read_from(&mut self, repository: &str, name: &str) -> Option<String> {
        let one = self.of(repository)?;
        (name == gypaete_proto::local::MERGING_FOLDER).then(|| one.merge.combined.clone())
    }

    /// The directory of a repository was moved.
    pub(super) fn follow(&mut self, repository: &str, to: &Path) {
        if let Some(one) = self.of(repository) {
            to.clone_into(&mut one.merge.root);
            self.keep();
        }
    }

    fn keep(&self) {
        self.kept.write(self.under_way.iter().map(|one| &one.merge));
    }

    /// A request that no client made, and whose answer nobody reads.
    fn own_request(&mut self) -> Request {
        self.next_request += 1;
        Request {
            // The first client is 1.
            client: 0,
            id: self.next_request,
        }
    }
}

impl Registry {
    pub(super) fn together(
        &mut self,
        request: Request,
        repository: String,
        asked: TogetherRequest,
    ) {
        match asked {
            TogetherRequest::Try(candidates) => {
                self.work(request, Work::Reads, move |all| {
                    all.try_together(&repository, &candidates)
                        .map(ServerReply::Combination)
                });
            }
            TogetherRequest::Unknown => self.fail(
                request,
                ErrorCode::Unsupported,
                format!("{} does not know this request", crate::SOFTWARE),
            ),
            _ if self.quitting.is_some() => self.fail(
                request,
                ErrorCode::Failed,
                "the daemon was asked to stop every session and to stop",
            ),
            TogetherRequest::Merge(merge) => self.begin(request, &repository, merge),
            TogetherRequest::Cancel => self.give_up(request, &repository),
            TogetherRequest::Repair(start) => self.repair(request, &repository, start),
            TogetherRequest::Agree { head } => self.agree(request, &repository, &head),
            TogetherRequest::WriteCheck(start) => self.write_check(request, repository, start),
        }
    }

    /// Does something for a merge on a thread, which reports with an event.
    fn aside(
        &self,
        repository: &str,
        job: impl FnOnce(&Repositories, &SyncSender<Event>) -> Done + Send + 'static,
    ) -> Result<(), String> {
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        let repository = repository.to_owned();
        thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let done = job(&repositories, &events);
                let _ = events.send(Event::Together { repository, done });
            })
            .map(drop)
            .map_err(|error| format!("failed to start a thread for the merge: {error}"))
    }

    /// The same for a merge that is under way, which stops when there is no
    /// thread for it.
    fn go_on(
        &mut self,
        repository: &str,
        job: impl FnOnce(&Repositories, &SyncSender<Event>, &Merge) -> Done + Send + 'static,
    ) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        one.busy = true;
        let merge = one.merge.clone();
        let begun = self.aside(repository, move |all, events| job(all, events, &merge));
        if let Err(why) = begun
            && let Some(one) = self.merges.of(repository)
        {
            one.busy = false;
            one.merge.step = Step::Stopped;
            one.merge.failure = why;
        }
        self.tell_merges();
    }

    /// Has the merges kept as they are, and told to the clients.
    fn tell_merges(&mut self) {
        self.merges.keep();
        self.announce(&ServerEvent::WorktreesChanged, Vec::new());
    }

    // ----------------------------------------------------------- Requests

    fn begin(&mut self, request: Request, repository: &str, asked: MergeTogether) {
        if self.merges.has(repository) {
            let why = format!("worktrees of {repository} are being merged already");
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        // Later it does not matter: a worktree where something begins
        // meanwhile is merged at the commit that was agreed to, and stays.
        let in_the_way = self.listed().into_iter().find_map(|session| {
            let is_there = session.repository == repository
                && session.exit.is_none()
                && (asked.worktrees.iter()).any(|candidate| candidate.name == session.worktree);
            if !is_there {
                return None;
            }
            let name = &session.worktree;
            if matches!(session.status, Status::Working | Status::Waiting) {
                return Some(format!(
                    "an agent is at work in {name}, or waits for you there: what it does would \
                     not be merged"
                ));
            }
            (!asked.close.contains(&session.id))
                .then(|| format!("session {} was opened in {name} since", session.id))
        });
        if let Some(why) = in_the_way {
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        let of = repository.to_owned();
        let begun = self.aside(repository, move |all, _| Done::Begun {
            request,
            merge: all
                .put_together(&of, &asked.worktrees, asked.close, asked.delete_branches)
                .map(Box::new),
            start: asked.start,
        });
        match begun {
            Ok(()) => self.merges.begun.push(repository.to_owned()),
            Err(why) => self.fail(request, ErrorCode::Failed, why),
        }
    }

    fn give_up(&mut self, request: Request, repository: &str) {
        let begun = self.merges.has(repository);
        let Some(one) = self.merges.of(repository) else {
            if begun {
                let why = "they are still being put together: ask again in a moment";
                self.fail(request, ErrorCode::Failed, why);
            } else {
                self.reply(request, ServerReply::Ok);
            }
            return;
        };
        if one.busy {
            let why = match one.merge.step {
                Step::Merging | Step::Removing => {
                    format!("{} is being brought forward already", one.merge.branch)
                }
                _ => "something is being done for it: ask again in a moment".to_owned(),
            };
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        self.go_on(repository, move |all, events, merge| {
            let done = all.remove_folder(
                merge,
                || what_runs(events),
                |sessions| close_and_wait(events, sessions),
            );
            Done::GivenUp {
                request,
                done: match done {
                    // With the repository that was forgotten, there is
                    // nothing to go back to.
                    Err(error) if error.code == ErrorCode::NotFound => Ok(()),
                    done => done,
                },
            }
        });
    }

    fn agree(&mut self, request: Request, repository: &str, head: &str) {
        let known = self.merges.of(repository);
        let one = known.filter(|one| !one.busy && one.merge.step == Step::Passed);
        let Some(one) = one.filter(|one| one.merge.tested == head) else {
            let why = "it is not what it was any more: look at it again";
            self.fail(request, ErrorCode::Failed, why);
            return;
        };
        one.merge.step = Step::Merging;
        one.merge.ask.clear();
        self.reply(request, ServerReply::Ok);
        self.bring_forward(repository, true);
    }

    fn repair(&mut self, request: Request, repository: &str, start: StartSession) {
        let subscription = self.next_subscription;
        let known = self.merges.of(repository);
        let Some(one) = known.filter(|one| !one.busy && one.merge.step == Step::Failed) else {
            let why = "there is nothing to repair there";
            self.fail(request, ErrorCode::Failed, why);
            return;
        };
        one.busy = true;
        one.reading = Some(Reading {
            subscription,
            screen: Snapshot::default(),
            request,
            start,
        });
        self.next_subscription += 1;
        // What the tests printed, if their terminal is still there.
        if let Some(tests) = one.merge.tests.clone() {
            self.send_to_host(&tests, HostRequest::NextFrame { subscription });
        }
        // Else it goes on without, when the merges are looked at.
    }

    fn write_check(&mut self, request: Request, repository: String, start: StartSession) {
        let agent = Agent::Claude;
        let message = Agent::asked_to_write_the_check(CHECK_SCRIPT);
        let create = CreateSession {
            args: agent.first_request("", "", &message),
            agent: agent.name().to_owned(),
            worktree: Some(InWorktree {
                repository,
                branch: SCRIPT_BRANCH.to_owned(),
                base: String::new(),
            }),
            ..with(start)
        };
        self.create(request, create, true);
    }

    /// Takes in that the agent in the folder of a merge is done, if
    /// `directory` is in one. Returns whether it is.
    pub(super) fn said_repaired(&mut self, request: Request, directory: &str) -> bool {
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let directory = real(Path::new(directory));
        let mut all = self.merges.under_way.iter_mut();
        let Some(one) = all.find(|one| directory.starts_with(real(&one.merge.folder))) else {
            return false;
        };
        let can_be = matches!(
            one.merge.step,
            Step::Failed | Step::Repairing | Step::Passed
        );
        if one.busy || !can_be {
            let why = "the tests run here already, or what they passed is being merged: wait for \
                       what comes of it";
            self.fail(request, ErrorCode::Failed, why);
            return true;
        }
        let repository = one.merge.repository.clone();
        self.go_on(&repository, move |all, _, merge| Done::Repaired {
            request,
            done: all.repaired(merge),
        });
        true
    }

    // ------------------------------------------------------- What was done

    pub(super) fn take_together(&mut self, repository: &str, done: Done) {
        if let Done::Begun {
            request,
            start,
            merge,
        } = done
        {
            self.merges.begun.retain(|begun| begun != repository);
            match merge {
                Ok(merge) => {
                    self.merges.under_way.push(UnderWay {
                        merge: *merge,
                        busy: false,
                        start,
                        reading: None,
                    });
                    self.reply(request, ServerReply::Ok);
                    self.run_the_tests(repository, true);
                }
                Err(error) => self.reply(request, ServerReply::Error(error)),
            }
            return;
        }
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        one.busy = false;
        match done {
            Done::Begun { .. } => {}
            Done::Forward { outcome, agreed } => self.take_outcome(repository, outcome, agreed),
            Done::BuiltAgain(Ok(merge)) => {
                one.merge = Merge {
                    was_built_again: true,
                    ..*merge
                };
                self.run_the_tests(repository, false);
            }
            Done::BuiltAgain(Err(error)) => {
                one.merge.step = Step::Stopped;
                one.merge.failure = format!(
                    "{} moved on meanwhile, and they cannot be put together again: {}",
                    one.merge.branch, error.message
                );
                self.tell_merges();
            }
            Done::Removed { left } => {
                let merged = MergedTogether {
                    repository: repository.to_owned(),
                    base: one.merge.branch.clone(),
                    names: (one.merge.members.iter())
                        .map(|member| member.about.name.clone())
                        .collect(),
                    left,
                };
                self.forget_merge(repository);
                self.announce(&ServerEvent::MergedTogether(merged), Vec::new());
                // Those that were left out are late now, and it is once for
                // all that was merged.
                self.list_to_update(repository.to_owned(), Listing::MergedTogether);
            }
            Done::GivenUp { request, done } => match done {
                Ok(()) => {
                    self.forget_merge(repository);
                    self.reply(request, ServerReply::Ok);
                }
                Err(error) => {
                    self.reply(request, ServerReply::Error(error));
                    self.tell_merges();
                }
            },
            Done::Repaired { request, done } => match done {
                Ok((repaired, comparison)) => {
                    one.merge.tested = repaired.head;
                    one.merge.repairs = repaired.commits;
                    self.reply(request, ServerReply::Comparison(comparison));
                    self.run_the_tests(repository, false);
                }
                Err(error) => self.reply(request, ServerReply::Error(error)),
            },
        }
    }

    fn forget_merge(&mut self, repository: &str) {
        let is_it = |one: &UnderWay| one.merge.repository == repository;
        self.merges.under_way.retain(|one| !is_it(one));
        self.tell_merges();
    }

    fn take_outcome(&mut self, repository: &str, outcome: Outcome, agreed: bool) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        let merge = &mut one.merge;
        match outcome {
            Outcome::Merged => {
                merge.step = Step::Removing;
                self.remove_merged(repository);
                return;
            }
            Outcome::CanBe => merge.step = Step::Passed,
            Outcome::MainMoved => {
                let by_itself =
                    !merge.was_built_again && merge.repairs == 0 && merge.ask.is_empty();
                if agreed || by_itself {
                    merge.step = Step::Testing;
                    self.go_on(repository, |all, _, merge| {
                        Done::BuiltAgain(all.put_together_again(merge).map(Box::new))
                    });
                    return;
                }
                merge.step = Step::Passed;
                merge.ask = format!(
                    "{} moved on meanwhile: they are put together and tested again first",
                    merge.branch
                );
            }
            Outcome::Refused(why) => {
                merge.step = Step::Passed;
                merge.ask = why;
            }
            Outcome::NotTested(why) => {
                merge.step = Step::Failed;
                merge.failure = why;
            }
            Outcome::Over(why) => {
                merge.step = Step::Stopped;
                merge.failure = why;
            }
        }
        self.tell_merges();
    }

    fn bring_forward(&mut self, repository: &str, agreed: bool) {
        self.go_on(repository, move |all, _, merge| {
            // Nothing moves that the user did not have in front of them.
            let only_look = !agreed && (merge.repairs > 0 || !merge.ask.is_empty());
            Done::Forward {
                outcome: all.bring_forward(merge, only_look),
                agreed,
            }
        });
    }

    fn remove_merged(&mut self, repository: &str) {
        self.go_on(repository, |all, events, merge| Done::Removed {
            left: all.remove_merged(
                merge,
                || what_runs(events),
                |sessions| close_and_wait(events, sessions),
            ),
        });
    }

    // ----------------------------------------------------------- Sessions

    /// Runs the script of the repository in the folder of a merge, which was
    /// just made if it is to be `set_up`.
    fn run_the_tests(&mut self, repository: &str, set_up: bool) {
        let request = self.merges.own_request();
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        one.merge.step = Step::Testing;
        one.merge.failure.clear();
        let before = one.merge.tests.take();
        let (folder, root) = (one.merge.folder.clone(), one.merge.root.clone());
        let start = one.start.clone();
        if let Some(before) = before {
            self.close(&before);
        }
        // Everything was asked to stop: the next daemon runs them.
        if self.quitting.is_none() {
            let started = self.start_the_tests(request, &folder, &root, start, set_up);
            if let Some(one) = self.merges.of(repository) {
                match started {
                    Ok(id) => one.merge.tests = Some(id),
                    Err(why) => {
                        one.merge.step = Step::Failed;
                        one.merge.failure = why;
                    }
                }
            }
        }
        self.tell_merges();
    }

    fn start_the_tests(
        &mut self,
        request: Request,
        folder: &Path,
        root: &Path,
        start: StartSession,
        set_up: bool,
    ) -> Result<SessionId, String> {
        let id = self.allocate_id()?;
        let (Some(socket), Some(agent_dir)) = (
            self.directory.host_socket(&id),
            self.directory.agent_dir(&id),
        ) else {
            return Err("the tests have nowhere to run".to_owned());
        };
        self.records.forget_terminal(&id);
        let setup = root.join(SETUP_SCRIPT);
        let starting = Starting {
            launch: Launch {
                config: HostConfig {
                    socket,
                    id: id.clone(),
                    name: TESTS.to_owned(),
                    agent: String::new(),
                    asked: None,
                    repository: String::new(),
                    worktree: String::new(),
                    command: Command {
                        program: Some(root.join(CHECK_SCRIPT).into_os_string()),
                        args: Vec::new(),
                        cwd: Some(folder.to_owned()),
                        env: self.session_env(&id),
                    },
                    size: start.size,
                    cell_pixels: start.cell_pixels,
                    emulator: emulator(start.palette),
                    build: String::new(),
                    terminal_file: self.records.terminal_file(&id),
                },
                env: environ(start.env),
            },
            agent: None,
            agent_dir,
            worktree: None,
            setup: (set_up && setup.is_file()).then_some(setup),
            fresh: false,
            again: None,
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            program: self.program.clone(),
        };
        let pending = Pending {
            cwd: folder.to_string_lossy().into_owned(),
            branch: None,
        };
        if self.launch(request, pending, starting) {
            Ok(id)
        } else {
            Err("the tests could not be started".to_owned())
        }
    }

    /// A session of a merge could not be started, for this reason.
    pub(super) fn merge_session_failed(&mut self, id: &SessionId, why: &str) {
        for one in &mut self.merges.under_way {
            if one.merge.tests.as_ref() == Some(id) && one.merge.step == Step::Testing {
                one.merge.step = Step::Failed;
                one.merge.failure = format!("they could not be started: {why}");
                self.tell_merges();
                return;
            }
        }
    }

    /// Goes on with each merge as far as its sessions are.
    pub(super) fn look_at_merges(&mut self) {
        if self.merges.under_way.is_empty() || self.quitting.is_some() {
            return;
        }
        let mut ended = Vec::new();
        let mut left = Vec::new();
        let mut unread = Vec::new();
        for one in &self.merges.under_way {
            let repository = &one.merge.repository;
            if one.reading.is_some() {
                let tests = one.merge.tests.as_ref();
                if !tests.is_some_and(|tests| self.sessions.contains_key(tests)) {
                    unread.push(repository.clone());
                }
            }
            if one.busy {
                continue;
            }
            let session = match one.merge.step {
                Step::Testing => &one.merge.tests,
                Step::Repairing => &one.merge.agent,
                _ => continue,
            };
            let session = session.as_ref();
            if session.is_some_and(|id| self.starting.iter().any(|(_, starting, _)| starting == id))
            {
                continue;
            }
            let known = session.and_then(|id| self.sessions.get(id));
            let exit = known.map(|session| session.info.exit);
            match (one.merge.step, exit) {
                (_, Some(None)) => {}
                (Step::Testing, Some(Some(exit))) => ended.push((repository.clone(), exit.code)),
                (Step::Testing, None) => ended.push((repository.clone(), None)),
                // One that is stopped can be started again.
                (_, None) if session.is_some_and(|id| self.records.get(id).is_some()) => {}
                _ => left.push(repository.clone()),
            }
        }
        for repository in unread {
            self.ask_to_repair(&repository, "");
        }
        for repository in left {
            if let Some(one) = self.merges.of(&repository) {
                one.merge.step = Step::Failed;
                one.merge.agent = None;
            }
            self.tell_merges();
        }
        for (repository, code) in ended {
            self.tests_ended(&repository, code);
        }
    }

    fn tests_ended(&mut self, repository: &str, code: Option<u32>) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        if code == Some(0) {
            one.merge.step = Step::Merging;
            self.bring_forward(repository, false);
            return;
        }
        let tests = one.merge.tests.clone();
        let is_there = |id: &SessionId| self.sessions.contains_key(id);
        let was_set_up = tests.as_ref().is_none_or(|id| {
            let noted = self.directory.setup_failed(id);
            !noted.is_some_and(|noted| noted.exists())
        });
        let failure = match code {
            Some(code) if was_set_up => format!("exit code {code}"),
            Some(code) => format!("the setup script failed, with exit code {code}"),
            None if tests.as_ref().is_some_and(is_there) => "they were interrupted".to_owned(),
            None => "they were stopped before they ended".to_owned(),
        };
        if let Some(one) = self.merges.of(repository) {
            one.merge.step = Step::Failed;
            one.merge.failure = failure;
        }
        self.tell_merges();
    }

    /// Takes in a frame of the terminal of the tests, if it was asked for
    /// here: it tells which lines there are.
    pub(super) fn frame_of_tests(&mut self, id: &SessionId, subscription: u64, frame: &Frame) {
        let is_it = |reading: &Reading| reading.subscription == subscription;
        let mut all = self.merges.under_way.iter_mut();
        let Some(one) = all.find(|one| one.reading.as_ref().is_some_and(is_it)) else {
            return;
        };
        let repository = one.merge.repository.clone();
        let read = one.reading.as_mut().and_then(|reading| {
            frame.apply(&mut reading.screen).ok()?;
            let lines = reading.screen.lines?;
            let end = lines.first + u64::from(reading.screen.size.rows);
            let first = end.saturating_sub(PRINTED_LINES).max(lines.oldest);
            Some(ReadLines {
                numbering: lines.numbering,
                first,
                count: PRINTED_LINES as u32,
            })
        });
        match read {
            Some(read) => self.send_to_host(id, HostRequest::ReadLines { subscription, read }),
            // Its host does not number its lines.
            None => self.ask_to_repair(&repository, ""),
        }
    }

    /// The same with the lines themselves.
    pub(super) fn lines_of_tests(&mut self, subscription: u64, lines: &[LineText]) {
        let is_it = |reading: &Reading| reading.subscription == subscription;
        let mut all = self.merges.under_way.iter();
        let found = all.find(|one| one.reading.as_ref().is_some_and(is_it));
        if let Some(repository) = found.map(|one| one.merge.repository.clone()) {
            self.ask_to_repair(&repository, &printed(lines));
        }
    }

    /// Has an agent repair in the folder of a merge: the one that is there
    /// already, or a new one.
    fn ask_to_repair(&mut self, repository: &str, printed: &str) {
        let program = self.program.clone();
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        one.busy = false;
        let Some(reading) = one.reading.take() else {
            return;
        };
        let merge = &one.merge;
        let members: Vec<Combined<'_>> = merge
            .members
            .iter()
            .map(|member| Combined {
                branch: &member.about.branch,
                summary: &member.about.summary,
            })
            .collect();
        let message = Agent::asked_to_repair(
            &merge.branch,
            &members,
            &merge.root.join(CHECK_SCRIPT),
            &merge.failure,
            printed,
            &program,
        );
        let folder = merge.folder.to_string_lossy().into_owned();
        let (tests, before) = (merge.tests.clone(), merge.agent.clone());
        let Reading {
            subscription,
            request,
            start,
            ..
        } = reading;
        if let Some(tests) = tests {
            self.send_to_host(&tests, HostRequest::Unsubscribe { subscription });
        }

        let runs = |id: &SessionId| {
            let known = self.sessions.get(id);
            known.is_some_and(|session| session.info.exit.is_none())
        };
        let agent = if let Some(before) = before.filter(runs) {
            // It is written once the agent is at rest.
            self.messages.post(&before, Topic::Repair, &message);
            self.reply(request, ServerReply::Ok);
            before
        } else {
            let agent = Agent::Claude;
            let create = CreateSession {
                args: agent.first_request("", "", &message),
                agent: agent.name().to_owned(),
                cwd: folder,
                ..with(start)
            };
            // Whoever asked is told when it cannot be.
            if !self.create(request, create, false) {
                return;
            }
            let Some((_, id, _)) = self.starting.last() else {
                return;
            };
            id.clone()
        };
        if let Some(one) = self.merges.of(repository) {
            one.merge.step = Step::Repairing;
            one.merge.agent = Some(agent);
        }
        self.tell_merges();
    }

    // -------------------------------------------------------- Starting up

    /// Goes on with what was under way when the last daemon stopped. Nothing
    /// is merged of what it did not see to its end: the user is asked.
    pub(super) fn take_merges_up(&mut self) {
        let known: Vec<(String, Step)> = (self.merges.under_way.iter())
            .map(|one| (one.merge.repository.clone(), one.merge.step))
            .collect();
        for (repository, step) in known {
            let tests = self
                .merges
                .of(&repository)
                .and_then(|one| one.merge.tests.clone());
            let exit = tests
                .and_then(|id| self.sessions.get(&id))
                .map(|session| session.info.exit);
            let mut ask = |why: &str| {
                if let Some(one) = self.merges.of(&repository) {
                    why.clone_into(&mut one.merge.ask);
                }
            };
            match (step, exit) {
                // They still run.
                (Step::Testing, Some(None)) => {}
                (Step::Testing, Some(Some(_))) => ask("they ended while Gypaete did not run"),
                (Step::Testing, None) => {
                    ask("they were interrupted, and Gypaete ran them again as it started");
                    self.run_the_tests(&repository, false);
                }
                (Step::Merging, _) => {
                    ask(
                        "Gypaete was stopped while it brought them in: look at the main working \
                         tree first",
                    );
                    self.bring_forward(&repository, false);
                }
                (Step::Removing, _) => self.remove_merged(&repository),
                _ => {}
            }
        }
    }
}

/// What a session is started with, for the rest to be said.
fn with(start: StartSession) -> CreateSession {
    CreateSession {
        env: start.env,
        size: start.size,
        cell_pixels: start.cell_pixels,
        palette: start.palette,
        ..CreateSession::default()
    }
}

/// The text of these lines, or the end of it: without the blank ones after
/// the last word, and with those the terminal broke put together again.
fn printed(lines: &[LineText]) -> String {
    let mut text = String::new();
    for line in lines {
        let shown = line
            .cells
            .iter()
            .filter(|cell| !matches!(cell, '\0' | '\u{1}'));
        text.extend(shown);
        if !line.goes_on {
            text.push('\n');
        }
    }
    let text = text.trim_end();
    let over = text.chars().count().saturating_sub(PRINTED_CHARACTERS);
    text.chars()
        .skip(over)
        .collect::<String>()
        .trim_start_matches('\n')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_what_was_printed_is_given() {
        let line = |text: &str, goes_on| LineText {
            cells: text.chars().collect(),
            goes_on,
            ..LineText::default()
        };
        let lines = [
            line("running 2 tests", false),
            line("a name that was too ", true),
            line("long", false),
            line("日\0", false),
            line("", false),
            line("", false),
        ];
        assert_eq!(
            printed(&lines),
            "running 2 tests\na name that was too long\n日"
        );
        let many = vec![line(&"x".repeat(99), false); 200];
        // Its first character is the end of a line, which is not kept.
        assert_eq!(printed(&many).chars().count(), PRINTED_CHARACTERS - 1);
        assert_eq!(printed(&[]), "");
    }
}
