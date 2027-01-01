//! The worktrees that were ready to be merged and that a merge made late,
//! and whose agents are asked to take in what the main working tree has now
//! (ADR 0033).
//!
//! In each repository they form a line. Only the agent of the first one is
//! asked: what the others would do is to be done again once that one is
//! merged. The first one keeps its place until it is merged, removed, or
//! left out; the others follow in the order the worktrees are listed in.
//!
//! Nothing is merged from here. This is kept in memory only: a daemon that
//! starts knows of no line, and the next merge, or the user, makes one.

use std::collections::HashMap;
use std::path::Path;

use gypaete_agents::Agent;
use gypaete_proto::{
    ErrorCode, ErrorReply, SessionId, SessionInfo, Status, Update, UpdateStep, WorktreeInfo,
};

use crate::messages::{Messages, Topic};

#[derive(Debug, Default)]
pub(crate) struct Updates {
    /// By the name of the repository. One that is empty is forgotten.
    lines: HashMap<String, Line>,
    /// The worktrees the user took out of a line, with the commit each had.
    /// They stay out until another commit is said to be ready there.
    left: Vec<(String, String, String)>,
    /// The repositories where worktrees are being merged at once: what an
    /// agent took in now would be to take in again after.
    held: Vec<String>,
    /// What was last told of each worktree in a line.
    told: Vec<(String, String, Update)>,
    /// Where the main working tree of each repository was last seen: the
    /// listing that told it, its branch and its commit.
    mains: HashMap<String, (u64, String, String)>,
    /// By repository, the worktrees whose agents are asked at once: they go
    /// together next (ADR 0056).
    at_once: HashMap<String, Vec<String>>,
    /// The worktrees that were not merged with the set they were in: the
    /// repository, the name, the commit and why.
    kept: Vec<(String, String, String, String)>,
}

/// Whether a listing comes after a merge.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Merged<'a> {
    No,
    /// One was asked for, of this worktree. It is known by what became of it.
    IfGone(&'a str),
    Yes,
}

#[derive(Debug, Default)]
struct Line {
    entries: Vec<Entry>,
    /// The worktrees as they were last listed, and by which listing.
    listed: Vec<WorktreeInfo>,
    ticket: u64,
}

#[derive(Debug)]
struct Entry {
    name: String,
    step: Step,
    /// The commit it had when its agent was last asked, once it was.
    asked_at: Option<String>,
    /// The session of the agent to ask, once it is chosen.
    session: Option<SessionId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// To be asked, when it is the first.
    Due,
    /// The message was written. `began` once the agent was seen at work.
    Asked { began: bool },
    /// The agent is at rest again: whether the worktree is ready is told by
    /// a listing that is not older than this one.
    Checked { from: u64 },
    /// It is at rest, and the worktree is not ready.
    Over,
    /// Ready again: it is for the user to merge.
    Ready,
}

impl Entry {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            step: Step::Due,
            asked_at: None,
            session: None,
        }
    }
}

/// Whether a worktree is still what was said to be ready, and lacks what the
/// main working tree has since, in a way its agent has to take in: it
/// conflicts, or the result cannot be tested apart (ADR 0057).
fn is_late(worktree: &WorktreeInfo) -> bool {
    worktree
        .readiness
        .as_ref()
        .is_some_and(|readiness| !readiness.is_merged() && !readiness.is_ready())
}

impl Updates {
    /// Nothing is in a line: there is nothing to go on with.
    pub(crate) fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.told.is_empty() && self.kept.is_empty()
    }

    /// The repositories to list again when something changed.
    pub(crate) fn repositories(&self) -> Vec<String> {
        self.lines.keys().cloned().collect()
    }

    /// Takes in a listing of the worktrees of a repository, the main working
    /// tree first. `ticket` numbers listings in the order they were begun.
    /// After something was `merged`, those it made late join the line.
    pub(crate) fn listed(&mut self, ticket: u64, worktrees: Vec<WorktreeInfo>, merged: Merged<'_>) {
        let Some(repository) = worktrees.first().map(|main| main.repository.clone()) else {
            return;
        };
        let was_merged = match merged {
            Merged::No => false,
            Merged::Yes => true,
            Merged::IfGone(name) => worktrees
                .iter()
                .find(|worktree| worktree.name == name)
                .is_none_or(|worktree| {
                    let readiness = worktree.readiness.as_ref();
                    readiness.is_some_and(gypaete_proto::Readiness::is_merged)
                }),
        };
        // What is said of one that was kept back holds until it has another
        // commit, or is merged.
        self.kept.retain(|(of, name, head, _)| {
            *of != repository
                || worktrees.iter().any(|worktree| {
                    worktree.name == *name
                        && worktree.head == *head
                        && !worktree
                            .readiness
                            .as_ref()
                            .is_some_and(gypaete_proto::Readiness::is_merged)
                })
        });
        if !was_merged && !self.lines.contains_key(&repository) {
            return;
        }
        let line = self.lines.entry(repository.clone()).or_default();
        line.take(ticket, worktrees);
        self.left.retain(|(of, name, head)| {
            *of != repository
                || line
                    .worktree(name)
                    .is_some_and(|worktree| worktree.readiness.is_none() || worktree.head == *head)
        });
        if was_merged {
            let is_left = |name: &str| {
                self.left
                    .iter()
                    .any(|(of, left, _)| *of == repository && left == name)
            };
            let late: Vec<Entry> = line
                .listed
                .iter()
                .filter(|worktree| is_late(worktree) && !line.has(&worktree.name))
                .filter(|worktree| !is_left(&worktree.name))
                .map(|worktree| Entry::new(&worktree.name))
                .collect();
            line.join(late);
        }
        line.end();
        self.lines.retain(|_, line| !line.entries.is_empty());
    }

    /// Takes note of where the main working tree of a repository is, from a
    /// listing numbered `ticket`, and returns whether it moved on since one
    /// that came before. Whoever moved it, with Gypaete or with git, the
    /// worktrees that it made late are then as after a merge (ADR 0057). One
    /// that went to another branch did not move on.
    pub(crate) fn has_main_moved(&mut self, ticket: u64, worktrees: &[WorktreeInfo]) -> bool {
        let Some(main) = worktrees.first().filter(|main| is_seen(main)) else {
            return false;
        };
        let seen = (ticket, main.branch.clone(), main.head.clone());
        let moved = match self.mains.get(&main.repository) {
            // A listing that was begun before the last one tells nothing.
            Some((before, ..)) if *before > ticket => return false,
            Some((_, branch, head)) => *branch == main.branch && *head != main.head,
            None => false,
        };
        self.mains.insert(main.repository.clone(), seen);
        moved
    }

    /// Takes in a listing that is not numbered, as one a client asked for.
    /// Where a main working tree was never seen, it is where this one says,
    /// until any numbered listing tells. Returns the repositories whose main
    /// working tree is not where it was last seen: they are to be listed
    /// again, for [`Self::has_main_moved`] to tell in order.
    pub(crate) fn seen_by_a_client(&mut self, worktrees: &[WorktreeInfo]) -> Vec<String> {
        let mains = worktrees
            .iter()
            .filter(|worktree| worktree.name.is_empty() && is_seen(worktree));
        let mut moved = Vec::new();
        for main in mains {
            match self.mains.get(&main.repository) {
                None => {
                    let seen = (0, main.branch.clone(), main.head.clone());
                    self.mains.insert(main.repository.clone(), seen);
                }
                Some((_, branch, head)) if *branch != main.branch || *head != main.head => {
                    moved.push(main.repository.clone());
                }
                Some(_) => {}
            }
        }
        moved
    }

    /// Nobody is asked anything in these repositories until told otherwise.
    /// What was asked already goes on.
    pub(crate) fn hold(&mut self, repositories: Vec<String>) {
        self.held = repositories;
    }

    /// Forgets a repository that is not known any more.
    pub(crate) fn forget(&mut self, repository: &str) {
        self.lines.remove(repository);
        self.at_once.remove(repository);
        self.kept.retain(|(of, ..)| of != repository);
        self.mains.remove(repository);
        self.left.retain(|(of, _, _)| of != repository);
    }

    /// Has the agent of a late worktree asked, as the user wants: at once
    /// when nobody else was, or in its turn.
    pub(crate) fn ask(
        &mut self,
        ticket: u64,
        worktrees: Vec<WorktreeInfo>,
        name: &str,
    ) -> Result<(), ErrorReply> {
        let known = worktrees.iter().find(|worktree| worktree.name == name);
        let Some(worktree) = known.filter(|_| !name.is_empty()) else {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                format!("there is no worktree {name}"),
            ));
        };
        let repository = worktree.repository.clone();
        let late = is_late(worktree);
        let line = self.lines.entry(repository.clone()).or_default();
        line.take(ticket, worktrees);
        if late && !line.has(name) {
            line.join(vec![Entry::new(name)]);
        }
        if let Some(place) = line.entries.iter().position(|entry| entry.name == name) {
            let entry = &mut line.entries[place];
            // An agent that is at it is not told twice.
            if matches!(entry.step, Step::Over | Step::Asked { began: false }) {
                entry.step = Step::Due;
            }
            line.bring_forward(place);
        } else {
            self.lines.retain(|_, line| !line.entries.is_empty());
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                format!(
                    "{name} is not a worktree that was ready and that has to take in what the \
                     main working tree has"
                ),
            ));
        }
        self.left
            .retain(|(of, left, _)| *of != repository || left != name);
        Ok(())
    }

    /// Takes a worktree out of the line of its repository, or all of them
    /// when `name` is empty.
    pub(crate) fn leave(&mut self, repository: &str, name: &str) {
        let Some(line) = self.lines.get_mut(repository) else {
            return;
        };
        let (out, stay) = std::mem::take(&mut line.entries)
            .into_iter()
            .partition(|entry| name.is_empty() || entry.name == name);
        line.entries = stay;
        for entry in out {
            // The commit that was said to be ready: its agent may have made
            // others since it was asked.
            let listed = line.worktree(&entry.name);
            let head = entry
                .asked_at
                .or_else(|| Some(listed?.head.clone()))
                .unwrap_or_default();
            self.left.push((repository.to_owned(), entry.name, head));
        }
        line.end();
        self.lines.retain(|_, line| !line.entries.is_empty());
    }

    /// The message for the agent of this session was written.
    pub(crate) fn written(&mut self, session: &SessionId) {
        for (repository, line) in &mut self.lines {
            let at_once = self.at_once.get(repository);
            for (place, entry) in line.entries.iter_mut().enumerate() {
                let is_asked =
                    place == 0 || at_once.is_some_and(|names| names.contains(&entry.name));
                if !is_asked || entry.session.as_ref() != Some(session) || entry.step != Step::Due {
                    continue;
                }
                let listed = line
                    .listed
                    .iter()
                    .find(|worktree| worktree.name == entry.name);
                entry.step = Step::Asked { began: false };
                entry.asked_at = Some(
                    listed
                        .map(|worktree| worktree.head.clone())
                        .unwrap_or_default(),
                );
            }
        }
    }

    /// Goes on with the first of each line, and with those that are asked at
    /// once (ADR 0056), given the sessions as they are: has its message held
    /// for its agent, and notes when the agent is done. `next_ticket` is that
    /// of the next listing. Returns the repositories to list, to know whether
    /// the worktree is ready.
    pub(crate) fn settle(
        &mut self,
        sessions: &[SessionInfo],
        messages: &mut Messages,
        program: &Path,
        next_ticket: u64,
    ) -> Vec<String> {
        let mut to_list = Vec::new();
        let mut to_ask = Vec::new();
        for (repository, line) in &mut self.lines {
            let base = line.listed.first().map(|main| main.branch.clone());
            let base = base.filter(|base| !base.is_empty());
            let base = base.as_deref().unwrap_or("the main branch");
            let at_once = self.at_once.get(repository);
            let listed = &line.listed;
            for (place, entry) in line.entries.iter_mut().enumerate() {
                let in_a_set = at_once.is_some_and(|names| names.contains(&entry.name));
                if place > 0 && !in_a_set {
                    continue;
                }
                let worktree = listed.iter().find(|worktree| worktree.name == entry.name);
                let Some(worktree) = worktree else {
                    continue;
                };
                let running = entry.session.as_ref().and_then(|id| {
                    let mut sessions = sessions.iter();
                    sessions.find(|session| session.id == *id && !session.stopped)
                });
                if let Step::Asked { began } = entry.step {
                    match running {
                        // Whatever became of the message, it is asked again
                        // once there is an agent to ask.
                        None => entry.step = Step::Due,
                        Some(session) => match session.status {
                            Status::Working | Status::Waiting => {
                                entry.step = Step::Asked { began: true };
                            }
                            _ if began => {
                                entry.step = Step::Checked { from: next_ticket };
                                to_list.push(repository.clone());
                            }
                            _ => {}
                        },
                    }
                }
                if entry.step == Step::Due && !self.held.contains(repository) {
                    let chosen = agent_of(worktree, entry.session.as_ref(), sessions);
                    if chosen != entry.session || !entry.is_posted(messages) {
                        entry.session = chosen;
                        if let Some(session) = &entry.session {
                            let text = if in_a_set {
                                Agent::asked_to_update_in_a_set(&worktree.branch, base, program)
                            } else {
                                Agent::asked_to_update(&worktree.branch, base, program)
                            };
                            messages.post(session, Topic::Update, &text);
                        }
                    }
                    to_ask.extend(entry.session.clone());
                }
            }
        }
        // Whatever took the others out of the line, or out of its first place:
        // what was not written is not to be any more.
        messages.keep_only(Topic::Update, &to_ask);
        to_list.dedup();
        to_list
    }

    /// Takes note of what is to be said of each worktree in a line, and
    /// returns whether it is something else than before.
    pub(crate) fn describe(&mut self, sessions: &[SessionInfo], messages: &Messages) -> bool {
        let mut told = Vec::new();
        for (repository, line) in &self.lines {
            let at_once = self.at_once.get(repository);
            for (place, entry) in line.entries.iter().enumerate() {
                let in_a_set = at_once.is_some_and(|names| names.contains(&entry.name));
                let step = match place.checked_sub(1) {
                    Some(before) if !in_a_set => {
                        let before = &line.entries[before].name;
                        let branch = line.worktree(before).map(|before| before.branch.clone());
                        let branch = branch.filter(|branch| !branch.is_empty());
                        Some(UpdateStep::After(branch.unwrap_or_else(|| before.clone())))
                    }
                    _ if entry.step == Step::Due && self.held.contains(repository) => Some(
                        UpdateStep::Held("after the merge that is under way".to_owned()),
                    ),
                    _ => entry.described(repository, sessions, messages),
                };
                if let Some(step) = step {
                    let update = Update {
                        step,
                        session: entry.session.clone(),
                    };
                    told.push((repository.clone(), entry.name.clone(), update));
                }
            }
        }
        for (repository, name, _, why) in &self.kept {
            let update = Update {
                step: UpdateStep::Kept(why.clone()),
                session: None,
            };
            told.push((repository.clone(), name.clone(), update));
        }
        told.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let changed = told != self.told;
        self.told = told;
        changed
    }

    /// Asks the agents of these worktrees of a repository at once, rather than
    /// one after the other: they go together next (ADR 0056). None, and it is
    /// one at a time again.
    pub(crate) fn carry(&mut self, repository: &str, names: Vec<String>) {
        if names.is_empty() {
            self.at_once.remove(repository);
        } else {
            self.at_once.insert(repository.to_owned(), names);
        }
    }

    /// Whether the agent of a worktree is asked to update it, or is to be,
    /// and has not answered yet. One that has no agent to ask, once the line
    /// was settled, waits for nothing.
    pub(crate) fn waits_for(&self, repository: &str, name: &str) -> bool {
        let Some(line) = self.lines.get(repository) else {
            return false;
        };
        let mut entries = line.entries.iter();
        entries.any(|entry| {
            entry.name == name
                && match entry.step {
                    Step::Due => entry.session.is_some(),
                    Step::Asked { .. } | Step::Checked { .. } => true,
                    Step::Over | Step::Ready => false,
                }
        })
    }

    /// Says on the line of a worktree, at `head`, why it was not merged with
    /// the others, until it has another commit.
    pub(crate) fn keep_back(&mut self, repository: &str, name: &str, head: &str, why: String) {
        self.kept
            .retain(|(of, kept, _, _)| of != repository || kept != name);
        self.kept
            .push((repository.to_owned(), name.to_owned(), head.to_owned(), why));
    }

    /// What was last noted of a worktree.
    pub(crate) fn of(&self, repository: &str, name: &str) -> Option<Update> {
        self.told
            .iter()
            .find(|(of, told, _)| of == repository && told == name)
            .map(|(_, _, update)| update.clone())
    }
}

impl Line {
    fn worktree(&self, name: &str) -> Option<&WorktreeInfo> {
        self.listed.iter().find(|worktree| worktree.name == name)
    }

    fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    /// Has the line follow a listing. One that was begun earlier can arrive
    /// later: it tells nothing then.
    fn take(&mut self, ticket: u64, worktrees: Vec<WorktreeInfo>) {
        if ticket < self.ticket {
            return;
        }
        self.ticket = ticket;
        self.listed = worktrees;
        let listed = &self.listed;
        let mut place = 0;
        self.entries.retain_mut(|entry| {
            let worktree = listed.iter().find(|worktree| worktree.name == entry.name);
            let Some(worktree) = worktree.filter(|worktree| !worktree.missing) else {
                return false;
            };
            let stays = match &worktree.readiness {
                Some(readiness) if readiness.is_merged() => false,
                Some(readiness) if readiness.is_ready() => {
                    entry.step = Step::Ready;
                    // One that did it by itself needs no turn.
                    place == 0
                }
                Some(_) => {
                    // It was made ready, and is late again.
                    let moved = entry
                        .asked_at
                        .as_ref()
                        .is_some_and(|head| *head != worktree.head);
                    if entry.step == Step::Ready || moved {
                        entry.step = Step::Due;
                        entry.asked_at = None;
                    } else if matches!(entry.step, Step::Checked { from } if ticket >= from) {
                        entry.step = Step::Over;
                    }
                    true
                }
                // Not what was said to be ready any more: its agent is at
                // it, or else it is out of what this is about.
                None => {
                    if matches!(entry.step, Step::Checked { from } if ticket >= from) {
                        entry.step = Step::Over;
                    }
                    entry.asked_at.is_some() && entry.step != Step::Ready
                }
            };
            place += usize::from(stays);
            stays
        });
    }

    /// Adds entries. The first of the line stays the first, and the others
    /// are in the order they are listed in.
    fn join(&mut self, entries: Vec<Entry>) {
        let kept = usize::from(!self.entries.is_empty());
        self.entries.extend(entries);
        let listed = &self.listed;
        self.entries[kept..].sort_by_key(|entry| {
            listed
                .iter()
                .position(|worktree| worktree.name == entry.name)
        });
    }

    /// Makes an entry the first, unless what the first was asked, or did,
    /// would be to do again.
    fn bring_forward(&mut self, place: usize) {
        let first_goes_on = self.entries.first().is_some_and(|first| {
            matches!(
                first.step,
                Step::Asked { .. } | Step::Checked { .. } | Step::Ready
            )
        });
        if !first_goes_on {
            let entry = self.entries.remove(place);
            self.entries.insert(0, entry);
        }
    }

    /// Forgets the last one when it is ready: nobody waits for it.
    fn end(&mut self) {
        if matches!(&self.entries[..], [only] if only.step == Step::Ready) {
            self.entries.clear();
        }
    }
}

impl Entry {
    fn is_posted(&self, messages: &Messages) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| messages.holds(session, Topic::Update))
    }

    /// What is to be said of the first of a line. Nothing of one that is
    /// ready: that is said already.
    fn described(
        &self,
        repository: &str,
        sessions: &[SessionInfo],
        messages: &Messages,
    ) -> Option<UpdateStep> {
        let blocked = |why: &str| Some(UpdateStep::Blocked(why.to_owned()));
        match self.step {
            Step::Ready => None,
            Step::Asked { .. } | Step::Checked { .. } => Some(UpdateStep::Asked),
            Step::Over => blocked("its agent stopped without saying that it is ready"),
            Step::Due => {
                let Some(id) = &self.session else {
                    let another = sessions.iter().any(|session| {
                        is_in(session, repository, &self.name) && !session.agent.is_empty()
                    });
                    return blocked(if another {
                        "only Claude Code can be asked so far"
                    } else {
                        "no agent has a session there"
                    });
                };
                let session = sessions.iter().find(|session| session.id == *id);
                if session.is_none_or(|session| session.stopped) {
                    return blocked("the session of its agent is stopped");
                }
                let held = messages.why_held(id, Topic::Update, session);
                Some(held.map_or(UpdateStep::Asked, |held| {
                    UpdateStep::Held(held.in_words().to_owned())
                }))
            }
        }
    }
}

/// Whether a listing tells where a main working tree is: it is there, on a
/// commit.
fn is_seen(main: &WorktreeInfo) -> bool {
    !main.repository.is_empty() && !main.missing && !main.head.is_empty()
}

fn is_in(session: &SessionInfo, repository: &str, worktree: &str) -> bool {
    session.repository == repository && session.worktree == worktree
}

/// The session whose agent is to be asked for a worktree: the one that was
/// chosen, the one that said it was ready, or else the last one that was
/// created there, rather one that runs.
pub(crate) fn agent_of(
    worktree: &WorktreeInfo,
    chosen: Option<&SessionId>,
    sessions: &[SessionInfo],
) -> Option<SessionId> {
    let can_be_asked = |session: &&SessionInfo| {
        is_in(session, &worktree.repository, &worktree.name)
            && session.exit.is_none()
            && !session.is_reviewer()
            && Agent::from_name(&session.agent).is_some_and(Agent::takes_messages)
    };
    let said_ready = worktree
        .readiness
        .as_ref()
        .and_then(|readiness| readiness.session.as_ref());
    sessions
        .iter()
        .filter(can_be_asked)
        .max_by_key(|session| {
            (
                Some(&session.id) == chosen,
                Some(&session.id) == said_ready,
                !session.stopped,
                session.created_unix_ms,
            )
        })
        .map(|session| session.id.clone())
}

#[cfg(test)]
mod tests {
    use gypaete_proto::Readiness;
    use gypaete_term::GridSize;

    use super::*;

    /// One repository, its worktrees in the order they are listed in, and
    /// the agents there. A message is written as soon as its agent is at
    /// rest: when it can be is the matter of [`Messages`].
    struct Bench {
        updates: Updates,
        messages: Messages,
        worktrees: Vec<WorktreeInfo>,
        sessions: Vec<SessionInfo>,
        ticket: u64,
    }

    fn session(id: &str, worktree: &str, agent: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: agent.to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: 0,
            size: GridSize::new(80, 24),
            title: String::new(),
            exit: None,
            pid: 1,
            agent: agent.to_owned(),
            status: Status::Done,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: "app".to_owned(),
            worktree: worktree.to_owned(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    impl Bench {
        /// Each worktree is ready, but late if it is in `late`, and has a
        /// session of its own name.
        fn new(names: &[&str], late: &[&str]) -> Self {
            let main = WorktreeInfo {
                repository: "app".to_owned(),
                branch: "main".to_owned(),
                ..WorktreeInfo::default()
            };
            let mut bench = Self {
                updates: Updates::default(),
                messages: Messages::default(),
                worktrees: vec![main],
                sessions: Vec::new(),
                ticket: 0,
            };
            for name in names {
                bench.worktrees.push(WorktreeInfo {
                    repository: "app".to_owned(),
                    name: (*name).to_owned(),
                    branch: format!("{name}-branch"),
                    ..WorktreeInfo::default()
                });
                bench.is(name, "1", Some(u64::from(late.contains(name))));
                bench.sessions.push(session(name, name, "claude"));
            }
            bench
        }

        /// What a worktree holds: a commit, and how late it is, if it is
        /// what was said to be ready.
        fn is(&mut self, name: &str, head: &str, behind: Option<u64>) {
            let mut worktrees = self.worktrees.iter_mut();
            let worktree = worktrees.find(|worktree| worktree.name == name);
            let worktree = worktree.expect("a worktree");
            worktree.head = head.to_owned();
            worktree.readiness = behind.map(|behind| Readiness {
                ahead: 1,
                behind,
                session: Some(SessionId::new(name)),
                ..Readiness::default()
            });
        }

        fn session(&mut self, id: &str) -> &mut SessionInfo {
            let mut sessions = self.sessions.iter_mut();
            sessions
                .find(|session| session.id.as_str() == id)
                .expect("a session")
        }

        fn listed(&mut self, merged: Merged<'_>) {
            self.ticket += 1;
            self.updates
                .listed(self.ticket, self.worktrees.clone(), merged);
            self.go_on();
        }

        fn merge(&mut self, name: &str) {
            self.worktrees.retain(|worktree| worktree.name != name);
            self.sessions.retain(|session| session.worktree != name);
            self.listed(Merged::IfGone(name));
        }

        fn ask(&mut self, name: &str) -> Result<(), ErrorReply> {
            self.ticket += 1;
            let asked = self.updates.ask(self.ticket, self.worktrees.clone(), name);
            self.go_on();
            asked
        }

        fn go_on(&mut self) {
            let program = Path::new("/bin/gypaete");
            let next = self.ticket + 1;
            let to_list = self
                .updates
                .settle(&self.sessions, &mut self.messages, program, next);
            for session in &self.sessions {
                let at_rest = matches!(session.status, Status::Idle | Status::Done);
                if self.messages.holds(&session.id, Topic::Update) && at_rest && !session.stopped {
                    self.messages.withdraw(&session.id, Topic::Update);
                    self.updates.written(&session.id);
                }
            }
            self.updates.describe(&self.sessions, &self.messages);
            if !to_list.is_empty() {
                self.listed(Merged::No);
            }
        }

        fn status(&mut self, id: &str, status: Status) {
            self.session(id).status = status;
            self.go_on();
        }

        /// What is said of each worktree in the line, in the order they are
        /// listed in.
        fn told(&self) -> Vec<(&str, UpdateStep)> {
            self.worktrees
                .iter()
                .filter_map(|worktree| {
                    let update = self.updates.of("app", &worktree.name)?;
                    Some((worktree.name.as_str(), update.step))
                })
                .collect()
        }
    }

    fn after(name: &str) -> UpdateStep {
        UpdateStep::After(format!("{name}-branch"))
    }

    fn blocked(why: &str) -> UpdateStep {
        UpdateStep::Blocked(why.to_owned())
    }

    #[test]
    fn a_merge_has_the_late_ones_asked_one_at_a_time() {
        let mut bench = Bench::new(&["a", "b", "c", "d"], &["b", "c", "d"]);
        // One that nobody said was ready is none of it.
        bench.is("d", "1", None);
        bench.merge("a");
        assert_eq!(bench.told(), [("b", UpdateStep::Asked), ("c", after("b"))]);
        // Its agent takes main in, and says that it is ready.
        bench.status("b", Status::Working);
        bench.is("b", "2", None);
        bench.listed(Merged::No);
        assert_eq!(bench.told()[0], ("b", UpdateStep::Asked));
        bench.is("b", "2", Some(0));
        bench.listed(Merged::No);
        bench.status("b", Status::Done);
        // The next one waits for it to be merged.
        assert_eq!(bench.told(), [("c", after("b"))]);
        bench.merge("b");
        assert_eq!(bench.told(), [("c", UpdateStep::Asked)]);
        bench.status("c", Status::Working);
        bench.is("c", "2", Some(0));
        bench.listed(Merged::No);
        assert!(bench.told().is_empty() && bench.updates.is_empty());
    }

    #[test]
    fn nothing_is_asked_when_nothing_was_merged() {
        let mut bench = Bench::new(&["a", "b"], &["b"]);
        bench.listed(Merged::No);
        // The merge was refused: the worktree is still there.
        bench.listed(Merged::IfGone("a"));
        assert!(bench.updates.is_empty());
    }

    #[test]
    fn an_agent_that_stops_without_being_ready_blocks_until_the_user_says() {
        let mut bench = Bench::new(&["a", "b", "c"], &["b", "c"]);
        bench.merge("a");
        bench.status("b", Status::Working);
        bench.is("b", "2", None);
        bench.status("b", Status::Done);
        let over = blocked("its agent stopped without saying that it is ready");
        assert_eq!(bench.told(), [("b", over.clone()), ("c", after("b"))]);
        // It is asked again.
        bench.ask("b").expect("asked");
        assert_eq!(bench.told()[0], ("b", UpdateStep::Asked));
        bench.status("b", Status::Working);
        bench.status("b", Status::Done);
        assert_eq!(bench.told()[0], ("b", over));
        // Or left out: the next one has its turn.
        bench.updates.leave("app", "b");
        bench.go_on();
        assert_eq!(bench.told(), [("c", UpdateStep::Asked)]);
    }

    #[test]
    fn one_that_leaves_the_line_by_itself_is_not_asked() {
        let mut bench = Bench::new(&["a", "b"], &["b"]);
        bench.session("b").status = Status::Working;
        bench.merge("a");
        let id = SessionId::new("b");
        assert!(bench.messages.holds(&id, Topic::Update));
        // Its agent took main in without being asked.
        bench.is("b", "2", Some(0));
        bench.listed(Merged::No);
        assert!(!bench.messages.holds(&id, Topic::Update));
        bench.status("b", Status::Done);
        assert!(bench.told().is_empty());
    }

    #[test]
    fn a_session_that_is_stopped_is_asked_once_it_runs() {
        let mut bench = Bench::new(&["a", "b"], &["b"]);
        bench.session("b").stopped = true;
        bench.merge("a");
        let stopped = blocked("the session of its agent is stopped");
        assert_eq!(bench.told(), [("b", stopped.clone())]);
        bench.session("b").stopped = false;
        bench.status("b", Status::Working);
        let working = UpdateStep::Held("its agent is at work".to_owned());
        assert_eq!(bench.told(), [("b", working)]);
        bench.status("b", Status::Idle);
        assert_eq!(bench.told(), [("b", UpdateStep::Asked)]);
        // Stopped while at it, with its work half done: asked again after.
        bench.status("b", Status::Working);
        bench.is("b", "2", None);
        bench.session("b").stopped = true;
        bench.listed(Merged::No);
        assert_eq!(bench.told(), [("b", stopped)]);
        bench.session("b").stopped = false;
        bench.status("b", Status::Idle);
        assert_eq!(bench.told(), [("b", UpdateStep::Asked)]);
    }

    #[test]
    fn what_cannot_be_asked_says_why() {
        let mut bench = Bench::new(&["a", "b"], &["b"]);
        bench.session("b").agent = "codex".to_owned();
        bench.merge("a");
        assert_eq!(
            bench.told(),
            [("b", blocked("only Claude Code can be asked so far"))]
        );
        bench.sessions.clear();
        bench.go_on();
        assert_eq!(
            bench.told(),
            [("b", blocked("no agent has a session there"))]
        );
        // Another agent comes there.
        bench.sessions.push(session("9", "b", "claude"));
        bench.go_on();
        assert_eq!(bench.told(), [("b", UpdateStep::Asked)]);
    }

    #[test]
    fn those_the_user_stopped_stay_out_until_they_are_ready_anew() {
        let mut bench = Bench::new(&["a", "b", "c", "d"], &["b", "c"]);
        bench.merge("a");
        bench.updates.leave("app", "");
        bench.go_on();
        assert!(bench.told().is_empty());
        bench.merge("d");
        assert!(bench.told().is_empty());
        // One that is ready anew is taken in again.
        bench.is("c", "2", Some(0));
        bench.listed(Merged::No);
        bench.worktrees.push(WorktreeInfo {
            repository: "app".to_owned(),
            name: "e".to_owned(),
            ..WorktreeInfo::default()
        });
        bench.is("c", "2", Some(1));
        bench.merge("e");
        assert_eq!(bench.told(), [("c", UpdateStep::Asked)]);
        // And the other by hand, in its turn.
        bench.ask("b").expect("asked");
        assert_eq!(bench.told(), [("b", after("c")), ("c", UpdateStep::Asked)]);
    }

    #[test]
    fn one_that_is_ready_and_made_late_again_is_asked_again() {
        let mut bench = Bench::new(&["a", "b", "c"], &["b", "c"]);
        bench.merge("a");
        bench.status("b", Status::Working);
        bench.is("b", "2", Some(0));
        bench.listed(Merged::No);
        bench.status("b", Status::Done);
        assert_eq!(bench.told(), [("c", after("b"))]);
        bench.is("b", "2", Some(1));
        bench.listed(Merged::No);
        assert_eq!(bench.told(), [("b", UpdateStep::Asked), ("c", after("b"))]);
    }

    #[test]
    fn only_a_late_worktree_is_asked_by_hand() {
        let mut bench = Bench::new(&["a", "b"], &["b"]);
        assert!(bench.ask("a").is_err());
        assert!(bench.ask("nothing").is_err());
        assert!(bench.ask("").is_err());
        assert!(bench.updates.is_empty());
        bench.ask("b").expect("asked");
        assert_eq!(bench.told(), [("b", UpdateStep::Asked)]);
    }

    #[test]
    fn a_listing_that_comes_late_tells_nothing() {
        let mut bench = Bench::new(&["a", "b"], &["b"]);
        let before = bench.worktrees.clone();
        bench.merge("a");
        bench.status("b", Status::Working);
        bench.is("b", "2", Some(0));
        bench.listed(Merged::No);
        assert!(bench.updates.is_empty());
        bench.status("b", Status::Done);
        bench.is("b", "1", Some(1));
        bench.ask("b").expect("asked");
        bench.updates.listed(0, before, Merged::No);
        bench.go_on();
        assert_eq!(bench.told(), [("b", UpdateStep::Asked)]);
    }

    #[test]
    fn main_that_moves_on_by_itself_is_noticed_in_order() {
        let mut updates = Updates::default();
        let listing = |branch: &str, head: &str| {
            let bench = Bench::new(&["a"], &[]);
            let mut worktrees = bench.worktrees;
            worktrees[0].branch = branch.to_owned();
            worktrees[0].head = head.to_owned();
            worktrees
        };
        // What a client was shown is where it is, until a listing tells.
        assert!(updates.seen_by_a_client(&listing("main", "1")).is_empty());
        assert!(updates.seen_by_a_client(&listing("main", "1")).is_empty());
        assert_eq!(updates.seen_by_a_client(&listing("main", "2")), ["app"]);
        assert!(!updates.has_main_moved(3, &listing("main", "1")));
        assert!(updates.has_main_moved(4, &listing("main", "2")));
        assert!(!updates.has_main_moved(5, &listing("main", "2")));
        // One that was begun before tells nothing.
        assert!(!updates.has_main_moved(2, &listing("main", "1")));
        assert!(updates.seen_by_a_client(&listing("main", "2")).is_empty());
        // Another branch is not main moving on.
        assert!(!updates.has_main_moved(6, &listing("docs", "3")));
        assert!(updates.has_main_moved(7, &listing("docs", "4")));
        // Nor is a repository that cannot be read.
        let mut gone = listing("docs", "5");
        gone[0].missing = true;
        assert!(!updates.has_main_moved(8, &gone));
        assert!(updates.seen_by_a_client(&gone).is_empty());
    }
}
