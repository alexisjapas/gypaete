//! What the agents of the sessions say, and what they are told.

use gypaete_agents::Agent;
use gypaete_proto::{
    AgentEvent, AgentEventKind, ErrorCode, HostRequest, Input, ServerEvent, ServerReply, SessionId,
    Status, Usage,
};

use crate::messages::told_by_gypaete;

use super::{Listing, Registry, Request, now_ms, now_s};

/// The longest message an agent is handed, in bytes. Claude Code took one of
/// 110 KiB in whole; far more than a user writes.
const LONGEST_MESSAGE: usize = 256 << 10;

impl Registry {
    /// Takes in what the agent of a session that runs said of the limits of
    /// its account. Only the agent the session was started as speaks for
    /// one: a program run in a terminal cannot speak for another.
    pub(super) fn usage_said(&mut self, request: Request, session: &SessionId, usage: Usage) {
        let Some(running) = self.sessions.get(session) else {
            self.not_running(request, session);
            return;
        };
        if running.info.agent != usage.agent || Agent::from_name(&usage.agent).is_none() {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("session {session} does not run {}", usage.agent),
            );
            return;
        }
        log::debug!(
            "session {session} said what is left of the account of {}",
            usage.agent
        );
        self.reply(request, ServerReply::Ok);
        self.note_usage(session, usage);
    }

    /// Keeps what an agent says of its account, and tells the clients when it
    /// is something else.
    pub(super) fn note_usage(&mut self, session: &SessionId, usage: Usage) {
        if self.usages.report(session, usage, now_s()) {
            self.announce(&ServerEvent::UsageChanged, Vec::new());
        }
    }

    /// Takes in what the agent of a session that runs reports. A hook that
    /// `takes_note` is answered with what the agent is to be told as its
    /// turn starts, if anything.
    pub(super) fn agent_said(
        &mut self,
        request: Request,
        session: &SessionId,
        event: AgentEvent,
        takes_note: bool,
    ) {
        // Which conversation the agent is in is what the session is
        // started again with: it is kept as soon as it is told, and every
        // time it is another.
        if !event.conversation.is_empty() {
            self.records.change(session, |record| {
                record.conversation.clone_from(&event.conversation);
            });
        }
        // The host keeps the status: it is told, and it says what the
        // session has become. Answered at once, so that the hook that
        // reports does not hold its agent up.
        let turn_ended = event.kind == AgentEventKind::TurnEnded;
        self.messages.reported(session, event.kind);
        if event.kind == AgentEventKind::TurnStarted && self.questions.begun(session, now_ms()) {
            self.announce(&ServerEvent::QuestionsChanged, Vec::new());
        }
        let note = match event.kind {
            AgentEventKind::TurnStarted if takes_note => {
                self.proposals.at_turn(session, &mut self.messages)
            }
            AgentEventKind::Unblocked if takes_note => {
                let told = self.handovers.at_step(session, &mut self.messages);
                told.map(|(note, id)| {
                    // Who reviews its work is to know of it.
                    self.asked.keep(session, &note, true);
                    let changed = self.handovers.written(id);
                    self.tell_handovers(changed);
                    note
                })
            }
            // What it asked about may have changed in its turn: it is told
            // before the user reads what is no longer so.
            // The question says so for every agent; only one that can be
            // told is.
            AgentEventKind::TurnEnded => {
                let note = self.questions.at_turn_end(session);
                if note.is_some() {
                    self.announce(&ServerEvent::QuestionsChanged, Vec::new());
                }
                note.filter(|_| takes_note)
            }
            _ => None,
        };
        self.review_heard(session, &event);
        self.auto_heard(session, &event);
        let to_tell = self.activities.heard(session, &event);
        self.tell_activity(to_tell);
        // What its user typed is not the host's to know, nor what is only
        // true for a moment.
        let event = AgentEvent {
            prompt: String::new(),
            doing: String::new(),
            ..event
        };
        self.send_to_host(session, HostRequest::AgentEvent(event));
        self.reply(request, note.map_or(ServerReply::Ok, ServerReply::Note));
        // Nothing watches the repositories, and what an agent did there in
        // its turn can change what is said of its worktree: another commit,
        // another branch, work that is no longer ready to be merged.
        let repository = self
            .sessions
            .get(session)
            .map(|session| session.info.repository.clone())
            .filter(|repository| !repository.is_empty());
        if let Some(repository) = repository.filter(|_| turn_ended) {
            self.announce(&ServerEvent::WorktreesChanged, Vec::new());
            // Also where no worktree waits for its turn: the agent may have
            // moved the main working tree on, from it or with git.
            self.list_to_update(repository, Listing::Changed);
        }
    }

    /// Tells clients that asked what the agents are doing now.
    pub(super) fn tell_activity(&mut self, requests: Vec<Request>) {
        for request in requests {
            let activity = self.activities.told();
            self.reply(request, ServerReply::Activity(activity));
        }
    }

    /// Hands a message of the user to an agent that is at rest, be it with
    /// tasks in the background: it takes what it is told meanwhile. One that
    /// works would mix it with what it does, and one that waits would take
    /// it for the answer: nothing is kept for later, whoever asks is told.
    pub(super) fn tell_agent(
        &mut self,
        request: Request,
        id: &SessionId,
        words: &str,
        besides: &str,
    ) {
        let Some(session) = self.sessions.get(id) else {
            self.not_running(request, id);
            return;
        };
        let info = &session.info;
        let refusal = match info.status {
            _ if info.exit.is_some() => Some("its program has ended"),
            _ if info.is_at_rest() => None,
            Status::Idle | Status::Done | Status::Working => Some("it is at work"),
            Status::Waiting => Some("it waits for an answer"),
            Status::None => Some("nothing is known of what it does"),
        };
        if let Some(refusal) = refusal {
            let message = format!("the agent of session {id} cannot be told anything: {refusal}");
            self.fail(request, ErrorCode::Failed, message);
            return;
        }
        if words.len() + besides.len() > LONGEST_MESSAGE {
            self.fail(
                request,
                ErrorCode::Invalid,
                format!("the message is longer than {} KiB", LONGEST_MESSAGE >> 10),
            );
            return;
        }
        if info.conversation {
            let said = told_by_gypaete(words, besides);
            self.send_to_host(id, said);
            self.reply(request, ServerReply::Ok);
            return;
        }
        let told = Agent::from_name(&info.agent).and_then(|agent| agent.told(words, besides));
        let Some(bytes) = told else {
            let message = format!("the program of session {id} cannot be handed a message yet");
            self.fail(request, ErrorCode::Failed, message);
            return;
        };
        // What waits for the line of this agent waits for this first.
        self.messages.typed(id, &bytes, info.status);
        let input = Input {
            bytes,
            report: true,
        };
        self.send_to_host(
            id,
            HostRequest::Input {
                subscription: 0,
                input,
            },
        );
        self.reply(request, ServerReply::Ok);
    }
}
