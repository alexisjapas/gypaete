//! What agents propose to start, until the user starts it or dismisses it.

use std::sync::Arc;
use std::thread;

use gypaete_proto::{
    AgentChoice, AgentInfo, CreateSession, ErrorCode, ErrorReply, InWorktree, Proposal,
    ServerEvent, ServerReply, SessionId, WorktreeInfo,
};

use crate::handovers::can_be_handed_one;
use crate::proposals::{Waiting, checked_choice, choose};
use crate::repositories::Pending;

use super::on_topic::Looked;
use super::starting::topic_in;
use super::{Event, Registry, Request};

/// Why what is proposed cannot be started.
const STARTING: &str = "it is being started already";
const GONE: &str =
    "it is not proposed any more: it was started, dismissed, or said again otherwise";

/// What an agent proposes, with what it takes to say whether it can be: the
/// agents, and what there is in the repository here and on the other computers.
pub(crate) struct Proposed {
    request: Request,
    session: SessionId,
    proposal: Proposal,
    agents: Result<Vec<AgentInfo>, ErrorReply>,
    /// Who can be on the topics of its repository.
    looked: Result<Looked, ErrorReply>,
}

impl Registry {
    /// Looks up on a thread what a proposal is to be checked with: which
    /// agents the user keeps is on the disk, and git knows the worktrees.
    pub(super) fn look_up_proposal(
        &mut self,
        request: Request,
        session: SessionId,
        proposal: Proposal,
    ) {
        let known = self.sessions.get(&session);
        let repository = known.map(|known| known.info.repository.clone());
        let Some(repository) = repository.filter(|repository| !repository.is_empty()) else {
            let why = "this is not typed in a session of a repository Gypaete knows";
            self.fail(request, ErrorCode::NotFound, why);
            return;
        };
        let events = self.events.clone();
        let agents = Arc::clone(&self.agents);
        let repositories = Arc::clone(&self.repositories);
        let others = self.mains.asker();
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let looked = Looked::at(&repository, &repositories, others);
                let _ = events.send(Event::Proposed(Box::new(Proposed {
                    request,
                    session,
                    proposal,
                    agents: agents.to_propose(),
                    looked,
                })));
            });
        if let Err(error) = spawned {
            let why = format!("failed to start a thread for the request: {error}");
            self.fail(request, ErrorCode::Failed, why);
        }
    }

    /// Takes in what an agent proposes, or says why it cannot be.
    pub(super) fn take_proposal(&mut self, proposed: Proposed) {
        let Proposed {
            request,
            session,
            mut proposal,
            agents,
            looked,
        } = proposed;
        let taken = agents.and_then(|agents| {
            let looked = looked?;
            // It may have ended meanwhile.
            let by = self.sessions.get(&session).map(|by| {
                let info = &by.info;
                (info.agent.as_str(), info.repository.clone())
            });
            let Some((by, repository)) = by else {
                return Err(ErrorReply::new(
                    ErrorCode::NotFound,
                    "this is not typed in a session",
                ));
            };
            choose(&mut proposal, by, &agents)?;
            self.check_topic(&session, &repository, &mut proposal, &looked)?;
            if proposal.worktree.is_empty() {
                self.propose(&session, proposal, "")
            } else {
                self.propose_there(&session, proposal, looked.worktrees())
            }
        });
        let reply = taken.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
        self.reply(request, reply);
    }

    /// Takes in that the agent of a session proposes to start another in a
    /// worktree that is there, given those of its repository.
    fn propose_there(
        &mut self,
        session: &SessionId,
        proposal: Proposal,
        worktrees: &[WorktreeInfo],
    ) -> Result<(), ErrorReply> {
        let name = &proposal.worktree;
        let worktree = worktrees
            .iter()
            .find(|worktree| worktree.name == *name && !worktree.missing);
        let Some(worktree) = worktree else {
            return Err(ErrorReply::new(
                ErrorCode::NotFound,
                format!("there is no worktree {name}"),
            ));
        };
        // Two agents in one worktree change the same files.
        let there = self.listed().into_iter().find(|known| {
            known.repository == worktree.repository
                && known.worktree == *name
                && known.exit.is_none()
                && !known.agent.is_empty()
        });
        if let Some(there) = there {
            let what_to_do = if can_be_handed_one(&there) {
                format!("hand it over with --to {}", there.id)
            } else {
                "it cannot be handed a request yet: tell the user to ask it there".to_owned()
            };
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                format!("an agent is in {name} already: {what_to_do}"),
            ));
        }
        self.propose(session, proposal, &worktree.path)
    }

    /// Takes in what the agent of a session proposes to start, in the
    /// `directory` of a worktree that is there or in a new one.
    fn propose(
        &mut self,
        session: &SessionId,
        proposal: Proposal,
        directory: &str,
    ) -> Result<(), ErrorReply> {
        let place = self.sessions.get(session).map(|by| {
            let info = &by.info;
            (info.repository.clone(), info.worktree.clone())
        });
        let (repository, worktree) = place.unwrap_or_default();
        self.proposals
            .add(session, (&repository, &worktree), proposal, directory)?;
        self.tell_proposals(session);
        // An agent may have come on its topic while it was looked up.
        self.look_at_topics();
        Ok(())
    }

    /// Takes note that a session was closed: what it proposed waits in the
    /// main working tree of its repository.
    pub(super) fn proposals_left(&mut self, id: &SessionId) {
        if self.proposals.closed(id, &mut self.messages) {
            self.announce(&ServerEvent::WorktreesChanged, Vec::new());
        }
        self.look_at_topics();
    }

    /// Forgets what the user dismissed, and has its agent told so: at once
    /// if its session runs, once it runs again if it is stopped.
    pub(super) fn dismiss_proposal(&mut self, id: u64, reason: &str) -> Result<(), ErrorReply> {
        let by = self.proposals.get(id).map(|known| known.by.clone());
        let info = by.and_then(|by| match self.sessions.get(&by) {
            Some(session) => Some(session.info.clone()),
            None => self.records.get(&by).map(|record| self.stopped(record)),
        });
        let is_left = self.proposals.is_left(id);
        if let Some(session) =
            self.proposals
                .dismiss(id, reason, info.as_ref(), &mut self.messages)?
        {
            self.tell_where(&session, is_left);
        }
        Ok(())
    }

    /// Whether what was proposed is being started, here or on another
    /// computer: the user said so.
    pub(super) fn is_accepted(&self, id: u64) -> bool {
        self.accepted.iter().any(|(_, known)| *known == id)
            || self.held.iter().any(|(_, known)| *known == id)
    }

    /// A client starts what was proposed on another computer, or did not
    /// after all.
    pub(super) fn hold_proposal(
        &mut self,
        client: u64,
        id: u64,
        held: bool,
    ) -> Result<(), ErrorReply> {
        if !held {
            self.held.retain(|known| *known != (client, id));
            self.look_at_topics();
            return Ok(());
        }
        if self.is_accepted(id) {
            return Err(ErrorReply::new(ErrorCode::Failed, STARTING));
        }
        if self.proposals.get(id).is_none() {
            return Err(ErrorReply::new(ErrorCode::NotFound, GONE));
        }
        self.held.push((client, id));
        Ok(())
    }

    /// A client is gone, with what it was starting on other computers.
    pub(super) fn holder_gone(&mut self, client: u64) {
        let before = self.held.len();
        self.held.retain(|(by, _)| *by != client);
        if self.held.len() != before {
            // Somebody may have come on its topic meanwhile.
            self.look_at_topics();
        }
    }

    /// Forgets what was proposed: it was started, here or on another computer.
    pub(super) fn forget_proposal(&mut self, id: u64) {
        self.held.retain(|(_, known)| *known != id);
        let is_left = self.proposals.is_left(id);
        if let Some(session) = self.proposals.take(id) {
            self.tell_where(&session, is_left);
        }
    }

    /// Tells what is proposed now where one was: from a session, or in the
    /// main working tree when that session was closed.
    pub(super) fn tell_where(&mut self, session: &SessionId, is_left: bool) {
        if is_left {
            self.announce(&ServerEvent::WorktreesChanged, Vec::new());
        } else {
            self.tell_proposals(session);
        }
    }

    /// Tells what is proposed from a session now, running or stopped.
    fn tell_proposals(&mut self, id: &SessionId) {
        let Some(session) = self.sessions.get_mut(id) else {
            if let Some(record) = self.records.get(id) {
                let info = self.stopped(record);
                self.announce(&ServerEvent::SessionChanged(Box::new(info)), Vec::new());
            }
            return;
        };
        session.info.proposals = self.proposals.of(id);
        let (info, attached) = (session.info.clone(), session.attached());
        self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
    }

    /// Notes that a request is over that could be to start what was
    /// proposed. Returns which proposal, if it was.
    pub(super) fn answered(&mut self, request: Request) -> Option<u64> {
        let index = self.accepted.iter().position(|(by, _)| *by == request)?;
        Some(self.accepted.remove(index).1)
    }

    /// Starts an agent with the model and the effort that the user chose, on
    /// the message that is its only argument. Returns whether it is on its way,
    /// as [`Self::create`] does.
    pub(super) fn create_chosen(&mut self, request: Request, mut create: CreateSession) -> bool {
        let choice = create.choice.take().unwrap_or_default();
        let agent = match checked_choice(&choice) {
            Ok(agent) => agent,
            Err(error) => {
                self.reply(request, ServerReply::Error(error));
                return false;
            }
        };
        let [message] = &create.args[..] else {
            let why = "an agent that is chosen is started on one message, and nothing else";
            self.fail(request, ErrorCode::Invalid, why);
            return false;
        };
        let create = CreateSession {
            args: agent.first_request(&choice.model, &choice.effort, message),
            agent: agent.name().to_owned(),
            ..create
        };
        let fresh = create.fresh;
        self.create(request, create, fresh)
    }

    /// Starts what an agent proposed: the user said so. It is started once,
    /// whatever the number of windows that show it.
    pub(super) fn create_proposed(&mut self, request: Request, mut create: CreateSession) {
        let id = std::mem::take(&mut create.proposal);
        let choice = create.choice.take();
        if self.is_accepted(id) {
            self.fail(request, ErrorCode::Failed, STARTING);
            return;
        }
        // Its session may be stopped: what it proposed is still to start.
        let proposed = self.proposals.get(id).map(|known| {
            let Waiting {
                proposal,
                directory,
                repository,
                ..
            } = known;
            (repository.clone(), proposal.clone(), directory.clone())
        });
        let Some((repository, proposal, directory)) = proposed else {
            self.fail(request, ErrorCode::NotFound, GONE);
            return;
        };
        let topic = topic_in(&repository, &proposal.topic);
        let is_taken = |pending: &Pending| !topic.is_empty() && pending.topic == topic;
        let mut starting = self.starting.iter();
        if !proposal.beside && starting.any(|(_, _, pending)| is_taken(pending)) {
            let why = "an agent is being started on its topic already";
            self.fail(request, ErrorCode::Failed, why);
            return;
        }
        // What the user chose instead, or what was proposed.
        let choice = choice.unwrap_or_else(|| AgentChoice {
            agent: proposal.agent.clone(),
            model: proposal.model.clone(),
            effort: proposal.effort.clone(),
        });
        let agent = match checked_choice(&choice) {
            Ok(agent) => agent,
            Err(error) => {
                self.reply(request, ServerReply::Error(error));
                return;
            }
        };
        let is_new = directory.is_empty();
        let create = CreateSession {
            args: agent.first_request(&choice.model, &choice.effort, &proposal.message),
            cwd: directory,
            agent: agent.name().to_owned(),
            topic: proposal.topic,
            worktree: is_new.then(|| InWorktree {
                repository,
                branch: proposal.name,
                // What the main working tree has checked out: work that has
                // nothing to do with that of a worktree does not go with it.
                base: String::new(),
            }),
            ..create
        };
        self.accepted.push((request, id));
        if !self.create(request, create, is_new) {
            self.answered(request);
        }
    }
}
