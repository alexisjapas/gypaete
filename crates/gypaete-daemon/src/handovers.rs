//! The requests of the user that the agent of one session passes on to that
//! of another, which works on their subject already (ADR 0038).
//!
//! Nothing is written from here: [`Messages`] holds each until the agent it
//! is for can take it. This keeps what is to be told of each, on both sides:
//! where it comes from until the user is done with it, and where it goes
//! until it is written. It is all in memory: a daemon that starts knows of
//! none.

use gypaete_agents::Agent;
use gypaete_proto::{ErrorCode, ErrorReply, Handover, HandoverStep, SessionId, SessionInfo};

use crate::messages::{Messages, Topic};
use crate::proposals::{checked_message, checked_summary};

/// How many requests of one session can wait to be written, and how many
/// that are over are still told of.
const AT_MOST: usize = 5;

#[derive(Debug)]
pub(crate) struct Handovers {
    next: u64,
    all: Vec<Handover>,
}

impl Handovers {
    /// `first` is the first identifier that is given, as for proposals.
    pub(crate) fn new(first: u64) -> Self {
        Self {
            next: first.max(1),
            all: Vec::new(),
        }
    }

    /// Takes in what the agent of `from` passes on to that of `to`, for
    /// `messages` to write. What was passed on in the same words and is not
    /// written yet is replaced.
    pub(crate) fn add(
        &mut self,
        from: &SessionInfo,
        to: &SessionInfo,
        summary: &str,
        message: &str,
        messages: &mut Messages,
    ) -> Result<(), ErrorReply> {
        let refused = |code, why: String| Err(ErrorReply::new(code, why));
        if from.id == to.id {
            return refused(
                ErrorCode::Invalid,
                "this is the session it is typed in: do it here, or propose it elsewhere"
                    .to_owned(),
            );
        }
        if from.repository.is_empty() || from.repository != to.repository {
            return refused(
                ErrorCode::Invalid,
                format!("session {} is not in the repository of this one", to.id),
            );
        }
        if !can_be_handed_one(to) {
            return refused(
                ErrorCode::Failed,
                format!(
                    "session {} has no agent that can be handed a request: only Claude Code can \
                     so far",
                    to.id
                ),
            );
        }
        let summary = checked_summary(summary)?;
        let message = checked_message(message)?;
        let is_again = |known: &Handover| {
            is_held(known) && known.from == from.id && known.to == to.id && known.summary == summary
        };
        if let Some(index) = self.all.iter().position(is_again) {
            let before = self.all.remove(index);
            messages.withdraw(&before.to, Topic::Handover(before.id));
        }
        let of_this_one = |known: &&Handover| known.from == from.id;
        let held = self
            .all
            .iter()
            .filter(of_this_one)
            .filter(|one| is_held(one));
        if held.count() >= AT_MOST {
            return refused(
                ErrorCode::Failed,
                format!(
                    "{AT_MOST} requests from here still wait for the agents they are for: tell \
                     the user of this one instead"
                ),
            );
        }
        // Of those that are over, the oldest go: they are only told of.
        let is_over = |known: &Handover| known.from == from.id && !is_held(known);
        while self.all.iter().filter(|known| is_over(known)).count() >= AT_MOST {
            let oldest = self.all.iter().position(is_over);
            oldest.map(|index| self.all.remove(index));
        }

        let (words, besides) = Agent::handed_over(&from.worktree, &summary, &message);
        messages.post_with(&to.id, Topic::Handover(self.next), &words, &besides);
        self.all.push(Handover {
            id: self.next,
            from: from.id.clone(),
            to: to.id.clone(),
            from_worktree: from.worktree.clone(),
            to_worktree: to.worktree.clone(),
            summary,
            message,
            step: HandoverStep::Held(String::new()),
        });
        self.next += 1;
        Ok(())
    }

    /// What is to be told of a session: what was passed on from there, and
    /// what it waits to be given.
    pub(crate) fn of(&self, session: &SessionId) -> Vec<Handover> {
        self.all
            .iter()
            .filter(|one| one.from == *session || (one.to == *session && is_held(one)))
            .cloned()
            .collect()
    }

    /// The message of one was written. Returns the sessions of which
    /// something else is to be told.
    pub(crate) fn written(&mut self, id: u64) -> Vec<SessionId> {
        let Some(one) = self.all.iter_mut().find(|one| one.id == id) else {
            return Vec::new();
        };
        one.step = HandoverStep::Given;
        vec![one.from.clone(), one.to.clone()]
    }

    /// Takes note of why each one that is not written is not. Returns the
    /// sessions of which something else is to be told.
    pub(crate) fn describe(
        &mut self,
        sessions: &[SessionInfo],
        messages: &Messages,
    ) -> Vec<SessionId> {
        let mut changed = Vec::new();
        for one in self.all.iter_mut().filter(|one| is_held(one)) {
            let session = sessions.iter().find(|session| session.id == one.to);
            // Nothing holds it when another one comes first: it is next.
            let Some(held) = messages.why_held(&one.to, Topic::Handover(one.id), session) else {
                continue;
            };
            let step = HandoverStep::Held(held.in_words().to_owned());
            if one.step != step {
                one.step = step;
                changed.extend([one.from.clone(), one.to.clone()]);
            }
        }
        changed
    }

    /// The user is done with one, or takes it back: with `withdraw`, only if
    /// it is not written. Returns the sessions of which something else is to
    /// be told.
    pub(crate) fn end(
        &mut self,
        id: u64,
        withdraw: bool,
        messages: &mut Messages,
    ) -> Result<Vec<SessionId>, ErrorReply> {
        let Some(index) = self.all.iter().position(|one| one.id == id) else {
            return Ok(Vec::new());
        };
        if withdraw && self.all[index].step == HandoverStep::Given {
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                "it was given to that agent already: tell it there",
            ));
        }
        let one = self.all.remove(index);
        messages.withdraw(&one.to, Topic::Handover(one.id));
        Ok(vec![one.from, one.to])
    }

    /// A session was closed, and what it waited to be given is not to be.
    /// What was passed on from there still is. Returns the sessions of which
    /// something else is to be told.
    pub(crate) fn closed(&mut self, session: &SessionId) -> Vec<SessionId> {
        self.all
            .retain(|one| one.from != *session || (is_held(one) && one.to != *session));
        let mut changed = Vec::new();
        for one in &mut self.all {
            if one.to == *session && is_held(one) {
                one.step = HandoverStep::Lost("its session was closed first".to_owned());
                changed.push(one.from.clone());
            }
        }
        // Of one whose two sessions are gone there is nobody to tell.
        changed
    }
}

fn is_held(handover: &Handover) -> bool {
    matches!(handover.step, HandoverStep::Held(_))
}

/// Whether the agent of a session can be handed a request, at once or once
/// it is started again.
pub(crate) fn can_be_handed_one(session: &SessionInfo) -> bool {
    // A reviewer reads the work of its worktree, and nothing else.
    session.exit.is_none()
        && !session.is_reviewer()
        && Agent::from_name(&session.agent).is_some_and(Agent::takes_messages)
}

#[cfg(test)]
mod tests {
    use gypaete_proto::Status;
    use gypaete_term::GridSize;

    use super::*;

    fn session(id: &str, worktree: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: "claude".to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: 0,
            size: GridSize::new(30, 5),
            title: String::new(),
            exit: None,
            pid: 1,
            agent: "claude".to_owned(),
            status: Status::Working,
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
        }
    }

    struct Bench {
        handovers: Handovers,
        messages: Messages,
        from: SessionInfo,
        to: SessionInfo,
    }

    impl Bench {
        fn new() -> Self {
            Self {
                handovers: Handovers::new(100),
                messages: Messages::default(),
                from: session("1", "scroll"),
                to: session("2", "bones"),
            }
        }

        fn add(&mut self, summary: &str) -> Result<(), ErrorReply> {
            let Self {
                handovers,
                messages,
                from,
                to,
            } = self;
            handovers.add(from, to, summary, "Slowly.", messages)
        }

        fn steps(&self, session: &str) -> Vec<HandoverStep> {
            let told = self.handovers.of(&SessionId::new(session));
            told.into_iter().map(|one| one.step).collect()
        }
    }

    #[test]
    fn a_request_is_told_of_on_both_sides_until_it_is_written() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        assert!(bench.messages.holds(&bench.to.id, Topic::Handover(100)));
        let sessions = [bench.from.clone(), bench.to.clone()];
        let both = [bench.from.id.clone(), bench.to.id.clone()];
        let told = bench.handovers.describe(&sessions, &bench.messages);
        assert_eq!(told, both);
        let held = HandoverStep::Held("its agent is at work".to_owned());
        assert_eq!(bench.steps("1"), std::slice::from_ref(&held));
        assert_eq!(bench.steps("2"), [held]);
        // Nothing is told twice.
        let told = bench.handovers.describe(&sessions, &bench.messages);
        assert_eq!(told, []);

        assert_eq!(bench.handovers.written(100), both);
        assert_eq!(bench.steps("1"), [HandoverStep::Given]);
        assert_eq!(bench.steps("2"), []);
        // Too late to take it back, and it can be put away.
        let mut end = |withdraw| bench.handovers.end(100, withdraw, &mut bench.messages);
        assert!(end(true).is_err());
        assert_eq!(end(false), Ok(both.to_vec()));
        assert_eq!(end(true), Ok(Vec::new()));
        assert_eq!(bench.steps("1"), []);
    }

    #[test]
    fn a_request_that_is_taken_back_or_said_again_is_not_written() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        bench.add("Turn  the bones").expect("it is taken in");
        assert!(!bench.messages.holds(&bench.to.id, Topic::Handover(100)));
        assert!(bench.messages.holds(&bench.to.id, Topic::Handover(101)));
        assert_eq!(bench.steps("1").len(), 1);
        bench
            .handovers
            .end(101, true, &mut bench.messages)
            .expect("it is taken back");
        assert!(bench.messages.sessions().is_empty());
    }

    #[test]
    fn a_session_that_is_closed_leaves_what_can_still_be_done() {
        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        // Where it was asked for: the other agent is still to be given it.
        assert_eq!(bench.handovers.closed(&bench.from.id), []);
        assert_eq!(bench.steps("2").len(), 1);

        let mut bench = Bench::new();
        bench.add("Turn the bones").expect("it is taken in");
        let told = bench.handovers.closed(&bench.to.id);
        assert_eq!(told, std::slice::from_ref(&bench.from.id));
        assert!(matches!(bench.steps("1")[..], [HandoverStep::Lost(_)]));
        assert_eq!(bench.handovers.closed(&bench.from.id), []);
        assert_eq!(bench.steps("1"), []);
    }

    #[test]
    fn what_cannot_be_handed_over_is_refused() {
        let mut bench = Bench::new();
        let to = bench.to.clone();
        assert!(bench.add(" ").is_err());
        for other in [
            bench.from.clone(),
            SessionInfo {
                repository: "site".to_owned(),
                ..to.clone()
            },
            SessionInfo {
                agent: "codex".to_owned(),
                ..to.clone()
            },
            SessionInfo {
                agent: String::new(),
                ..to.clone()
            },
        ] {
            bench.to = other;
            assert!(bench.add("Turn the bones").is_err(), "{:?}", bench.to);
        }
        bench.to = to;
        for number in 0..AT_MOST {
            bench.add(&format!("Bone {number}")).expect("it is taken");
        }
        assert!(bench.add("One more").is_err());
        // Those that are over leave room for others, and do not pile up.
        for number in 0..2 * AT_MOST as u64 {
            bench.handovers.written(100 + number);
            bench.add(&format!("Next {number}")).expect("it is taken");
        }
        assert!(bench.steps("1").len() <= 2 * AT_MOST);
    }
}
