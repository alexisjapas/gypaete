//! One agent for each topic: what is proposed is checked against who is on its
//! topic, and goes away when somebody comes on it first.
//!
//! Who that is depends on git, on the files of the topics and on the other
//! computers: it is looked up on a thread, when something is proposed and when
//! an agent appears or goes, here or there.

use std::sync::Arc;
use std::thread;

use gypaete_proto::{ErrorCode, ErrorReply, Proposal, SessionId, SessionInfo, WorktreeInfo};
use gypaete_topics::roadmap::topic_of_worktree;

use crate::handovers::can_be_handed_one;
use crate::on_topic::{Place, There, Topics, What, refusal, to_hand_over};
use crate::others::Asker;
use crate::proposals::is_instead_of;
use crate::repositories::Repositories;

use super::{Event, Registry};

/// What is known of a repository, for who is on its topics to be told.
pub(crate) struct Looked {
    topics: Topics,
    /// Why they could not be read, if they could not: there is then none.
    unread: Option<ErrorReply>,
    /// Those here.
    worktrees: Vec<WorktreeInfo>,
    /// The paired computers that answered.
    elsewhere: Vec<Place>,
}

impl Looked {
    /// Looks it up. It can take as long as the other computers are waited
    /// for.
    pub(super) fn at(
        repository: &str,
        repositories: &Repositories,
        others: Asker,
    ) -> Result<Self, ErrorReply> {
        let path = repositories.resolve(repository, None)?.path;
        // What is for no topic is proposed all the same.
        let (topics, unread) = match repositories.topics_of(repository) {
            Ok(topics) => (topics, None),
            Err(error) => {
                log::warn!(
                    "the topics of {repository} cannot be read: {}",
                    error.message
                );
                (Topics::default(), Some(error))
            }
        };
        Ok(Self {
            topics,
            unread,
            worktrees: repositories.worktrees(repository)?,
            elsewhere: others.ask(&path),
        })
    }

    pub(super) fn worktrees(&self) -> &[WorktreeInfo] {
        &self.worktrees
    }

    /// The topic a proposal is for: the one it names, or else the one of the
    /// worktree it is for, which for a new one is the one of its name.
    pub(super) fn topic_for(&self, proposal: &Proposal) -> Result<String, ErrorReply> {
        let is_there = |name: &str| self.topics.iter().any(|topic| topic.name == name);
        if !proposal.topic.is_empty() {
            if is_there(&proposal.topic) {
                return Ok(proposal.topic.clone());
            }
            if let Some(error) = &self.unread {
                return Err(error.clone());
            }
            let names: Vec<&str> = self.topics.iter().map(|topic| &*topic.name).collect();
            let why = match &names[..] {
                [] => "this repository has no topic: leave --topic out".to_owned(),
                names => format!(
                    "there is no topic {:?}. Leave --topic out when it is for none of these: {}",
                    proposal.topic,
                    names.join(", ")
                ),
            };
            return Err(ErrorReply::new(ErrorCode::Invalid, why));
        }
        if proposal.worktree.is_empty() {
            let name = Some(&proposal.name).filter(|name| is_there(name));
            return Ok(name.cloned().unwrap_or_default());
        }
        let mut worktrees = self.worktrees.iter();
        let topic = worktrees
            .find(|worktree| worktree.name == proposal.worktree)
            .and_then(|one| topic_of_worktree(&self.topics, &one.branch, &one.topic));
        Ok(topic.map_or_else(String::new, |topic| topic.name.clone()))
    }
}

impl Registry {
    /// Who is on a topic of a repository, here first.
    fn on_topic(&self, repository: &str, topic: &str, looked: &Looked) -> Vec<There> {
        if topic.is_empty() {
            return Vec::new();
        }
        let mut worktrees = looked.worktrees.clone();
        // What closed sessions proposed is told with the main working tree.
        if let Some(main) = worktrees.iter_mut().find(|one| one.name.is_empty()) {
            main.proposals = self.proposals.of_repository(repository);
        }
        let here = Place {
            computer: String::new(),
            repository: repository.to_owned(),
            sessions: self.listed(),
            worktrees,
        };
        std::iter::once(&here)
            .chain(&looked.elsewhere)
            .flat_map(|place| place.on(&looked.topics, topic))
            .collect()
    }

    /// Checks that nobody is on the topic of what the agent of a session
    /// proposes, or says who is, and what that agent can do. With
    /// [`Proposal::beside`] it is taken in all the same, and the user is told.
    pub(super) fn check_topic(
        &self,
        by: &SessionId,
        repository: &str,
        proposal: &mut Proposal,
        looked: &Looked,
    ) -> Result<(), ErrorReply> {
        proposal.topic = looked.topic_for(proposal)?;
        let mut there = self.on_topic(repository, &proposal.topic, looked);
        there.retain(|one| match &one.what {
            What::Agent(_) => true,
            // The worktree it is for is one that is on the topic.
            What::Worktree(_) => proposal.worktree.is_empty(),
            // It takes the place of what the same agent proposed.
            What::Proposal(from, known) => {
                let is_own = one.is_here() && from.as_ref() == Some(by);
                !(is_own && is_instead_of(proposal, known))
            }
        });
        proposal.taken_by = in_words(&there);
        if there.is_empty() || proposal.beside {
            return Ok(());
        }
        Err(ErrorReply::new(
            ErrorCode::Failed,
            refusal(&proposal.topic, by, &there),
        ))
    }

    /// An agent appeared or went, or may have: what is proposed for the topics
    /// it is on is looked at again.
    pub(super) fn look_at_topics(&mut self) {
        let mut repositories: Vec<String> = self
            .proposals
            .for_topics()
            .map(|waiting| waiting.repository.clone())
            .collect();
        if repositories.is_empty() {
            return;
        }
        // From now on, those that appear on the other computers count too.
        self.mains.watch_agents();
        repositories.sort_unstable();
        repositories.dedup();
        for repository in repositories {
            let events = self.events.clone();
            let others = self.mains.asker();
            let known = Arc::clone(&self.repositories);
            let spawned = thread::Builder::new()
                .name("gypaete-git".to_owned())
                .spawn(move || match Looked::at(&repository, &known, others) {
                    Ok(looked) => {
                        let looked = Box::new(looked);
                        let _ = events.send(Event::TopicsLookedAt { repository, looked });
                    }
                    Err(error) => log::warn!("{}", error.message),
                });
            if let Err(error) = spawned {
                log::error!("failed to start a thread to look at the topics: {error}");
            }
        }
    }

    /// Takes who is on the topics of a repository: what is proposed for one
    /// that an agent came on goes away, and the agent that proposed it is told.
    /// One that nobody can be told of stays, and the user sees who is on it.
    pub(super) fn topics_looked_at(&mut self, repository: &str, looked: &Looked) {
        let waiting: Vec<_> = self
            .proposals
            .for_topics()
            .filter(|known| known.repository == repository)
            .cloned()
            .collect();
        for known in waiting {
            let id = known.proposal.id;
            // The user said that it starts: it is the one that came first.
            if self.accepted.iter().any(|(_, accepted)| *accepted == id) {
                continue;
            }
            let mut there = self.on_topic(repository, &known.proposal.topic, looked);
            there.retain(|one| {
                one.agent()
                    .is_some_and(|agent| !(one.is_here() && agent.id == known.by))
            });
            let can_be_told = !known.closed
                && (self.sessions.get(&known.by)).is_some_and(|by| can_be_handed_one(&by.info));
            if !there.is_empty() && !known.proposal.beside && can_be_told {
                let words = to_hand_over(&known.proposal, &known.by, &there);
                self.proposals.overtake(id, &words, &mut self.messages);
                self.tell_where(&known.by, known.closed);
            } else if self.proposals.note_taken_by(id, &in_words(&there)) {
                self.tell_where(&known.by, known.closed);
            }
        }
    }

    /// Whether the agent of a session that just appeared, or that is gone, can
    /// change who is on a topic.
    pub(super) fn is_on_a_worktree(info: &SessionInfo) -> bool {
        !info.agent.is_empty() && !info.repository.is_empty() && !info.worktree.is_empty()
    }
}

/// Who is on a topic, in a few words for the user.
fn in_words(there: &[There]) -> String {
    match there {
        [] => String::new(),
        [one] => one.in_words(),
        [one, others @ ..] => format!("{} and {} more", one.in_words(), others.len()),
    }
}
