//! The requests that the agent of a session passes on to that of another.

use gypaete_proto::{ErrorCode, ErrorReply, ServerEvent, SessionId};

use super::Registry;

impl Registry {
    /// Takes in a request that the agent of a session passes on to that of
    /// another one.
    pub(super) fn hand_over(
        &mut self,
        from: &SessionId,
        to: &SessionId,
        summary: &str,
        message: &str,
        at_once: bool,
    ) -> Result<(), ErrorReply> {
        let sessions = self.listed();
        let named = |id: &SessionId, why: String| {
            let known = sessions.iter().find(|session| session.id == *id);
            known.ok_or_else(|| ErrorReply::new(ErrorCode::NotFound, why))
        };
        let from = named(from, "this is not typed in a session".to_owned())?;
        let to = named(to, format!("there is no session {to}"))?;
        self.handovers
            .add(from, to, summary, message, at_once, &mut self.messages)
    }

    /// Tells what became of the requests that were passed on from these
    /// sessions, or to them.
    pub(super) fn tell_handovers(&mut self, mut sessions: Vec<SessionId>) {
        sessions.sort_unstable();
        sessions.dedup();
        for id in sessions {
            let handovers = self.handovers.of(&id);
            let (info, attached) = if let Some(session) = self.sessions.get_mut(&id) {
                session.info.handovers = handovers;
                (session.info.clone(), session.attached())
            } else if let Some(record) = self.records.get(&id) {
                (self.stopped(record), Vec::new())
            } else {
                continue;
            };
            self.announce(&ServerEvent::SessionChanged(Box::new(info)), attached);
        }
    }
}
