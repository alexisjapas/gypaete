//! The sessions that end, and the clients and hosts that are gone.

use std::path::Path;

use gypaete_agents::Agent;
use gypaete_proto::{HostRequest, ServerEvent, ServerReply, SessionId};

use crate::repositories::{Relocated, moved};

use super::Registry;

impl Registry {
    /// Ends a session for good. One that runs is gone once its host is: see
    /// `forget_session`. Of one that is stopped, what was kept is all there
    /// is to remove; one that is being started again is left alone.
    pub(super) fn close(&mut self, id: &SessionId) {
        if let Some(session) = self.sessions.get_mut(id) {
            session.closing = true;
            self.send_to_host(id, HostRequest::Close);
        } else if self.records.get(id).is_some()
            && !self.resuming.iter().any(|(resumed, _)| resumed == id)
        {
            self.records.forget(id);
            self.proposals_left(id);
            self.messages.forget(id);
            self.review_session_gone(id, true);
            let changed = self.handovers.closed(id);
            self.announce(&ServerEvent::SessionRemoved(id.clone()), Vec::new());
            self.tell_handovers(changed);
        }
    }

    /// Closes a session whose shell or whose agent was left, by `exit` or
    /// by the end of its input, and returns whether it was: a terminal goes
    /// away with what it was opened for. Any other program that ends leaves
    /// its last screen to read, and its session stays until it is closed.
    ///
    /// Not so for one that a signal ended, as when the machine shuts down:
    /// the user did not leave it, and it is to come back. An agent can turn
    /// that signal into an exit code, and says why when it fails: it was
    /// left when it ends with 0, and only then. Nor for one that never ran,
    /// because its worktree could not be set up.
    pub(super) fn close_if_left(&mut self, id: &SessionId) -> bool {
        // Everything was asked to stop, which is not to be forgotten.
        if self.quitting.is_some() {
            return false;
        }
        let code = self
            .sessions
            .get(id)
            // There is no terminal to go away with what ran in it, and what
            // was said is there to be read.
            .filter(|session| !session.info.conversation)
            .and_then(|session| session.info.exit)
            .and_then(|exit| exit.code);
        let left = code
            .zip(self.records.get(id))
            .is_some_and(|(code, record)| {
                record.shell
                    || code == 0
                        && Agent::from_name(&record.agent)
                            .is_some_and(|agent| agent.talks_until_left(&record.args))
            })
            && !self
                .directory
                .setup_failed(id)
                .is_some_and(|noted| noted.exists());
        if left {
            self.close(id);
        }
        left
    }

    /// Tells the threads that wait for sessions to be closed when none of
    /// them is left.
    pub(super) fn tell_what_is_cleared(&mut self) {
        let sessions = &self.sessions;
        self.clearing.retain(|(closing, closed)| {
            let left = closing.iter().any(|id| sessions.contains_key(id));
            if !left {
                // Fails only when nobody waits any more.
                let _ = closed.try_send(());
            }
            left
        });
    }

    /// Has the sessions that were in a directory that was moved start again
    /// where it is now. What runs there goes on, and is followed too: it is
    /// started again one day.
    pub(super) fn follow(&mut self, relocated: &Relocated) {
        let Relocated {
            repository,
            from,
            to,
        } = relocated;
        self.merges.follow(&repository.name, to);
        let mut changed = Vec::new();
        self.records.change_each(|record| {
            if let Some(cwd) = moved(Path::new(&record.cwd), from, to) {
                record.cwd = cwd.to_string_lossy().into_owned();
                changed.push(record.id.clone());
            }
        });
        for id in changed {
            if !self.sessions.contains_key(&id)
                && let Some(stopped) = self.records.get(&id).map(|record| self.stopped(record))
            {
                self.announce(&ServerEvent::SessionChanged(Box::new(stopped)), Vec::new());
            }
        }
    }

    /// When everything was asked to stop and the last host is gone:
    /// answers whoever asked, and has the daemon stopped as a request to
    /// stop does.
    pub(super) fn quit_once_nothing_runs(&mut self) {
        if !self.sessions.is_empty() || !self.starting.is_empty() {
            return;
        }
        let Some(waiting) = self.quitting.as_mut().map(std::mem::take) else {
            return;
        };
        for request in waiting {
            self.reply(request, ServerReply::Ok);
        }
        // Asked twice, it is told once: fails only when it already was.
        let _ = self.stop_asked.try_send(());
    }

    /// Forgets the clients and the sessions that were found gone. Forgetting
    /// one can reveal that another is gone too, hence the loop.
    pub(super) fn forget_the_lost(&mut self) {
        loop {
            if let Some(client) = self.lost_clients.pop() {
                self.forget_client(client);
            } else if let Some(session) = self.lost_sessions.pop() {
                self.forget_session(&session);
            } else {
                return;
            }
        }
    }

    fn forget_client(&mut self, id: u64) {
        let Some(client) = self.clients.remove(&id) else {
            return;
        };
        client.link.close();
        self.holder_gone(id);
        self.activities.client_gone(id);
        for (session, subscription) in client.attached {
            self.unsubscribe(&session, subscription);
        }
    }

    /// The host of a session is gone. The session goes with it when it was
    /// asked to close. Otherwise it is stopped: when everything was asked
    /// to stop, and when a host ends on its own, or is lost.
    fn forget_session(&mut self, id: &SessionId) {
        let Some(session) = self.sessions.remove(id) else {
            return;
        };
        session.host.close();
        self.usages.forget(id);
        let to_tell = self.activities.forget(id);
        self.tell_activity(to_tell);
        let attached = session.attached();
        let closed = session.closing;
        self.review_session_gone(id, closed);
        let mut changed = Vec::new();
        // What a session that is only stopped proposed still waits for the
        // user, and what its agent is to be told for it to run again.
        if closed {
            self.proposals_left(id);
            self.messages.forget(id);
            changed = self.handovers.closed(id);
        } else {
            self.messages.lost(id);
        }
        if !closed {
            // What its program last called it is how it is told from the
            // other stopped sessions.
            self.records.change(id, |record| {
                record.title.clone_from(&session.info.title);
            });
        }
        let stopped = self
            .records
            .get(id)
            .filter(|_| !closed)
            .map(|record| self.stopped(record));
        // Its socket is not touched: a host removes it when it ends, and if
        // this one is still alive behind a connection that broke, the socket
        // is how the next daemon finds it. What a killed host leaves behind
        // is removed when a daemon starts and finds nobody listening.

        for (_, subscription) in session.subscriptions {
            if let Some(client) = self.clients.get_mut(&subscription.client) {
                client.attached.remove(id);
            }
            for request in subscription.unanswered() {
                if closed {
                    self.no_such_session(request, id);
                } else {
                    self.not_running(request, id);
                }
            }
        }
        // What its agent was started with is only removed when the session
        // was asked to close: behind a connection that broke, the agent may
        // still be running. The rest is removed when a daemon starts.
        if closed {
            if let Some(agent_dir) = self.directory.agent_dir(id) {
                let _ = std::fs::remove_dir_all(agent_dir);
            }
            // After the host, which wrote what its terminal showed before
            // it went: nothing is left of a session that was closed.
            self.records.forget(id);
        }
        for request in session.waiting {
            self.reply(request, ServerReply::Ok);
        }
        match stopped {
            Some(info) => self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached),
            None => self.announce(&ServerEvent::SessionRemoved(id.clone()), attached),
        }
        self.tell_handovers(changed);
        self.switch_once_gone(id, closed);
    }
}
