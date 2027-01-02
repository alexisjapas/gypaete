//! The main branches here, told to the computers that follow them, and the
//! threads that follow those of the paired computers (ADR 0053).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;

use gypaete_proto::{MainBranch, ServerEvent, ServerMessage, ServerReply, WorktreeInfo};

use crate::others::{self, Asker, OtherComputers, PairedComputer, Refresher, Word};

use super::updates::Listing;
use super::{Event, Registry, Request};

/// A paired computer, with the thread that follows it.
struct Follower {
    words: Sender<Word>,
    computer: PairedComputer,
}

#[derive(Default)]
pub(super) struct Mains {
    others: Option<Arc<dyn OtherComputers>>,
    followers: BTreeMap<String, Follower>,
    /// Where the main branches here were when they were last looked at.
    last: Vec<MainBranch>,
    /// A thread looks at them.
    looking: bool,
    /// Something may have moved since it began.
    again: bool,
    /// The requests it answers, and those that came since it began.
    asked: Vec<Request>,
    waiting: Vec<Request>,
    /// The other computers tell when an agent appears there or goes.
    watching: bool,
}

impl Drop for Mains {
    fn drop(&mut self) {
        for follower in self.followers.values() {
            let _ = follower.words.send(Word::Stop);
        }
    }
}

impl Mains {
    pub(super) fn new(others: Option<Arc<dyn OtherComputers>>) -> Self {
        let mut mains = Self::default();
        mains.others = others;
        mains
    }

    /// Has the main branches of the other computers asked for again.
    pub(super) fn refresher(&self) -> Refresher {
        let words = |follower: &Follower| follower.words.clone();
        Refresher(self.followers.values().map(words).collect())
    }

    /// Asks the other computers who is at work there.
    pub(super) fn asker(&self) -> Asker {
        let words = |follower: &Follower| follower.words.clone();
        Asker(self.followers.values().map(words).collect())
    }

    /// Has the other computers tell when an agent appears there or goes. It is only
    /// asked once something here depends on it: what they tell crosses the
    /// network each time one of their sessions changes.
    pub(super) fn watch_agents(&mut self) {
        if !std::mem::replace(&mut self.watching, true) {
            self.tell(|| Word::Watch);
        }
    }

    fn tell(&self, word: impl Fn() -> Word) {
        for follower in self.followers.values() {
            let _ = follower.words.send(word());
        }
    }
}

impl Registry {
    /// Begins to follow the paired computers, now and as they change.
    pub(super) fn watch_computers(&self) {
        if let Some(others) = &self.mains.others {
            let events = self.events.clone();
            others.watch(Box::new(move |computers| {
                let _ = events.send(Event::Computers(computers));
            }));
        }
    }

    pub(super) fn take_computers(&mut self, computers: Option<Vec<PairedComputer>>) {
        let Some(computers) = computers else {
            // No link runs: each connection says that it is gone, and what
            // comes next is as heard for the first time.
            for follower in self.mains.followers.values_mut() {
                let _ = follower.words.send(Word::Closed);
                follower.computer = PairedComputer {
                    name: std::mem::take(&mut follower.computer.name),
                    closed: true,
                    ..PairedComputer::default()
                };
            }
            return;
        };
        let names: Vec<String> = computers.iter().map(|other| other.name.clone()).collect();
        self.repositories.mains.paired(&names);
        self.mains.followers.retain(|name, follower| {
            let stays = names.contains(name);
            if !stays {
                let _ = follower.words.send(Word::Stop);
            }
            stays
        });
        for computer in computers {
            self.take_computer(computer);
        }
    }

    fn take_computer(&mut self, computer: PairedComputer) {
        let Some(others) = self.mains.others.clone() else {
            return;
        };
        if let Some(follower) = self.mains.followers.get_mut(&computer.name) {
            let before = std::mem::replace(&mut follower.computer, computer);
            let now = &follower.computer;
            // What tells that it can be reached now. One that stopped
            // answering is not called again and again.
            let may_answer = before.closed
                || (now.heard && !before.heard)
                || now.connections_in > before.connections_in;
            if now.closed {
                let _ = follower.words.send(Word::Closed);
            } else if may_answer {
                let _ = follower.words.send(Word::Reach);
            }
            return;
        }
        let repositories = Arc::clone(&self.repositories);
        let name = computer.name.clone();
        let Some(words) = others::start(name.clone(), others, repositories, self.events.clone())
        else {
            return;
        };
        if self.mains.watching {
            let _ = words.send(Word::Watch);
        }
        if !computer.closed {
            let _ = words.send(Word::Reach);
        }
        self.mains
            .followers
            .insert(name, Follower { words, computer });
    }

    /// The daemon of a paired computer follows the main branches here: it
    /// answers, then, and is followed too.
    pub(super) fn followed_by(&mut self, computer: &str) {
        if let Some(follower) = self.mains.followers.get(computer) {
            let _ = follower.words.send(Word::Reach);
        }
    }

    pub(super) fn list_mains(&mut self, request: Request, follow: bool) {
        if follow && let Some(client) = self.clients.get_mut(&request.client) {
            client.follows = true;
        }
        self.mains.waiting.push(request);
        self.look_at_mains();
    }

    /// Something may have moved a main branch here.
    pub(super) fn mains_may_have_moved(&mut self) {
        let is_followed = || self.clients.values().any(|client| client.follows);
        if !self.mains.followers.is_empty() || is_followed() {
            self.look_at_mains();
        }
    }

    /// The same, from what a client is shown: it can be the first sign that
    /// one moved, by git alone.
    pub(super) fn mains_as_shown(&mut self, worktrees: &[WorktreeInfo]) {
        let moved = worktrees
            .iter()
            .filter(|worktree| worktree.name.is_empty())
            .any(|worktree| {
                let last = self.mains.last.iter();
                let mut last = last.filter(|main| main.repository == worktree.repository);
                last.next().is_some_and(|main| {
                    (&main.branch, &main.head) != (&worktree.branch, &worktree.head)
                })
            });
        if moved {
            self.mains_may_have_moved();
        }
    }

    /// Looks at them on a thread, one look at a time.
    fn look_at_mains(&mut self) {
        if self.mains.looking {
            self.mains.again = true;
            return;
        }
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let mains = repositories
                    .main_branches()
                    .inspect_err(|error| log::warn!("{}", error.message))
                    .ok();
                let _ = events.send(Event::Mains(mains));
            });
        self.mains.asked = std::mem::take(&mut self.mains.waiting);
        match spawned {
            Ok(_) => self.mains.looking = true,
            Err(error) => {
                log::error!("failed to start a thread to look at main branches: {error}");
                self.answer_with_mains();
            }
        }
    }

    pub(super) fn take_mains(&mut self, mains: Option<Vec<MainBranch>>) {
        self.mains.looking = false;
        // When they cannot be listed, those that were are not gone.
        let mains = mains.unwrap_or_else(|| self.mains.last.clone());
        let moved = mains != self.mains.last;
        self.mains.last = mains;
        self.answer_with_mains();
        if moved {
            let followers: Vec<u64> = self
                .clients
                .values()
                .filter(|client| client.follows)
                .map(|client| client.link.id)
                .collect();
            for client in followers {
                let event = ServerEvent::MainsChanged(self.mains.last.clone());
                self.send_to_client(client, ServerMessage::Event(event));
            }
        }
        if moved || self.repositories.mains.has_trouble() {
            self.mains.tell(|| Word::Moved);
        }
        if std::mem::take(&mut self.mains.again) || !self.mains.waiting.is_empty() {
            self.look_at_mains();
        }
    }

    fn answer_with_mains(&mut self) {
        for request in std::mem::take(&mut self.mains.asked) {
            self.reply(request, ServerReply::Mains(self.mains.last.clone()));
        }
    }

    /// The main branch of a repository was brought forward to the one of
    /// another computer: the worktrees it made late are asked to take it in,
    /// as after a merge made here (ADR 0033).
    pub(super) fn brought_forward(&mut self, repository: String) {
        self.worktrees_changed();
        self.list_to_update(repository, Listing::MergedTogether);
    }
}
