//! The worktrees of a repository that are merged at once (ADR 0044), from
//! the click of the user until they are gone.
//!
//! What takes git is done on threads, by [`crate::combine`], and what comes
//! next is decided here. A merge that such a thread works for is `busy`:
//! nobody else touches it meanwhile. The tests and the agent that repairs run
//! in sessions like any other, which are looked at after each event, so that
//! it does not matter how they end nor which daemon saw it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::SyncSender;
use std::thread;

use gypaete_agents::{Agent, Combined};
use gypaete_host::HostConfig;
use gypaete_proto::{
    Candidate, Combination, Comparison, CreateSession, ErrorCode, ErrorReply, Frame, HostRequest,
    InWorktree, Leaks, MergeTogether, MergedTogether, PointAnswer, Question, ReadLines, Review,
    ReviewStep, ServerEvent, ServerReply, SessionId, StartSession, Status, TogetherRequest,
    WorktreeInfo,
};
use gypaete_term::pty::Command;
use gypaete_term::{LineText, Snapshot};

use super::auto::is_in;
use super::requests::{Work, close_and_wait, what_runs};
use super::reviews::ForASet;
use super::starting::{Starting, emulator, environ};
use super::{Event, Listing, Pending, Registry, Request};
use crate::combine::{CHECK_SCRIPT, Checked, Joining, Outcome, Repaired, join_branch};
use crate::launcher::Launch;
use crate::messages::Topic;
use crate::others::Refresher;
use crate::repositories::{Plan, Repositories, SETUP_SCRIPT};
use crate::reviews::{self, Kept as Reviewed, Next, Since};
use crate::together::{Agreed, Carried, Carry, Kept, Merge, Step};

/// What the session that runs the tests is called.
const TESTS: &str = "Tests";

/// The branch of the worktree where an agent writes the script that runs the
/// tests.
const SCRIPT_BRANCH: &str = "check-script";

/// How much of what the tests printed is given to the agent that repairs: the
/// last lines, and no more than so many characters of them.
const PRINTED_LINES: u64 = 200;
const PRINTED_CHARACTERS: usize = 8000;

/// How many sets go by themselves after the one the user agreed to, at most
/// (ADR 0056).
const ROUNDS: u32 = 2;

/// The merges under way.
pub(super) struct Merges {
    under_way: Vec<UnderWay>,
    /// The repositories where one is being put together.
    begun: Vec<String>,
    kept: Kept,
    /// Numbers the requests of this daemon to itself.
    next_request: u64,
    /// The worktrees that go next, by themselves, once their agents resolved
    /// their conflicts (ADR 0056).
    carried: Vec<Carried>,
    /// What is known of each of them besides, by repository, which is not
    /// kept.
    following: HashMap<String, Following>,
}

/// What a set that goes by itself is waiting for.
#[derive(Default)]
struct Following {
    /// What the tests are started with.
    start: StartSession,
    /// The last listing of the repository, and its number: one that was
    /// begun before the merge that made them late tells nothing.
    listed: Vec<WorktreeInfo>,
    ticket: u64,
    /// Git looks at what their agents did, or the next set is being put
    /// together.
    checking: bool,
    /// The worktrees of that set, at the commits they have now.
    going: Vec<Agreed>,
    /// The listing that a daemon which started asked for, for those that are
    /// still late to be asked again: nothing is decided before it is in. A
    /// listing begun after it can be in first, and says nothing of them.
    restoring: Option<u64>,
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
    /// For the agent of the one worktree of a set that went by itself, rather
    /// than one in the folder apart (ADR 0056).
    to_its_agent: bool,
}

/// Why a merge that auto-mode began goes no further.
const STOPPED: &str = "you stopped auto-mode";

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
        /// What was found in it that the user was not told of.
        leaks: Leaks,
    },
    BuiltAgain(Result<Box<Merge>, ErrorReply>),
    /// The worktrees went, but for those that are `left`.
    Removed {
        left: Vec<String>,
        /// Those that would have gone without the user (ADR 0058).
        would_go: Vec<String>,
    },
    GivenUp {
        request: Request,
        done: Result<(), ErrorReply>,
    },
    Repaired {
        request: Request,
        /// What the agent answered to the points of its reviewer.
        answers: Vec<PointAnswer>,
        done: Result<(Repaired, Comparison), ErrorReply>,
    },
    /// What the reviewer of a repair is to be told, if it is reviewed.
    Planned(Option<Box<(Plan, Since)>>),
    /// What the agents of a set that goes by itself did, and which of them go
    /// together.
    Checked(Result<(Vec<Checked>, Combination), ErrorReply>),
}

impl Merges {
    /// Those that were under way when the last daemon stopped, with where
    /// they are kept.
    pub(super) fn open(directory: &Path) -> Self {
        let (kept, known) = Kept::open(directory);
        let under_way = known.merges.into_iter().map(|merge| UnderWay {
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
            carried: known.carried,
            following: HashMap::new(),
        }
    }

    /// The names of the worktrees that go next in each repository, by
    /// themselves: their agents are asked at once.
    pub(super) fn carried(&self) -> Vec<(String, Vec<String>)> {
        (self.carried.iter())
            .map(|carried| {
                let names = carried.carry.then.iter().map(|agreed| agreed.name.clone());
                (carried.repository.clone(), names.collect())
            })
            .collect()
    }

    /// What was put together in a repository: each branch, and what it was
    /// said to do.
    pub(super) fn members_of(&self, repository: &str) -> Vec<(String, String)> {
        let mut all = self.under_way.iter();
        let one = all.find(|one| one.merge.repository == repository);
        let members = one.map(|one| one.merge.members.as_slice());
        (members.unwrap_or_default().iter())
            .map(|member| (member.about.branch.clone(), member.about.summary.clone()))
            .collect()
    }

    fn of(&mut self, repository: &str) -> Option<&mut UnderWay> {
        let mut all = self.under_way.iter_mut();
        all.find(|one| one.merge.repository == repository)
    }

    /// The one that is under way in a repository, and whether something is
    /// being done for it.
    pub(super) fn under_way_in(&self, repository: &str) -> Option<(&Merge, bool)> {
        let mut all = self.under_way.iter();
        let one = all.find(|one| one.merge.repository == repository)?;
        Some((&one.merge, one.busy || one.reading.is_some()))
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
        self.kept.write(
            self.under_way.iter().map(|one| &one.merge),
            self.carried.iter(),
        );
    }

    /// A request that no client made, and whose answer nobody reads.
    pub(super) fn own_request(&mut self) -> Request {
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
                format!("{} does not know this request", *crate::SOFTWARE),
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
            TogetherRequest::OnceReviewed { worktree, start } => {
                self.agree_ahead(request, repository, worktree, start);
            }
            TogetherRequest::NotOnceReviewed(worktree) => {
                self.take_back_agreement(request, &worktree);
            }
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

    pub(super) fn begin(&mut self, request: Request, repository: &str, mut asked: MergeTogether) {
        if self.merges.has(repository) {
            let why = format!("worktrees of {repository} are being merged already");
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        // The user merges something else: what went on by itself is over.
        self.end_the_set(repository);
        let then = std::mem::take(&mut asked.then);
        let carry = Carry {
            then: (then.into_iter())
                .map(|candidate| Agreed {
                    name: candidate.name,
                    head: candidate.head,
                })
                .collect(),
            unanswered: std::mem::take(&mut asked.unanswered),
            seen: std::mem::take(&mut asked.seen),
            ..Carry::default()
        };
        if let Err(why) = self.put_together(request, repository, asked, carry) {
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    /// Puts worktrees together for a merge, with what goes on after it.
    pub(super) fn put_together(
        &mut self,
        request: Request,
        repository: &str,
        mut asked: MergeTogether,
        carry: Carry,
    ) -> Result<(), String> {
        let is_there = |session: &gypaete_proto::SessionInfo| {
            session.repository == repository
                && session.exit.is_none()
                && (asked.worktrees.iter()).any(|candidate| candidate.name == session.worktree)
        };
        // Their reviewers go with them, without being named, and hold
        // nothing back (ADR 0058).
        let reviewers: Vec<SessionId> = (self.listed().into_iter())
            .filter(|session| session.is_reviewer() && is_there(session))
            .map(|session| session.id)
            .collect();
        // Later it does not matter: a worktree where something begins
        // meanwhile is merged at the commit that was agreed to, and stays.
        let in_the_way = self.listed().into_iter().find_map(|session| {
            if !is_there(&session) || session.is_reviewer() {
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
            return Err(why);
        }
        // Neither goes one that waits for an answer, unless the user knew.
        let stops = asked.worktrees.iter().find_map(|candidate| {
            let name = &candidate.name;
            let known = &carry.unanswered;
            (self.questions.that_stops(repository, name, known)).map(|question| (name, question))
        });
        if let Some((name, question)) = stops {
            return Err(format!(
                "{name} asks you something, and has not had your answer: {}",
                question.title
            ));
        }
        let asked_from = Some(self.questions.next_number());
        // What an agent that repaired another merge asked is not about this
        // one, though its folder has the same name.
        let folder = gypaete_proto::local::MERGING_FOLDER;
        let before = self.questions.unanswered(repository, folder);
        let before: Vec<u64> = before.iter().map(|question| question.id).collect();
        let mut carry = carry;
        carry.unanswered.extend(before);
        for reviewer in reviewers {
            if !asked.close.contains(&reviewer) {
                asked.close.push(reviewer);
            }
        }
        let of = repository.to_owned();
        self.aside(repository, move |all, _| Done::Begun {
            request,
            merge: all
                .put_together(&of, &asked.worktrees, asked.close, asked.delete_branches)
                .map(|merge| {
                    Box::new(Merge {
                        carry,
                        asked_from,
                        ..merge
                    })
                }),
            start: asked.start,
        })?;
        self.merges.begun.push(repository.to_owned());
        Ok(())
    }

    pub(super) fn give_up(&mut self, request: Request, repository: &str) {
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
        let folder = one.merge.folder.clone();
        if one.merge.step == Step::Reviewing {
            one.merge.step = Step::Passed;
        }
        self.leave_the_repair(&folder);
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

    pub(super) fn agree(&mut self, request: Request, repository: &str, head: &str) {
        // What was asked until now stops it no more.
        let next_question = self.questions.next_number();
        let unanswered = self.unanswered_in_the_merge(repository);
        let known = self.merges.of(repository);
        // The user does not have to wait for the review of a repair.
        let can_be = |one: &&mut UnderWay| {
            !one.busy && matches!(one.merge.step, Step::Passed | Step::Reviewing)
        };
        let one = known.filter(can_be);
        let Some(one) = one.filter(|one| one.merge.tested == head) else {
            let why = "it is not what it was any more: look at it again";
            self.fail(request, ErrorCode::Failed, why);
            return;
        };
        one.merge.step = Step::Merging;
        one.merge.ask.clear();
        one.merge.asked_from = Some(next_question);
        one.merge.carry.unanswered.extend(unanswered);
        let folder = one.merge.folder.clone();
        if let Some(kept) = &mut one.merge.review
            && !kept.review.is_over()
        {
            kept.review.step = ReviewStep::Void("you did not wait for it".to_owned());
        }
        // Put together again, it holds them again: they are not asked twice.
        one.merge.carry.seen.push(head.to_owned());
        one.merge.forget_leaks();
        self.leave_the_repair(&folder);
        self.reply(request, ServerReply::Ok);
        self.bring_forward(repository, true);
    }

    pub(super) fn repair(&mut self, request: Request, repository: &str, start: StartSession) {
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
            to_its_agent: false,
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

    /// Joins the main branch of a paired computer to the one of a repository,
    /// as the user asked (ADR 0053).
    pub(super) fn join_main(
        &mut self,
        request: Request,
        repository: String,
        computer: String,
        start: StartSession,
    ) {
        let why = if self.quitting.is_some() {
            Some("the daemon was asked to stop every session and to stop".to_owned())
        } else if self.merges.has(&repository) {
            Some(format!("something is being merged in {repository} already"))
        } else {
            None
        };
        if let Some(why) = why {
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        let refresher = self.mains.refresher();
        let of = repository.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                // What it has now, if it answers.
                refresher.wait();
                let joining = repositories.join(&of, &computer);
                let _ = events.send(Event::Joined {
                    request,
                    repository: of,
                    computer,
                    start,
                    joining,
                });
            });
        match spawned {
            // Nothing else is merged there meanwhile.
            Ok(_) => self.merges.begun.push(repository),
            Err(error) => {
                let why = format!("failed to start a thread to join main branches: {error}");
                self.fail(request, ErrorCode::Failed, why);
            }
        }
    }

    pub(super) fn take_joined(
        &mut self,
        request: Request,
        repository: &str,
        computer: &str,
        start: StartSession,
        joining: Result<Joining, ErrorReply>,
    ) {
        self.merges.begun.retain(|begun| begun != repository);
        let done = match joining {
            Err(error) => {
                self.reply(request, ServerReply::Error(error));
                return;
            }
            Ok(Joining::Conflict {
                repository,
                branch,
                reference,
                files,
            }) => {
                let agent = Agent::Claude;
                let message =
                    Agent::asked_to_join(&branch, computer, &reference, &files, &self.program);
                let create = CreateSession {
                    args: agent.first_request("", "", &message),
                    agent: agent.name().to_owned(),
                    worktree: Some(InWorktree {
                        repository,
                        branch: join_branch(computer),
                        base: String::new(),
                    }),
                    ..with(start)
                };
                self.create(request, create, true);
                return;
            }
            Ok(Joining::Apart(merge)) => {
                let repository = merge.repository.clone();
                self.merges.under_way.push(UnderWay {
                    merge: *merge,
                    busy: false,
                    start,
                    reading: None,
                });
                self.run_the_tests(&repository, true);
                self.reply(request, ServerReply::Ok);
                return;
            }
            Ok(Joining::Nothing) => "There is nothing to join: everything it has is here already.",
            Ok(Joining::Forward) => {
                self.brought_forward(repository.to_owned());
                "It was brought forward: nothing had to be merged."
            }
            Ok(Joining::Untested) => {
                self.brought_forward(repository.to_owned());
                "Both are joined by a merge commit. No test ran: the repository has no \
                 .gypaete/check, which says how it is tested."
            }
        };
        self.reply(request, ServerReply::Note(done.to_owned()));
    }

    /// Takes in that the agent in the folder of a merge is done, if
    /// `directory` is in one. Returns whether it is.
    pub(super) fn said_repaired(
        &mut self,
        request: Request,
        directory: &str,
        answers: &[PointAnswer],
    ) -> bool {
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let directory = real(Path::new(directory));
        let mut all = self.merges.under_way.iter_mut();
        let Some(one) = all.find(|one| directory.starts_with(real(&one.merge.folder))) else {
            return false;
        };
        let can_be = matches!(
            one.merge.step,
            Step::Failed | Step::Repairing | Step::Reviewing | Step::Passed
        );
        if one.busy || !can_be {
            let why = "the tests run here already, or what they passed is being merged: wait for \
                       what comes of it";
            self.fail(request, ErrorCode::Failed, why);
            return true;
        }
        let repository = one.merge.repository.clone();
        let folder = one.merge.folder.clone();
        let answers = answers.to_vec();
        self.hold_the_review(&folder, true);
        self.go_on(&repository, move |all, _, merge| Done::Repaired {
            request,
            answers,
            done: all.repaired(merge),
        });
        true
    }

    // ------------------------------------------------------- What was done

    pub(super) fn take_together(&mut self, repository: &str, done: Done) {
        if let Done::Checked(checked) = done {
            self.take_checked(repository, checked);
            return;
        }
        if let Done::Begun {
            request,
            start,
            merge,
        } = done
        {
            self.merges.begun.retain(|begun| begun != repository);
            // A set that went by itself is a merge now, or is over.
            let following = self.merges.following.remove(repository);
            let going = following
                .map(|following| following.going)
                .unwrap_or_default();
            if !going.is_empty() {
                self.merges
                    .carried
                    .retain(|carried| carried.repository != repository);
                self.updates.carry(repository, Vec::new());
                if let Err(error) = &merge {
                    for agreed in &going {
                        let why = error.message.clone();
                        (self.updates).keep_back(repository, &agreed.name, &agreed.head, why);
                    }
                }
                self.merges.keep();
            }
            let why = merge.as_ref().err().map(|error| error.message.clone());
            let by_auto = self.put_together_for_auto(repository, request, why.as_deref());
            match merge {
                Ok(merge) => {
                    self.merges.under_way.push(UnderWay {
                        merge: Merge { by_auto, ..*merge },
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
            Done::Forward {
                outcome,
                agreed,
                leaks,
            } => {
                // What the user agreed to was looked at before.
                if !agreed {
                    one.merge.leaks = leaks.found;
                    one.merge.more_leaks = leaks.more;
                    one.merge.looked = leaks.looked;
                    one.merge.trouble = leaks.trouble;
                }
                self.take_outcome(repository, outcome, agreed);
            }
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
            Done::Removed { left, would_go } => {
                let merged = MergedTogether {
                    repository: repository.to_owned(),
                    base: one.merge.branch.clone(),
                    names: (one.merge.members.iter())
                        .map(|member| member.about.name.clone())
                        .collect(),
                    left,
                    round: one.merge.carry.round,
                    resolved: one.merge.carry.resolved.clone(),
                    would_go,
                    looked: one.merge.looked,
                    trouble: one.merge.trouble.clone(),
                };
                // Those that conflicted go next, once their agents resolved
                // it, if the user agreed to it (ADR 0056).
                let carry = &one.merge.carry;
                let carried = (!carry.then.is_empty() && carry.round < ROUNDS).then(|| Carried {
                    repository: repository.to_owned(),
                    carry: Carry {
                        then: carry.then.clone(),
                        round: carry.round,
                        resolved: Vec::new(),
                        asked_to_fix: carry.asked_to_fix.clone(),
                        unanswered: carry.unanswered.clone(),
                        seen: carry.seen.clone(),
                    },
                    close: one.merge.close.clone(),
                    delete_branches: one.merge.delete_branches,
                });
                let start = one.start.clone();
                self.forget_merge(repository);
                self.merged_for_auto(repository, &merged.names);
                self.announce(&ServerEvent::MergedTogether(merged), Vec::new());
                if let Some(carried) = carried {
                    let names = carried.carry.then.iter().map(|agreed| agreed.name.clone());
                    self.updates.carry(repository, names.collect());
                    self.merges.carried.push(carried);
                    // What is listed before what made them late tells
                    // nothing.
                    let ticket = self.next_ticket.load(Ordering::Relaxed);
                    let following = Following {
                        start,
                        ticket,
                        ..Following::default()
                    };
                    (self.merges.following).insert(repository.to_owned(), following);
                    self.merges.keep();
                }
                // Those that were left out are late now, and it is once for
                // all that was merged.
                self.listed_next_for_auto(repository);
                self.list_to_update(repository.to_owned(), Listing::MergedTogether);
            }
            Done::Checked(_) => {}
            Done::GivenUp { request, done } => match done {
                Ok(()) => {
                    self.forget_merge(repository);
                    self.merge_given_up(repository);
                    self.reply(request, ServerReply::Ok);
                }
                Err(error) => {
                    self.reply(request, ServerReply::Error(error));
                    self.tell_merges();
                }
            },
            Done::Planned(planned) => self.review_the_repair(repository, planned),
            Done::Repaired {
                request,
                answers,
                done,
            } => match done {
                Ok((repaired, comparison)) => {
                    one.merge.tested = repaired.head;
                    one.merge.repairs = repaired.commits;
                    if let Some(kept) = &mut one.merge.review
                        && kept.review.verdict.is_some()
                    {
                        kept.review.verdict = Some(kept.answered_verdict(&answers));
                    }
                    let folder = one.merge.folder.clone();
                    self.leave_the_repair(&folder);
                    self.reply(request, ServerReply::Comparison(comparison));
                    self.run_the_tests(repository, false);
                }
                Err(error) => {
                    let folder = one.merge.folder.clone();
                    self.hold_the_review(&folder, false);
                    self.reply(request, ServerReply::Error(error));
                }
            },
        }
    }

    // ------------------------------------------------ The review of a repair

    /// Has what an agent repaired read by another one before the user is
    /// asked (ADR 0058), unless it was read already. Returns whether it is.
    fn plan_the_review(&mut self, repository: &str) -> bool {
        let Some(one) = self.merges.of(repository) else {
            return false;
        };
        let merge = &mut one.merge;
        let was_read = (merge.review.as_ref())
            .is_some_and(|kept| kept.review.is_over() && kept.review.head == merge.tested);
        if merge.repairs == 0 || was_read || merge.agent.is_none() || self.quitting.is_some() {
            return false;
        }
        merge.step = Step::Reviewing;
        self.go_on(repository, |all, _, merge| {
            let read = merge.review.as_ref().map(Reviewed::read_last);
            Done::Planned(all.plan_of_repair(merge, read).map(Box::new))
        });
        true
    }

    fn review_the_repair(&mut self, repository: &str, planned: Option<Box<(Plan, Since)>>) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        let merge = &mut one.merge;
        let Some((plan, done)) = planned.map(|planned| *planned) else {
            // Its work is not reviewed: the user reads it.
            merge.step = Step::Passed;
            self.tell_merges();
            return;
        };
        match reviews::next(merge.review.as_ref(), &[], done, "") {
            Next::Keep(kept) => {
                merge.review = Some(*kept);
                merge.step = Step::Passed;
                self.tell_merges();
            }
            Next::Begin {
                round,
                since,
                earlier,
                ..
            } => {
                let kept = Reviewed {
                    review: Review {
                        step: ReviewStep::Running,
                        round,
                        head: merge.tested.clone(),
                        since_unix_ms: super::now_ms(),
                        ..Review::default()
                    },
                    author: merge.agent.clone(),
                    since,
                    earlier,
                    ..Reviewed::default()
                };
                let merge = merge.clone();
                self.review_a_repair(&merge, kept, &plan);
            }
        }
    }

    /// Takes note of where the review of a repair is: its points go back to
    /// the agent that repaired, and the user is asked once it is over.
    pub(super) fn repair_reviewed(&mut self, repository: &str, kept: Reviewed) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        if matches!(one.merge.step, Step::Reviewing | Step::Repairing) {
            one.merge.step = match kept.review.step {
                ReviewStep::Running => Step::Reviewing,
                ReviewStep::Returned => Step::Repairing,
                ReviewStep::Over | ReviewStep::Void(_) => Step::Passed,
            };
        }
        one.merge.review = Some(kept);
        self.tell_merges();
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
            Outcome::CanBe => {
                merge.step = Step::Passed;
                if self.plan_the_review(repository) {
                    return;
                }
            }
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
        let is_dropped = !agreed && self.autos.drops(repository);
        let known = self.merges.of(repository);
        if is_dropped {
            if let Some(one) = known {
                one.merge.step = Step::Stopped;
                STOPPED.clone_into(&mut one.merge.failure);
            }
            self.tell_merges();
            return;
        }
        let env = known.map_or_else(Vec::new, |one| one.start.env.clone());
        let dropped = self.autos.dropped();
        self.go_on(repository, move |all, _, merge| {
            // Nothing moves that the user did not have in front of them, nor
            // what they would perhaps not have leave this computer.
            let leaks = if agreed {
                Leaks::default()
            } else {
                all.leaks_of_merge(merge, &env)
            };
            // Auto-mode may have been stopped while they were looked for.
            if !agreed && is_in(&dropped, &merge.repository) {
                return Done::Forward {
                    outcome: Outcome::Over(STOPPED.to_owned()),
                    agreed,
                    leaks,
                };
            }
            let is_to_ask = merge.repairs > 0 || !merge.ask.is_empty() || !leaks.found.is_empty();
            Done::Forward {
                outcome: all.bring_forward(merge, !agreed && is_to_ask),
                agreed,
                leaks,
            }
        });
    }

    fn remove_merged(&mut self, repository: &str) {
        let asked = self.asked_in_the_merge(repository);
        self.go_on(repository, move |all, events, merge| {
            // Before what is known of them goes with them.
            let would_go = all.note_merged_together(merge, &asked);
            Done::Removed {
                left: all.remove_merged(
                    merge,
                    || what_runs(events),
                    |sessions| close_and_wait(events, sessions),
                ),
                would_go,
            }
        });
    }

    // ---------------------------------------------------------- Questions

    /// The worktrees of the merge under way in a repository, by their names,
    /// with the folder where they are put together. The main branch of
    /// another computer asks nothing.
    fn worktrees_of_the_merge(&self, repository: &str) -> Option<(&Merge, Vec<&str>)> {
        let mut all = self.merges.under_way.iter();
        let merge = &all.find(|one| one.merge.repository == repository)?.merge;
        let members = merge.members.iter();
        let names = members
            .filter(|member| member.computer.is_empty())
            .map(|member| member.about.name.as_str())
            .chain([gypaete_proto::local::MERGING_FOLDER])
            .collect();
        Some((merge, names))
    }

    /// Why the user is asked before a merge moves the main branch: something
    /// was asked from one of its worktrees since they agreed, and its agent
    /// has not had the answer. Once it has, nothing stops (ADR 0068).
    pub(super) fn asked_meanwhile(&self, repository: &str) -> Option<String> {
        let (merge, names) = self.worktrees_of_the_merge(repository)?;
        names.into_iter().find_map(|name| {
            let known = &merge.carry.unanswered;
            let question = (self.questions).that_stops(repository, name, known)?;
            let who = match name {
                gypaete_proto::local::MERGING_FOLDER => "the agent that repaired",
                name => name,
            };
            Some(format!(
                "{who} asked you something meanwhile: {}",
                question.title
            ))
        })
    }

    /// The questions that are not answered in the worktrees of a merge.
    fn unanswered_in_the_merge(&self, repository: &str) -> Vec<u64> {
        let of = self.worktrees_of_the_merge(repository);
        let names = of.map(|(_, names)| names).unwrap_or_default();
        let ids = names.into_iter().flat_map(|name| {
            let questions = self.questions.unanswered(repository, name).into_iter();
            questions.map(|question| question.id)
        });
        ids.collect()
    }

    /// The worktrees of a merge where something was not answered when the
    /// user agreed, or was asked since.
    fn asked_in_the_merge(&self, repository: &str) -> Vec<String> {
        let Some((merge, names)) = self.worktrees_of_the_merge(repository) else {
            return Vec::new();
        };
        let known = &merge.carry.unanswered;
        names
            .into_iter()
            .filter(|name| {
                let since = merge.asked_from;
                (self.questions).had_to_answer(repository, name, known, since)
            })
            .map(str::to_owned)
            .collect()
    }

    // ----------------------------------------------------------- Sessions

    /// Runs the script of the repository in the folder of a merge, which was
    /// just made if it is to be `set_up`.
    fn run_the_tests(&mut self, repository: &str, set_up: bool) {
        let request = self.merges.own_request();
        let is_dropped = self.autos.drops(repository);
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        if is_dropped {
            one.merge.step = Step::Stopped;
            STOPPED.clone_into(&mut one.merge.failure);
            self.tell_merges();
            return;
        }
        one.merge.step = Step::Testing;
        one.merge.failure.clear();
        one.merge.forget_leaks();
        let before = one.merge.tests.take();
        let (folder, root) = (one.merge.folder.clone(), one.merge.root.clone());
        let start = one.start.clone();
        if let Some(before) = before {
            self.close(&before);
        }
        // Everything was asked to stop: the next daemon runs them.
        if self.quitting.is_none() {
            let started =
                self.start_the_tests(request, repository, [&folder, &root], start, set_up);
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
        repository: &str,
        [folder, root]: [&Path; 2],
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
        let setup = self.repositories.file_of(repository, root, SETUP_SCRIPT);
        let check = self.repositories.file_of(repository, root, CHECK_SCRIPT);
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
                        program: Some(check.into_os_string()),
                        args: Vec::new(),
                        cwd: Some(folder.to_owned()),
                        env: self.session_env(&id),
                    },
                    size: start.size,
                    cell_pixels: start.cell_pixels,
                    emulator: emulator(start.palette),
                    build: String::new(),
                    terminal_file: self.records.terminal_file(&id),
                    conversation: None,
                },
                env: environ(start.env),
            },
            agent: None,
            agent_dir,
            worktree: None,
            topic: String::new(),
            conversation: None,
            setup: (set_up && setup.is_file()).then_some(setup),
            fresh: false,
            again: None,
            link: self.next_link(),
            launcher: Arc::clone(&self.launcher),
            repositories: Arc::clone(&self.repositories),
            // It runs where something is already.
            refresher: Refresher::default(),
            program: self.program.clone(),
        };
        let pending = Pending {
            cwd: folder.to_string_lossy().into_owned(),
            branch: None,
            topic: String::new(),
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
                let had_points = (one.merge.review.as_ref())
                    .is_some_and(|kept| kept.review.step == ReviewStep::Returned);
                if had_points {
                    // The tests passed: only its points are left.
                    let folder = one.merge.folder.clone();
                    self.end_the_review_of(&folder);
                    // Nothing follows it any more when giving the merge up
                    // failed.
                    if let Some(one) = self.merges.of(&repository)
                        && one.merge.step == Step::Repairing
                    {
                        one.merge.step = Step::Passed;
                        if let Some(kept) = &mut one.merge.review {
                            kept.review.step = ReviewStep::Over;
                        }
                        self.tell_merges();
                    }
                    continue;
                }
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
        // It was not there when the user agreed: they are asked again rather
        // than main brought forward.
        let asked = self.asked_meanwhile(repository);
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        if code == Some(0) {
            if let Some(asked) = asked.filter(|_| one.merge.ask.is_empty()) {
                one.merge.ask = asked;
            }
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
        // The one worktree of a set that went by itself: its agent is asked,
        // once (ADR 0056).
        let for_its_agent = self.merges.of(repository).is_some_and(|one| {
            let merge = &one.merge;
            let [member] = &merge.members[..] else {
                return false;
            };
            merge.carry.round > 0 && !merge.carry.asked_to_fix.contains(&member.about.name)
        });
        if for_its_agent {
            let subscription = self.next_subscription;
            let request = self.merges.own_request();
            if let Some(one) = self.merges.of(repository) {
                one.busy = true;
                one.reading = Some(Reading {
                    subscription,
                    screen: Snapshot::default(),
                    request,
                    start: one.start.clone(),
                    to_its_agent: true,
                });
                self.next_subscription += 1;
                if let Some(tests) = one.merge.tests.clone() {
                    self.send_to_host(&tests, HostRequest::NextFrame { subscription });
                }
            }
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
        if reading.to_its_agent {
            self.ask_its_agent(repository, reading, printed);
            return;
        }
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
            &(self.repositories).file_of(repository, &merge.root, CHECK_SCRIPT),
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

    /// Has the agent of the one worktree of a set that went by itself repair
    /// what failed the check, in its worktree, and gives the merge up: main
    /// did not move (ADR 0056). What it repairs is read by the user.
    fn ask_its_agent(&mut self, repository: &str, reading: Reading, printed: &str) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        let merge = one.merge.clone();
        if let Some(tests) = &merge.tests {
            let subscription = reading.subscription;
            self.send_to_host(tests, HostRequest::Unsubscribe { subscription });
        }
        let Some(member) = merge.members.first() else {
            return;
        };
        let name = &member.about.name;
        let message = Agent::asked_to_fix_the_check(
            &member.about.branch,
            &merge.branch,
            &(self.repositories).file_of(repository, &merge.root, CHECK_SCRIPT),
            &merge.failure,
            printed,
            &self.program,
        );
        let agent = self
            .listed()
            .into_iter()
            .filter(|session| {
                session.repository == repository
                    && session.worktree == *name
                    && session.agent == Agent::Claude.name()
                    && session.exit.is_none()
                    && !session.stopped
                    && !session.is_reviewer()
            })
            .max_by_key(|session| session.status_unix_ms);
        let why = match agent {
            Some(agent) => {
                self.messages.post(&agent.id, Topic::Repair, &message);
                format!(
                    "the check failed once it was put together with {}: its agent was asked to \
                     repair it",
                    merge.branch
                )
            }
            None => format!(
                "the check failed once it was put together with {}: {}",
                merge.branch, merge.failure
            ),
        };
        self.updates.keep_back(repository, name, &member.head, why);
        if let Some(one) = self.merges.of(repository) {
            one.merge.carry.then.clear();
            one.merge.carry.asked_to_fix.push(name.clone());
        }
        let request = reading.request;
        self.go_on(repository, move |all, events, merge| {
            let done = all.remove_folder(
                merge,
                || what_runs(events),
                |sessions| close_and_wait(events, sessions),
            );
            Done::GivenUp { request, done }
        });
    }

    // ------------------------------------------- Sets that go by themselves

    /// What went on by itself in a repository is over (ADR 0056): those that
    /// are left are ready or late as usual.
    pub(super) fn end_the_set(&mut self, repository: &str) {
        let was = self.merges.carried.len();
        self.merges
            .carried
            .retain(|carried| carried.repository != repository);
        self.merges.following.remove(repository);
        if self.merges.carried.len() != was {
            self.updates.carry(repository, Vec::new());
            self.merges.keep();
        }
    }

    /// Takes note of a listing of a repository where a set goes on by
    /// itself.
    pub(super) fn follow_the_set(
        &mut self,
        repository: &str,
        ticket: u64,
        listed: &[WorktreeInfo],
    ) {
        let is_followed =
            (self.merges.carried.iter()).any(|carried| carried.repository == repository);
        if !is_followed {
            return;
        }
        let following = self
            .merges
            .following
            .entry(repository.to_owned())
            .or_default();
        if let Some(restoring) = following.restoring {
            if ticket != restoring {
                return;
            }
            following.restoring = None;
        }
        if ticket >= following.ticket {
            following.ticket = ticket;
            listed.clone_into(&mut following.listed);
        }
    }

    /// Goes on with each set that goes by itself, once every agent of it
    /// answered: those that are ready again are looked at by git.
    pub(super) fn go_on_with_sets(&mut self) {
        if self.quitting.is_some() {
            return;
        }
        let repositories: Vec<String> = (self.merges.carried.iter())
            .map(|carried| carried.repository.clone())
            .collect();
        for repository in repositories {
            self.go_on_with_the_set(&repository);
        }
    }

    fn go_on_with_the_set(&mut self, repository: &str) {
        if self.merges.has(repository) {
            return;
        }
        let mut all = self.merges.carried.iter();
        let Some(carried) = all.find(|carried| carried.repository == repository) else {
            return;
        };
        let Some(following) = self.merges.following.get(repository) else {
            // Kept by a daemon that stopped: the next listing tells. Those
            // that are still late are asked again, as the line that asked
            // them went with that daemon.
            let ticket = self.next_ticket.load(Ordering::Relaxed);
            self.list_to_update(repository.to_owned(), super::Listing::MergedTogether);
            self.merges.following.insert(
                repository.to_owned(),
                Following {
                    ticket,
                    restoring: Some(ticket),
                    ..Following::default()
                },
            );
            return;
        };
        if following.checking || following.listed.is_empty() {
            return;
        }
        let mut ready = Vec::new();
        let mut stopped = Vec::new();
        for agreed in &carried.carry.then {
            let mut listed = following.listed.iter();
            let worktree =
                listed.find(|worktree| worktree.name == agreed.name && !worktree.missing);
            let readiness = worktree.and_then(|worktree| worktree.readiness.as_ref());
            match (worktree, readiness) {
                (Some(_), _) if self.updates.waits_for(repository, &agreed.name) => return,
                // An agent says that it is ready before its turn ends: what
                // it does until then would not be merged.
                (Some(_), _) if self.is_at_work(repository, &agreed.name) => return,
                (Some(worktree), Some(readiness)) if readiness.is_ready() => {
                    let known = &carried.carry.unanswered;
                    let stops = (self.questions).that_stops(repository, &agreed.name, known);
                    if let Some(question) = stops {
                        // The answer is on its way: its agent goes on with it.
                        if self.is_being_given(question) {
                            return;
                        }
                        let why = format!(
                            "its agent asked you something since you agreed: {}",
                            question.title
                        );
                        stopped.push((agreed.name.clone(), worktree.head.clone(), why));
                        continue;
                    }
                    let path = Path::new(&worktree.path);
                    match self.review_for_a_set(path, &worktree.head, &agreed.head) {
                        ForASet::Goes => ready.push((agreed.clone(), worktree.head.clone())),
                        // How it was resolved is being read (ADR 0058).
                        ForASet::Waits => return,
                        ForASet::Stops(why) => {
                            stopped.push((agreed.name.clone(), worktree.head.clone(), why));
                        }
                    }
                }
                // Gone, merged, or its agent stopped without saying that it
                // is ready: its line says so.
                _ => {}
            }
        }
        for (name, head, why) in stopped {
            self.updates.keep_back(repository, &name, &head, why);
        }
        if ready.is_empty() {
            self.end_the_set(repository);
            return;
        }
        let going: Vec<Agreed> = (ready.iter())
            .map(|(agreed, head)| Agreed {
                name: agreed.name.clone(),
                head: head.clone(),
            })
            .collect();
        if let Some(following) = self.merges.following.get_mut(repository) {
            following.checking = true;
            following.going = going;
        }
        let of = repository.to_owned();
        let begun = self.aside(repository, move |all, _| {
            Done::Checked(all.check_resolutions(&of, &ready))
        });
        if begun.is_err() {
            self.end_the_set(repository);
        }
    }

    /// Whether the answer to a question is held for an agent that runs, or
    /// was just written to it.
    pub(super) fn is_being_given(&self, question: &Question) -> bool {
        !question.is_open()
            && !question.step.is_over()
            && (question.to.as_ref())
                .and_then(|to| self.sessions.get(to))
                .is_some_and(|session| session.info.exit.is_none())
    }

    /// Whether an agent works in a worktree, or waits for the user there.
    pub(super) fn is_at_work(&self, repository: &str, name: &str) -> bool {
        self.listed().iter().any(|session| {
            session.repository == repository
                && session.worktree == name
                && session.exit.is_none()
                && !session.is_reviewer()
                && matches!(session.status, Status::Working | Status::Waiting)
        })
    }

    /// Takes what git told of the agents of a set: those that keep to the
    /// bounds and go together are put together, and checked.
    fn take_checked(
        &mut self,
        repository: &str,
        checked: Result<(Vec<Checked>, Combination), ErrorReply>,
    ) {
        let carried = self
            .merges
            .carried
            .iter()
            .find(|carried| carried.repository == repository)
            .cloned();
        let following = self.merges.following.get(repository);
        let (Some(carried), Some(following)) = (carried, following.filter(|it| it.checking)) else {
            return;
        };
        let start = following.start.clone();
        let (checked, combination) = match checked {
            Ok(checked) => checked,
            Err(error) => {
                let going = following.going.clone();
                for agreed in going {
                    let why = format!("git could not look at it: {}", error.message);
                    self.updates
                        .keep_back(repository, &agreed.name, &agreed.head, why);
                }
                self.end_the_set(repository);
                return;
            }
        };
        let mut going = Vec::new();
        let mut then = Vec::new();
        let mut resolved = Vec::new();
        for one in &checked {
            let files = match &one.resolved {
                Ok(files) => files,
                Err(why) => {
                    let why = why.clone();
                    self.updates
                        .keep_back(repository, &one.agreed.name, &one.head, why);
                    continue;
                }
            };
            let mut members = combination.members.iter();
            let member = members.find(|member| member.name == one.agreed.name);
            if member.is_some_and(|member| member.conflict.is_some()) {
                // It conflicts with another of the set: it goes after.
                then.push(one.agreed.clone());
                continue;
            }
            if !files.is_empty() {
                resolved.push(format!(
                    "{}: its agent resolved {}",
                    one.agreed.name,
                    files.join(", ")
                ));
            }
            going.push(Candidate {
                name: one.agreed.name.clone(),
                head: one.head.clone(),
            });
        }
        if going.is_empty() || !combination.has_check {
            self.end_the_set(repository);
            return;
        }
        if let Some(following) = self.merges.following.get_mut(repository) {
            following.going = (going.iter())
                .map(|candidate| Agreed {
                    name: candidate.name.clone(),
                    head: candidate.head.clone(),
                })
                .collect();
        }
        let asked = MergeTogether {
            worktrees: going,
            close: carried.close.clone(),
            delete_branches: carried.delete_branches,
            start,
            then: Vec::new(),
            unanswered: Vec::new(),
            seen: Vec::new(),
        };
        let carry = Carry {
            then,
            round: carried.carry.round + 1,
            resolved,
            asked_to_fix: carried.carry.asked_to_fix.clone(),
            unanswered: carried.carry.unanswered.clone(),
            seen: carried.carry.seen.clone(),
        };
        let request = self.merges.own_request();
        if let Err(why) = self.put_together(request, repository, asked, carry) {
            let going = self.merges.following.get(repository);
            let going = going
                .map(|following| following.going.clone())
                .unwrap_or_default();
            for agreed in going {
                let why = why.clone();
                self.updates
                    .keep_back(repository, &agreed.name, &agreed.head, why);
            }
            self.end_the_set(repository);
        }
    }

    // -------------------------------------------------------- Starting up

    /// Goes on with what was under way when the last daemon stopped. Nothing
    /// is merged of what it did not see to its end: the user is asked.
    pub(super) fn take_merges_up(&mut self) {
        // Their agents are asked at once, as they were.
        for (repository, names) in self.merges.carried() {
            self.updates.carry(&repository, names);
        }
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
                (Step::Reviewing | Step::Repairing, _) => self.take_a_review_up(&repository),
                _ => {}
            }
        }
    }
}

impl Registry {
    /// Goes on with the review of a repair, as the last daemon left it.
    fn take_a_review_up(&mut self, repository: &str) {
        let Some(one) = self.merges.of(repository) else {
            return;
        };
        let merge = one.merge.clone();
        let step = merge.review.as_ref().map(|kept| kept.review.step.clone());
        match (merge.step, merge.review.clone(), step) {
            (Step::Reviewing, Some(kept), Some(ReviewStep::Running)) => {
                self.follow_a_repair(&merge, kept);
                self.find_the_reviewer_of(&merge.folder);
            }
            (Step::Repairing, Some(kept), Some(ReviewStep::Returned)) => {
                self.follow_a_repair(&merge, kept);
            }
            // It was about to begin.
            (Step::Reviewing, ..) => {
                if !self.plan_the_review(repository)
                    && let Some(one) = self.merges.of(repository)
                {
                    one.merge.step = Step::Passed;
                }
            }
            _ => {}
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
