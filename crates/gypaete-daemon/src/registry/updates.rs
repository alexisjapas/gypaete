//! The worktrees whose agents are asked to take in what was merged, and
//! what is to be written to the agents that run.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use gypaete_proto::{ErrorCode, ErrorReply, ServerEvent, ServerReply, WorktreeInfo};

use crate::messages::Topic;
use crate::updates::Merged;

use super::{Event, Registry, Request, now_ms};

/// Why the worktrees of a repository were listed for the line of those to
/// update.
pub(crate) enum Listing {
    /// Something changed there.
    Changed,
    /// A merge was asked for, of this one.
    Merged(String),
    /// Several were merged at once.
    MergedTogether,
    /// The user wants the agent of this one asked.
    Asked { request: Request, name: String },
}

impl Registry {
    /// Lists the worktrees of a repository on a thread, for the line of
    /// those to update there.
    pub(super) fn list_to_update(&mut self, repository: String, about: Listing) {
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        // Taken here: what this thread knows by now is in the listing.
        let ticket = self.next_ticket.fetch_add(1, Ordering::Relaxed);
        let request = match &about {
            Listing::Asked { request, .. } => Some(*request),
            _ => None,
        };
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let _ = events.send(Event::Listed {
                    ticket,
                    worktrees: repositories.worktrees(&repository),
                    repository,
                    about,
                });
            });
        if let Err(error) = spawned {
            let message = format!("failed to start a thread to list worktrees: {error}");
            log::error!("{message}");
            if let Some(request) = request {
                self.fail(request, ErrorCode::Failed, message);
            }
        }
    }

    pub(super) fn take_listing(
        &mut self,
        repository: &str,
        ticket: u64,
        worktrees: Result<Vec<WorktreeInfo>, ErrorReply>,
        about: Listing,
    ) {
        // The main working tree moved on, whoever moved it: those it made
        // late join the line as after a merge made here (ADR 0057).
        let moved = worktrees
            .as_ref()
            .is_ok_and(|worktrees| self.updates.has_main_moved(ticket, worktrees));
        if let Ok(worktrees) = &worktrees {
            self.follow_the_set(repository, ticket, worktrees);
            let merged = match &about {
                Listing::Merged(name) => Some(name.as_str()),
                _ => None,
            };
            self.listed_for_auto(repository, ticket, worktrees, merged);
        }
        match (worktrees, about) {
            (Ok(worktrees), Listing::Changed | Listing::Merged(_)) if moved => {
                self.updates.listed(ticket, worktrees, Merged::Yes);
            }
            (Ok(worktrees), Listing::Changed) => self.updates.listed(ticket, worktrees, Merged::No),
            (Ok(worktrees), Listing::Merged(name)) => {
                self.updates
                    .listed(ticket, worktrees, Merged::IfGone(&name));
            }
            (Ok(worktrees), Listing::MergedTogether) => {
                self.updates.listed(ticket, worktrees, Merged::Yes);
            }
            (Ok(worktrees), Listing::Asked { request, name }) => {
                if moved {
                    self.updates.listed(ticket, worktrees.clone(), Merged::Yes);
                }
                let asked = self.updates.ask(ticket, worktrees, &name);
                let reply = asked.map_or_else(ServerReply::Error, |()| ServerReply::Ok);
                self.reply(request, reply);
            }
            (Err(error), Listing::Asked { request, .. }) => {
                self.reply(request, ServerReply::Error(error));
            }
            (Err(error), _) if error.code == ErrorCode::NotFound => {
                self.updates.forget(repository);
                self.end_the_set(repository);
                self.forget_auto(repository);
            }
            (Err(error), _) => log::warn!("{repository}: {}", error.message),
        }
    }

    /// Goes as far as it can with the worktrees to update and with what is
    /// to be written to agents, after something happened.
    pub(super) fn go_on_with_updates(&mut self) {
        if self.quitting.is_none() {
            self.look_at_those_who_have_an_answer();
        }
        let to_write = self.messages.sessions();
        self.updates.hold(self.merges.repositories());
        let is_nothing =
            self.updates.is_empty() && to_write.is_empty() && !self.questions.has_held();
        if is_nothing || self.quitting.is_some() {
            return;
        }
        let sessions = self.listed();
        for read in self.questions.settle(&sessions, &mut self.messages) {
            self.read_before_it_is_given(read);
        }
        let next_ticket = self.next_ticket.load(Ordering::Relaxed);
        let to_list =
            self.updates
                .settle(&sessions, &mut self.messages, &self.program, next_ticket);
        for repository in to_list {
            self.list_to_update(repository, Listing::Changed);
        }
        let mut changed = Vec::new();
        let mut answered = false;
        for id in self.messages.sessions() {
            let info = self.sessions.get(&id).map(|session| &session.info);
            let advance = self
                .messages
                .advance(&id, info, &mut self.next_subscription);
            for request in advance.requests {
                self.send_to_host(&id, request);
            }
            if let Some(topic) = advance.written {
                self.written_by_gypaete(&id, topic);
            }
            match advance.written {
                Some(Topic::Review) => {}
                Some(topic @ Topic::PullRequest(_)) => self.told_of_pull_request(&id, topic),
                Some(Topic::Update) => self.updates.written(&id),
                Some(Topic::Repair | Topic::Auto) => {}
                Some(Topic::Dismissed) => self.proposals.told(&id),
                Some(Topic::Overtaken) => self.proposals.told_overtaken(&id),
                Some(Topic::Handover(number)) => changed.extend(self.handovers.written(number)),
                Some(Topic::Answer(number)) => {
                    self.questions.written(number, now_ms());
                    answered = true;
                }
                Some(Topic::Decision(number)) => {
                    self.questions.decision_written(number, now_ms());
                    answered = true;
                }
                None => {}
            }
        }
        changed.extend(self.handovers.describe(&sessions, &self.messages));
        self.tell_handovers(changed);
        if self.questions.describe(&sessions, &self.messages) || answered {
            self.announce(&ServerEvent::QuestionsChanged, Vec::new());
        }
        if self.updates.describe(&sessions, &self.messages) {
            self.announce(&ServerEvent::WorktreesChanged, Vec::new());
        }
    }
}
