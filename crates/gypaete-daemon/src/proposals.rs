//! The sessions agents propose to start (ADR 0031): what is asked for
//! besides what an agent works on, that a new one could do in a worktree of
//! its own, or in one that is there and has no agent (ADR 0038).
//!
//! They are held for as long as the session that proposed them runs, and
//! no longer than the daemon: what was proposed is also said in the
//! conversation of the agent. Nothing starts from here: a client does, when
//! its user says so.

use gypaete_agents::Agent;
use gypaete_proto::{ErrorCode, ErrorReply, Proposal, SessionId};

/// How many sessions one agent can have proposed at a time. More than that
/// is no longer something to choose from.
const AT_MOST: usize = 5;

/// How long each part can be, in characters.
const NAME_CHARACTERS: usize = 40;
const SUMMARY_CHARACTERS: usize = 200;
const MODEL_CHARACTERS: usize = 80;
/// How long what the new agent is asked can be, in bytes. It is an argument
/// of its program, which the system limits to 128 KiB.
const MESSAGE_BYTES: usize = 32 * 1024;

/// What was proposed and not answered.
#[derive(Debug)]
pub(crate) struct Proposals {
    next: u64,
    waiting: Vec<Waiting>,
}

#[derive(Debug)]
pub(crate) struct Waiting {
    /// The session that proposed it.
    pub(crate) by: SessionId,
    pub(crate) proposal: Proposal,
    /// Where the worktree is that it is to start in. Empty for a new one.
    pub(crate) directory: String,
}

impl Proposals {
    /// `first` is the first identifier that is given: one that no daemon
    /// before this one gave, for a client that remembers an older one.
    pub(crate) fn new(first: u64) -> Self {
        Self {
            next: first.max(1),
            waiting: Vec::new(),
        }
    }

    /// Takes in what the agent of `session` proposes, for `agent` to do, in
    /// the `directory` of the worktree it names, if it names one. It takes
    /// the place of what the same session proposed under that name.
    pub(crate) fn add(
        &mut self,
        session: &SessionId,
        agent: Agent,
        proposal: Proposal,
        directory: &str,
    ) -> Result<(), ErrorReply> {
        let mut proposal = checked(proposal)?;
        agent.name().clone_into(&mut proposal.agent);
        proposal.id = self.next;
        let same = self.waiting.iter_mut().find(|known| {
            known.by == *session
                && (&known.proposal.name, &known.proposal.worktree)
                    == (&proposal.name, &proposal.worktree)
        });
        if let Some(known) = same {
            known.proposal = proposal;
            directory.clone_into(&mut known.directory);
        } else if self.of(session).len() >= AT_MOST {
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                format!(
                    "{AT_MOST} sessions are proposed from here already, and the user has not \
                     answered: tell them of this one instead"
                ),
            ));
        } else {
            self.waiting.push(Waiting {
                by: session.clone(),
                proposal,
                directory: directory.to_owned(),
            });
        }
        self.next += 1;
        Ok(())
    }

    /// What was proposed from a session, in the order it was.
    pub(crate) fn of(&self, session: &SessionId) -> Vec<Proposal> {
        self.waiting
            .iter()
            .filter(|known| known.by == *session)
            .map(|known| known.proposal.clone())
            .collect()
    }

    /// What has this identifier.
    pub(crate) fn get(&self, id: u64) -> Option<&Waiting> {
        self.waiting.iter().find(|known| known.proposal.id == id)
    }

    /// Forgets a proposal, and returns the session that made it.
    pub(crate) fn take(&mut self, id: u64) -> Option<SessionId> {
        let index = self
            .waiting
            .iter()
            .position(|known| known.proposal.id == id)?;
        Some(self.waiting.remove(index).by)
    }

    /// Forgets what was proposed from a session that is gone.
    pub(crate) fn forget(&mut self, session: &SessionId) {
        self.waiting.retain(|known| known.by != *session);
    }
}

/// A proposal that can be shown and started as it is, or what is wrong with
/// it, for the agent that made it to read.
fn checked(proposal: Proposal) -> Result<Proposal, ErrorReply> {
    let refused = |why: &str| Err(ErrorReply::new(ErrorCode::Invalid, why));
    let Proposal {
        name,
        summary,
        message,
        model,
        worktree,
        ..
    } = proposal;
    // One that is there is called as it is.
    let name = if worktree.is_empty() {
        name
    } else {
        worktree.clone()
    };
    let is_name = name.len() <= NAME_CHARACTERS
        && name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && name.ends_with(|last: char| last.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if worktree.is_empty() && !is_name {
        return refused(&format!(
            "{name:?} cannot be the name of the worktree: letters, digits and dashes, \
             {NAME_CHARACTERS} at most"
        ));
    }
    let summary = checked_summary(&summary)?;
    let message = checked_message(&message)?;
    let is_model = model.len() <= MODEL_CHARACTERS
        && !model.starts_with('-')
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._:/@[]".contains(&byte));
    if !is_model {
        return refused(&format!("{model:?} is not the name of a model"));
    }
    Ok(Proposal {
        id: 0,
        name,
        summary,
        message,
        agent: String::new(),
        model,
        worktree,
    })
}

/// What a request is about, as one line that can be shown, or what is wrong
/// with it.
pub(crate) fn checked_summary(summary: &str) -> Result<String, ErrorReply> {
    let summary = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if summary.is_empty() || summary.chars().count() > SUMMARY_CHARACTERS {
        return Err(ErrorReply::new(
            ErrorCode::Invalid,
            format!(
                "what it is about is to be said in one line, of {SUMMARY_CHARACTERS} characters \
                 at most"
            ),
        ));
    }
    Ok(summary)
}

/// What another agent is asked, or what is wrong with it. What the user is
/// shown is all that the agent gets: nothing in it is there without being
/// seen.
pub(crate) fn checked_message(message: &str) -> Result<String, ErrorReply> {
    let message: String = message
        .chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect();
    let message = message.trim();
    let refused = |why: String| Err(ErrorReply::new(ErrorCode::Invalid, why));
    if message.is_empty() {
        return refused(
            "nothing is asked of the other agent: what is given on the standard input is all it \
             will know"
                .to_owned(),
        );
    }
    if message.len() > MESSAGE_BYTES {
        return refused(format!(
            "what is asked of the other agent is too long: {MESSAGE_BYTES} bytes at most"
        ));
    }
    Ok(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposal(name: &str, message: &str) -> Proposal {
        Proposal {
            name: name.to_owned(),
            summary: "Something else".to_owned(),
            message: message.to_owned(),
            ..Proposal::default()
        }
    }

    #[test]
    fn what_is_proposed_is_held_until_it_is_answered() {
        let (one, two) = (SessionId::new("1"), SessionId::new("2"));
        let mut proposals = Proposals::new(100);
        let mut add = |session: &SessionId, name: &str, message: &str| {
            proposals
                .add(session, Agent::Claude, proposal(name, message), "")
                .expect("it is taken in");
        };
        add(&one, "bones", "Draw it.");
        add(&two, "bones", "Draw it too.");
        add(&one, "docs", "Write it.");
        // Said again, it takes the place of what was said.
        add(&one, "bones", "Draw it well.");
        let of_one = proposals.of(&one);
        let told: Vec<_> = of_one
            .iter()
            .map(|proposal| (&*proposal.name, &*proposal.message, &*proposal.agent))
            .collect();
        assert_eq!(
            told,
            [
                ("bones", "Draw it well.", "claude"),
                ("docs", "Write it.", "claude")
            ]
        );
        // Whoever still shows the first one does not start the other.
        assert_eq!(of_one[0].id, 103);
        assert!(proposals.get(100).is_none());

        assert_eq!(proposals.take(103), Some(one.clone()));
        assert_eq!(proposals.take(103), None);
        proposals.forget(&one);
        assert!(proposals.of(&one).is_empty());
        assert_eq!(proposals.of(&two).len(), 1);
    }

    #[test]
    fn an_agent_does_not_propose_without_end() {
        let session = SessionId::new("1");
        let mut proposals = Proposals::new(1);
        let mut add =
            |name: String| proposals.add(&session, Agent::Codex, proposal(&name, "Do."), "");
        for number in 0..AT_MOST {
            add(format!("task-{number}")).expect("it is taken in");
        }
        assert!(add("one-more".to_owned()).is_err());
        // One it made can still be said better.
        assert!(add("task-0".to_owned()).is_ok());
    }

    #[test]
    fn what_cannot_be_started_or_shown_is_refused() {
        for name in ["", "-b", "a b", "../up", "a/b", "é", "a-", &"a".repeat(41)] {
            assert!(checked(proposal(name, "Do.")).is_err(), "{name:?}");
        }
        // One that is there has the name it has.
        let there = checked(Proposal {
            worktree: "été_2".to_owned(),
            ..proposal("", "Do.")
        });
        assert_eq!(there.expect("it can").name, "été_2");
        assert!(checked(proposal("fix-2", " \n\u{7}")).is_err());
        assert!(checked(proposal("fix", &"a".repeat(MESSAGE_BYTES + 1))).is_err());
        let with = |summary: &str, model: &str| {
            checked(Proposal {
                summary: summary.to_owned(),
                model: model.to_owned(),
                ..proposal("fix", "Do.")
            })
        };
        assert!(with("", "").is_err());
        assert!(with("a", "--dangerously-skip-permissions").is_err());
        assert!(with("a", "opus --verbose").is_err());
        assert!(with("a", "claude-opus-5-5[1m]").is_ok());
        assert_eq!(with("a\n b", "").expect("it can").summary, "a b");
        // What a terminal would obey and a page would not show is left out.
        let kept = checked(proposal("fix", "\u{1b}[8mDo\0.\n\tThen wait.\n")).expect("it can");
        assert_eq!(kept.message, "[8mDo.\n\tThen wait.");
    }
}
