//! What each agent is doing at the moment, in the few words its hooks told
//! (ADR 0067). It is only true now: it is kept in memory, handed to the
//! clients that ask for it, and never written anywhere.

use std::collections::BTreeMap;

use gypaete_proto::{Activity, AgentEvent, AgentEventKind, SessionId};

use crate::registry::Request;

/// The most characters of what is told of one agent. The hooks tell less:
/// this is for what somebody else would send.
const CHARACTERS: usize = 80;

#[derive(Default)]
pub(crate) struct Activities {
    /// Another one each time something changes. That of nothing yet is not
    /// zero, which is what a client that knows nothing says it has seen.
    changes: u64,
    doing: BTreeMap<SessionId, String>,
    /// The clients that have seen all there is, and wait for something new.
    waiting: Vec<Request>,
}

impl Activities {
    /// Takes in what an agent reports. Returns whom to answer, when what is
    /// told changed.
    #[must_use]
    pub(crate) fn heard(&mut self, session: &SessionId, event: &AgentEvent) -> Vec<Request> {
        match event.kind {
            AgentEventKind::Active if !event.doing.is_empty() => {
                let doing: String = (event.doing.chars())
                    .filter(|character| gypaete_agents::is_shown(*character))
                    .take(CHARACTERS)
                    .collect();
                if doing.is_empty() || self.doing.get(session) == Some(&doing) {
                    return Vec::new();
                }
                self.doing.insert(session.clone(), doing);
                self.changed()
            }
            // What it did before is over.
            AgentEventKind::Started
            | AgentEventKind::TurnStarted
            | AgentEventKind::TurnEnded
            | AgentEventKind::Ended => self.forget(session),
            _ => Vec::new(),
        }
    }

    /// Takes note that nothing is known of an agent any more.
    #[must_use]
    pub(crate) fn forget(&mut self, session: &SessionId) -> Vec<Request> {
        if self.doing.remove(session).is_some() {
            self.changed()
        } else {
            Vec::new()
        }
    }

    fn changed(&mut self) -> Vec<Request> {
        self.changes += 1;
        std::mem::take(&mut self.waiting)
    }

    /// Whether a client that has seen `seen` is to be answered now. Otherwise
    /// it is once something changes. A client waits once: what it asked before
    /// is returned, to be answered with what there is.
    pub(crate) fn asked(&mut self, request: Request, seen: u64) -> Vec<Request> {
        if seen != self.number() {
            return vec![request];
        }
        let before = self
            .waiting
            .iter()
            .position(|it| it.client == request.client);
        let before = before.map(|at| self.waiting.swap_remove(at));
        self.waiting.push(request);
        before.into_iter().collect()
    }

    pub(crate) fn client_gone(&mut self, client: u64) {
        self.waiting.retain(|request| request.client != client);
    }

    fn number(&self) -> u64 {
        self.changes + 1
    }

    pub(crate) fn told(&self) -> Activity {
        Activity {
            number: self.number(),
            doing: (self.doing.iter())
                .map(|(session, doing)| (session.clone(), doing.clone()))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(doing: &str) -> AgentEvent {
        AgentEvent::new(AgentEventKind::Active).doing(doing)
    }

    #[test]
    fn a_client_is_answered_when_there_is_something_it_has_not_seen() {
        let one = SessionId::new("one");
        let request = |client, id| Request { client, id };
        let mut activities = Activities::default();
        // At once the first time, then only once something changes.
        assert_eq!(activities.asked(request(1, 1), 0), [request(1, 1)]);
        let seen = activities.told().number;
        assert_eq!(activities.asked(request(1, 2), seen), []);
        assert_eq!(activities.asked(request(2, 1), seen), []);
        assert_eq!(activities.asked(request(3, 1), seen), []);
        activities.client_gone(3);
        // A client that asks twice waits once.
        assert_eq!(activities.asked(request(2, 2), seen), [request(2, 1)]);

        let told = activities.heard(&one, &active("Edits view.rs"));
        assert_eq!(told, [request(1, 2), request(2, 2)]);
        assert_eq!(
            activities.told().doing,
            [(one.clone(), "Edits view.rs".to_owned())]
        );
        // Asked late, it gets the last of what happened meanwhile.
        assert_eq!(activities.heard(&one, &active("Runs ls")), []);
        assert_eq!(activities.asked(request(1, 3), seen + 1), [request(1, 3)]);

        // The same again is nothing new.
        let seen = activities.told().number;
        assert_eq!(activities.asked(request(1, 4), seen), []);
        assert_eq!(activities.heard(&one, &active("Runs ls")), []);
        let nothing = AgentEvent::new(AgentEventKind::Active);
        assert_eq!(activities.heard(&one, &nothing), []);
        // A turn that ends leaves nothing.
        let ended = AgentEvent::new(AgentEventKind::TurnEnded);
        assert_eq!(activities.heard(&one, &ended), [request(1, 4)]);
        assert!(activities.told().doing.is_empty());
        assert_eq!(activities.forget(&one), []);
    }

    #[test]
    fn what_is_told_is_bounded() {
        let one = SessionId::new("one");
        let mut activities = Activities::default();
        let long = format!("a\u{1b}\n{}", "x".repeat(500));
        assert_eq!(activities.heard(&one, &active(&long)), []);
        let told = &activities.told().doing[0].1;
        assert_eq!(told.chars().count(), CHARACTERS);
        assert!(told.starts_with("axx"));
        let turned = active("a\u{202e}b\u{2066}\u{200b}");
        assert_eq!(activities.heard(&one, &turned), []);
        assert_eq!(activities.told().doing[0].1, "ab");
        assert_eq!(activities.heard(&one, &active("\u{202e}")), []);
        assert_eq!(activities.told().doing[0].1, "ab");
    }
}
