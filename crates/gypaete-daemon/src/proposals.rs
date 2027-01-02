//! The sessions agents propose to start (ADR 0031): what is asked for
//! besides what an agent works on, that a new one could do in a worktree of
//! its own, or in one that is there and has no agent (ADR 0038).
//!
//! They are held until the user starts or dismisses them, through a restart
//! of the daemon and while the session that proposed them is stopped (ADR
//! 0061): they are kept on disk beside the records of the sessions, written
//! by a [`Keeper`], with what agents are to be told of those dismissed.
//! Nothing starts from here: a client does, when its user says so.

use std::path::Path;

use gypaete_agents::Agent;
use gypaete_proto::{
    AgentChoice, AgentInfo, ErrorCode, ErrorReply, Proposal, SessionId, SessionInfo,
};
use serde_json::{Value, json};

use crate::files::Keeper;
use crate::handovers::can_be_handed_one;
use crate::messages::{Messages, Topic};
use crate::records::{check_version, read_or_put_aside};

const FILE_NAME: &str = "proposals.json";
const FILE_VERSION: u64 = 1;

/// How many sessions one agent can have proposed at a time. More than that
/// is no longer something to choose from.
const AT_MOST: usize = 5;

/// How long each part can be, in characters.
const NAME_CHARACTERS: usize = 40;
const SUMMARY_CHARACTERS: usize = 200;
const MODEL_CHARACTERS: usize = 80;
const EFFORT_CHARACTERS: usize = 20;
/// How long what the new agent is asked can be, in bytes. It is an argument
/// of its program, which the system limits to 128 KiB.
const MESSAGE_BYTES: usize = 32 * 1024;
/// How long the reason the user gives for dismissing one can be, in
/// characters.
const REASON_CHARACTERS: usize = 2000;

/// What the user dismissed and its agent is not told yet: the session that
/// proposed it, what it was about and why, which can be empty.
type Dismissed = (SessionId, String, String);

/// A proposal for a topic that an agent came on first, which its agent is not
/// told of yet: the session that proposed it, and what it is told.
type Overtaken = (SessionId, String);

/// What was proposed and not answered.
pub(crate) struct Proposals {
    next: u64,
    waiting: Vec<Waiting>,
    dismissed: Vec<Dismissed>,
    overtaken: Vec<Overtaken>,
    /// `None` for what is kept nowhere, in tests.
    file: Option<Keeper>,
}

impl std::fmt::Debug for Proposals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Proposals")
            .field("next", &self.next)
            .field("waiting", &self.waiting)
            .field("dismissed", &self.dismissed)
            .field("overtaken", &self.overtaken)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waiting {
    /// The session that proposed it.
    pub(crate) by: SessionId,
    pub(crate) proposal: Proposal,
    /// Where the worktree is that it is to start in. Empty for a new one.
    pub(crate) directory: String,
    /// The repository of the session that proposed it, and its worktree:
    /// empty for the main working tree.
    pub(crate) repository: String,
    pub(crate) from_worktree: String,
    /// That session was closed: it waits in the main working tree of the
    /// repository (ADR 0061), and nobody is told when it is dismissed.
    pub(crate) closed: bool,
}

/// What is read from the file.
#[derive(Debug, Default, PartialEq, Eq)]
struct Kept {
    next: u64,
    waiting: Vec<Waiting>,
    dismissed: Vec<Dismissed>,
    overtaken: Vec<Overtaken>,
}

impl Proposals {
    /// `first` is the first identifier that is given: one that no daemon
    /// before this one gave, for a client that remembers an older one.
    /// Nothing is kept.
    #[cfg(test)]
    pub(crate) fn new(first: u64) -> Self {
        Self {
            next: first.max(1),
            waiting: Vec::new(),
            dismissed: Vec::new(),
            overtaken: Vec::new(),
            file: None,
        }
    }

    /// Reads what is kept in `directory`, the one of the records of the
    /// sessions, and keeps there what changes. Identifiers go on from
    /// `first`, or from after the highest that is kept.
    pub(crate) fn open(directory: &Path, first: u64) -> Self {
        let kept = read_or_put_aside(directory, FILE_NAME, parse).unwrap_or_default();
        Self {
            next: first.max(kept.next).max(1),
            waiting: kept.waiting,
            dismissed: kept.dismissed,
            overtaken: kept.overtaken,
            file: Some(Keeper::new(directory, FILE_NAME)),
        }
    }

    /// Takes up again what a daemon before this one held: what was proposed
    /// from sessions that are not `known` any more is as when they are
    /// closed, and `messages` holds what agents are to be told at once of
    /// what was dismissed with a reason. The rest waits for their next turn.
    pub(crate) fn resume(&mut self, known: impl Fn(&SessionId) -> bool, messages: &mut Messages) {
        let mut gone: Vec<SessionId> = self
            .waiting
            .iter()
            .filter(|waiting| !waiting.closed)
            .map(|waiting| &waiting.by)
            .chain(self.dismissed.iter().map(|(by, ..)| by))
            .chain(self.overtaken.iter().map(|(by, _)| by))
            .filter(|by| !known(by))
            .cloned()
            .collect();
        gone.sort_unstable();
        gone.dedup();
        for session in &gone {
            self.closed(session, messages);
        }
        let mut with_a_reason: Vec<SessionId> = self
            .dismissed
            .iter()
            .filter(|(.., reason)| !reason.is_empty())
            .map(|(by, ..)| by.clone())
            .collect();
        with_a_reason.sort_unstable();
        with_a_reason.dedup();
        for session in with_a_reason {
            let (words, besides) = self.told_of(&session, false);
            messages.post_with(&session, Topic::Dismissed, &words, &besides);
        }
        for (session, _) in &self.overtaken {
            self.tell_overtaken(session, messages);
        }
    }

    fn write(&self) {
        if let Some(file) = &self.file {
            file.write(render(
                self.next,
                &self.waiting,
                &self.dismissed,
                &self.overtaken,
            ));
        }
    }

    /// Takes in what the agent of `session` proposes, in the `directory` of
    /// the worktree it names, if it names one. It takes the place of what the
    /// same session proposed under that name.
    pub(crate) fn add(
        &mut self,
        session: &SessionId,
        (repository, from_worktree): (&str, &str),
        proposal: Proposal,
        directory: &str,
    ) -> Result<(), ErrorReply> {
        let mut proposal = checked(proposal)?;
        proposal.id = self.next;
        let same = self.waiting.iter_mut().find(|known| {
            known.by == *session && !known.closed && is_instead_of(&proposal, &known.proposal)
        });
        if let Some(known) = same {
            known.proposal = proposal;
            directory.clone_into(&mut known.directory);
            repository.clone_into(&mut known.repository);
            from_worktree.clone_into(&mut known.from_worktree);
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
                repository: repository.to_owned(),
                from_worktree: from_worktree.to_owned(),
                closed: false,
            });
        }
        self.next += 1;
        self.write();
        Ok(())
    }

    /// What was proposed from a session, in the order it was.
    pub(crate) fn of(&self, session: &SessionId) -> Vec<Proposal> {
        self.waiting
            .iter()
            .filter(|known| known.by == *session && !known.closed)
            .map(|known| known.proposal.clone())
            .collect()
    }

    /// What waits in the main working tree of a repository: what was
    /// proposed from its sessions that were closed since, each with the
    /// worktree it came from.
    pub(crate) fn of_repository(&self, repository: &str) -> Vec<Proposal> {
        self.waiting
            .iter()
            .filter(|known| known.closed && known.repository == repository)
            .map(|known| Proposal {
                from_worktree: known.from_worktree.clone(),
                ..known.proposal.clone()
            })
            .collect()
    }

    /// Whether the session a proposal came from was closed: it is shown in
    /// the main working tree.
    pub(crate) fn is_left(&self, id: u64) -> bool {
        self.get(id).is_some_and(|known| known.closed)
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
        let by = self.waiting.remove(index).by;
        self.write();
        Some(by)
    }

    /// Forgets a proposal the user dismissed, and has its agent told so,
    /// with the `reason` they give, which can be empty: `by` is the session
    /// that proposed it, running or stopped, as it is told once it runs
    /// again. With a reason, `messages` writes it
    /// to the agent as soon as it is at rest. Without, nothing is worth a
    /// turn of its own: the agent is told as its next turn starts, see
    /// [`Self::at_turn`], unless a message about others is held, which takes
    /// it too. An agent that cannot be given either is told nothing. Returns
    /// the session that proposed it.
    pub(crate) fn dismiss(
        &mut self,
        id: u64,
        reason: &str,
        by: Option<&SessionInfo>,
        messages: &mut Messages,
    ) -> Result<Option<SessionId>, ErrorReply> {
        let reason = checked_reason(reason)?;
        let Some(index) = self
            .waiting
            .iter()
            .position(|known| known.proposal.id == id)
        else {
            return Ok(None);
        };
        let known = self.waiting.remove(index);
        // A session that was closed is not there any more, even when another
        // one has its number since.
        let is_there =
            !known.closed && by.is_some_and(|by| by.id == known.by && can_be_handed_one(by));
        if !is_there {
            self.write();
            return Ok(Some(known.by));
        }
        let now = !reason.is_empty() || messages.holds(&known.by, Topic::Dismissed);
        self.dismissed
            .push((known.by.clone(), known.proposal.summary, reason));
        if now {
            let (words, besides) = self.told_of(&known.by, false);
            messages.post_with(&known.by, Topic::Dismissed, &words, &besides);
        }
        self.write();
        Ok(Some(known.by))
    }

    /// What the agent of a session is told of what was dismissed and it was
    /// not told: the line that says so, and the rest.
    fn told_of(&self, session: &SessionId, at_turn: bool) -> (String, String) {
        let of_it = self.dismissed.iter().filter(|(by, ..)| by == session);
        let of_it = of_it.map(|(_, summary, reason)| (summary.as_str(), reason.as_str()));
        Agent::dismissed(of_it, at_turn)
    }

    /// What the agent of a session is told with what it is asked, as its
    /// turn starts: all that was dismissed and that it was not told, if
    /// anything, which no message is then to tell.
    pub(crate) fn at_turn(
        &mut self,
        session: &SessionId,
        messages: &mut Messages,
    ) -> Option<String> {
        if !self.dismissed.iter().any(|(by, ..)| by == session) {
            return None;
        }
        let (words, besides) = self.told_of(session, true);
        self.told(session);
        messages.withdraw(session, Topic::Dismissed);
        Some(format!("Gypaete: {words}\n\n{besides}"))
    }

    /// The agent of a session was told what was dismissed.
    pub(crate) fn told(&mut self, session: &SessionId) {
        let before = self.dismissed.len();
        self.dismissed.retain(|(by, ..)| by != session);
        if self.dismissed.len() != before {
            self.write();
        }
    }

    /// What waits for the user and is for a topic, in any repository.
    pub(crate) fn for_topics(&self) -> impl Iterator<Item = &Waiting> {
        let waiting = self.waiting.iter();
        waiting.filter(|known| !known.proposal.topic.is_empty())
    }

    /// Takes note of who is on the topic of a proposal, in words for the user.
    /// Returns whether that is something else than before.
    pub(crate) fn note_taken_by(&mut self, id: u64, words: &str) -> bool {
        let mut waiting = self.waiting.iter_mut();
        let known = waiting.find(|known| known.proposal.id == id);
        let Some(known) = known.filter(|known| known.proposal.taken_by != words) else {
            return false;
        };
        words.clone_into(&mut known.proposal.taken_by);
        true
    }

    /// An agent came on the topic of a proposal before the user answered it:
    /// it is not proposed any more, and its agent is told `words` as soon as
    /// it is at rest. What it had written is in them: it is for that agent to
    /// say what becomes of it.
    pub(crate) fn overtake(&mut self, id: u64, words: &str, messages: &mut Messages) {
        let Some(by) = self.take(id) else {
            return;
        };
        self.overtaken.push((by.clone(), words.to_owned()));
        self.tell_overtaken(&by, messages);
        self.write();
    }

    fn tell_overtaken(&self, session: &SessionId, messages: &mut Messages) {
        let of_it = self.overtaken.iter().filter(|(by, _)| by == session);
        let of_it: Vec<&str> = of_it.map(|(_, words)| words.as_str()).collect();
        let words = Agent::overtaken(of_it.len());
        messages.post_with(session, Topic::Overtaken, &words, &of_it.join("\n\n"));
    }

    /// The agent of a session was told that others came first.
    pub(crate) fn told_overtaken(&mut self, session: &SessionId) {
        let before = self.overtaken.len();
        self.overtaken.retain(|(by, _)| by != session);
        if self.overtaken.len() != before {
            self.write();
        }
    }

    /// A session was closed: what it proposed waits in the main working tree
    /// of its repository, and what its agent was to be told is forgotten. One
    /// that is only stopped keeps both. Returns whether anything of it waits
    /// there now.
    pub(crate) fn closed(&mut self, session: &SessionId, messages: &mut Messages) -> bool {
        let mut left = false;
        for known in &mut self.waiting {
            if known.by == *session && !known.closed {
                known.closed = true;
                left = true;
            }
        }
        if left {
            self.write();
        }
        self.told(session);
        messages.withdraw(session, Topic::Dismissed);
        self.told_overtaken(session);
        messages.withdraw(session, Topic::Overtaken);
        left
    }
}

/// Whether what a session proposes takes the place of what it proposed before:
/// under the same name, or for the same topic unless one is to be beside the
/// other.
pub(crate) fn is_instead_of(new: &Proposal, old: &Proposal) -> bool {
    (&old.name, &old.worktree) == (&new.name, &new.worktree)
        || (!new.topic.is_empty() && new.topic == old.topic && !new.beside && !old.beside)
}

fn render(
    next: u64,
    waiting: &[Waiting],
    dismissed: &[Dismissed],
    overtaken: &[Overtaken],
) -> String {
    let waiting: Vec<Value> = waiting
        .iter()
        .map(|known| {
            let proposal = &known.proposal;
            json!({
                "id": proposal.id,
                "by": known.by.as_str(),
                "repository": known.repository,
                "from_worktree": known.from_worktree,
                "closed": known.closed,
                "directory": known.directory,
                "name": proposal.name,
                "summary": proposal.summary,
                "message": proposal.message,
                "agent": proposal.agent,
                "model": proposal.model,
                "effort": proposal.effort,
                "worktree": proposal.worktree,
                "topic": proposal.topic,
                "beside": proposal.beside,
            })
        })
        .collect();
    let dismissed: Vec<Value> = dismissed
        .iter()
        .map(|(by, summary, reason)| {
            json!({ "by": by.as_str(), "summary": summary, "reason": reason })
        })
        .collect();
    let overtaken: Vec<Value> = overtaken
        .iter()
        .map(|(by, words)| json!({ "by": by.as_str(), "words": words }))
        .collect();
    let mut text = format!(
        "{:#}",
        json!({
            "version": FILE_VERSION,
            "next": next,
            "waiting": waiting,
            "dismissed": dismissed,
            "overtaken": overtaken,
        })
    );
    text.push('\n');
    text
}

fn parse(text: &str) -> Result<Kept, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    check_version(&value, FILE_VERSION)?;
    let list = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("it holds no {key}"))
    };
    let string = |entry: &Value, key: &str| {
        let text = entry.get(key).and_then(Value::as_str);
        text.unwrap_or_default().to_owned()
    };
    let session = |entry: &Value| {
        let name = string(entry, "by");
        (!name.is_empty()).then(|| SessionId::new(name))
    };
    let waiting = list("waiting")?
        .iter()
        .map(|entry| {
            Ok(Waiting {
                by: session(entry).ok_or("a proposal in it was made by nobody")?,
                repository: string(entry, "repository"),
                from_worktree: string(entry, "from_worktree"),
                closed: entry
                    .get("closed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                directory: string(entry, "directory"),
                proposal: Proposal {
                    id: entry
                        .get("id")
                        .and_then(Value::as_u64)
                        .ok_or("a proposal in it has no number")?,
                    name: string(entry, "name"),
                    summary: string(entry, "summary"),
                    message: string(entry, "message"),
                    agent: string(entry, "agent"),
                    model: string(entry, "model"),
                    effort: string(entry, "effort"),
                    worktree: string(entry, "worktree"),
                    from_worktree: String::new(),
                    topic: string(entry, "topic"),
                    beside: entry
                        .get("beside")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    // It is looked at again.
                    taken_by: String::new(),
                },
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let dismissed = list("dismissed")?
        .iter()
        .map(|entry| {
            let by = session(entry).ok_or("a dismissal in it is of nobody")?;
            Ok((by, string(entry, "summary"), string(entry, "reason")))
        })
        .collect::<Result<Vec<_>, String>>()?;
    // A daemon from before kept none.
    let overtaken = value.get("overtaken").and_then(Value::as_array);
    let overtaken = overtaken
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((session(entry)?, string(entry, "words"))))
        .collect();
    // Whatever the file says, no number is given twice.
    let after = waiting.iter().map(|known| known.proposal.id + 1).max();
    let next = value.get("next").and_then(Value::as_u64).unwrap_or(1);
    Ok(Kept {
        next: next.max(after.unwrap_or(1)),
        waiting,
        dismissed,
        overtaken,
    })
}

/// Settles what a proposal of the agent `by` runs with, given the agents and
/// which the user keeps: what it says, when it can be. A client that says no
/// agent, as those did before ADR 0042, has the one that proposes, or else the
/// one the user prefers.
pub(crate) fn choose(
    proposal: &mut Proposal,
    by: &str,
    agents: &[AgentInfo],
) -> Result<(), ErrorReply> {
    let refused = |why: String| Err(ErrorReply::new(ErrorCode::Invalid, why));
    let kept: Vec<&AgentInfo> = agents
        .iter()
        .filter(|agent| agent.offered && agent.takes_a_request)
        .collect();
    let names = |names: Vec<&str>| names.join(", ");
    let agent = if proposal.agent.is_empty() {
        let own = kept.iter().find(|agent| agent.name == by);
        own.or_else(|| kept.iter().find(|agent| agent.preferred))
            .or_else(|| kept.first())
    } else {
        kept.iter().find(|agent| agent.name == proposal.agent)
    };
    let Some(agent) = agent else {
        let kept = names(kept.iter().map(|agent| &*agent.name).collect());
        return refused(if kept.is_empty() {
            "the user keeps no agent that can be started on a message: Claude Code or Codex has \
             to be offered, in the settings of Gypaete"
                .to_owned()
        } else {
            format!(
                "{:?} cannot be proposed: the user keeps {kept}",
                proposal.agent
            )
        });
    };
    proposal.agent.clone_from(&agent.name);
    // A model that is not listed may be one the user asked for by its whole
    // name: its efforts are then not known.
    let model = agent
        .models
        .iter()
        .find(|model| model.name == proposal.model);
    if let Some(model) = model
        && !proposal.effort.is_empty()
        && !model.efforts.contains(&proposal.effort)
    {
        let efforts = names(model.efforts.iter().map(String::as_str).collect());
        return refused(format!(
            "{} has no effort {:?}: it has {}",
            model.name,
            proposal.effort,
            if efforts.is_empty() { "none" } else { &efforts }
        ));
    }
    Ok(())
}

/// The agent of a choice that can be given to it as it is, or what is wrong
/// with the choice: nothing of it is read as another option.
pub(crate) fn checked_choice(choice: &AgentChoice) -> Result<Agent, ErrorReply> {
    let refused = |why: String| Err(ErrorReply::new(ErrorCode::Invalid, why));
    let AgentChoice {
        agent,
        model,
        effort,
    } = choice;
    let is_model = model.len() <= MODEL_CHARACTERS
        && !model.starts_with('-')
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._:/@[]".contains(&byte));
    if !is_model {
        return refused(format!("{model:?} is not the name of a model"));
    }
    let is_effort = effort.len() <= EFFORT_CHARACTERS
        && effort.bytes().all(|byte| byte.is_ascii_alphanumeric());
    if !is_effort {
        return refused(format!("{effort:?} is not an effort"));
    }
    Agent::from_name(agent).map_or_else(
        || refused(format!("{agent:?} cannot be started on a message")),
        Ok,
    )
}

/// A proposal that can be shown and started as it is, or what is wrong with
/// it, for the agent that made it to read.
fn checked(proposal: Proposal) -> Result<Proposal, ErrorReply> {
    let refused = |why: &str| Err(ErrorReply::new(ErrorCode::Invalid, why));
    let Proposal {
        name,
        summary,
        message,
        agent,
        model,
        effort,
        worktree,
        topic,
        beside,
        taken_by,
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
    let choice = AgentChoice {
        agent,
        model,
        effort,
    };
    checked_choice(&choice)?;
    let AgentChoice {
        agent,
        model,
        effort,
    } = choice;
    Ok(Proposal {
        id: 0,
        name,
        summary,
        message,
        agent,
        model,
        effort,
        worktree,
        from_worktree: String::new(),
        topic,
        beside,
        taken_by,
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

/// Why the user dismisses a proposal, or what is wrong with it. Empty when
/// they give no reason.
fn checked_reason(reason: &str) -> Result<String, ErrorReply> {
    let reason: String = reason
        .chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect();
    let reason = reason.trim();
    if reason.chars().count() > REASON_CHARACTERS {
        return Err(ErrorReply::new(
            ErrorCode::Invalid,
            format!("the reason is too long: {REASON_CHARACTERS} characters at most"),
        ));
    }
    Ok(reason.to_owned())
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
    use gypaete_proto::AgentModel;

    use super::*;

    fn proposal(name: &str, message: &str) -> Proposal {
        Proposal {
            name: name.to_owned(),
            summary: "Something else".to_owned(),
            message: message.to_owned(),
            agent: "claude".to_owned(),
            ..Proposal::default()
        }
    }

    #[test]
    fn what_is_proposed_is_held_until_it_is_answered() {
        let (one, two) = (SessionId::new("1"), SessionId::new("2"));
        let mut proposals = Proposals::new(100);
        let mut add = |session: &SessionId, name: &str, message: &str| {
            proposals
                .add(session, ("app", "scroll"), proposal(name, message), "")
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
        proposals.closed(&one, &mut Messages::default());
        assert!(proposals.of(&one).is_empty());
        assert_eq!(proposals.of(&two).len(), 1);
    }

    fn running(id: &str, agent: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: agent.to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: 0,
            size: gypaete_term::GridSize::new(30, 5),
            title: String::new(),
            exit: None,
            pid: 1,
            agent: agent.to_owned(),
            model: String::new(),
            status: gypaete_proto::Status::Idle,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            repository: "app".to_owned(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    #[test]
    fn its_agent_is_told_of_what_is_dismissed_once() {
        let one = running("1", "claude");
        let mut messages = Messages::default();
        let mut proposals = Proposals::new(100);
        for name in ["bones", "docs", "tray", "logo"] {
            proposals
                .add(&one.id, ("app", "scroll"), proposal(name, "Do."), "")
                .expect("it is taken in");
        }
        // Without a reason it waits for the next turn.
        let dismissed = proposals.dismiss(100, "", Some(&one), &mut messages);
        assert_eq!(dismissed, Ok(Some(one.id.clone())));
        assert!(!messages.holds(&one.id, Topic::Dismissed));
        let note = proposals.at_turn(&one.id, &mut messages).expect("a note");
        assert!(note.starts_with("Gypaete: The user dismissed"), "{note}");
        assert!(note.ends_with("\n\nSomething else"), "{note}");
        assert_eq!(proposals.at_turn(&one.id, &mut messages), None);
        // With one, it is written at once, with what waits for the next turn.
        proposals
            .dismiss(101, "", Some(&one), &mut messages)
            .expect("it is dismissed");
        proposals
            .dismiss(102, " Done in main. ", Some(&one), &mut messages)
            .expect("it is dismissed");
        assert!(messages.holds(&one.id, Topic::Dismissed));
        assert_eq!(proposals.dismissed.len(), 2);
        assert_eq!(proposals.dismissed[1].2, "Done in main.");
        // Then one without a reason goes with them.
        proposals
            .dismiss(103, "", Some(&one), &mut messages)
            .expect("it is dismissed");
        assert_eq!(proposals.dismissed.len(), 3);
        proposals.told(&one.id);
        assert!(proposals.dismissed.is_empty());
        // Nothing is known of it any more: it was started, or dismissed.
        let again = proposals.dismiss(101, "", Some(&one), &mut messages);
        assert_eq!(again, Ok(None));
        // A turn that starts takes what a message was to tell.
        proposals
            .add(&one.id, ("app", "scroll"), proposal("bones", "Do."), "")
            .expect("it is taken in");
        proposals
            .dismiss(104, "No.", Some(&one), &mut messages)
            .expect("it is dismissed");
        assert!(proposals.at_turn(&one.id, &mut messages).is_some());
        assert!(!messages.holds(&one.id, Topic::Dismissed));
        // A session that is closed is told nothing, nor is it later.
        proposals
            .add(&one.id, ("app", "scroll"), proposal("bones", "Do."), "")
            .expect("it is taken in");
        proposals
            .dismiss(105, "No.", Some(&one), &mut messages)
            .expect("it is dismissed");
        proposals.closed(&one.id, &mut messages);
        assert!(!messages.holds(&one.id, Topic::Dismissed));
        assert_eq!(proposals.at_turn(&one.id, &mut messages), None);
    }

    #[test]
    fn what_waits_is_there_again_for_the_next_daemon() {
        let directory =
            std::env::temp_dir().join(format!("gypaete-proposals-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let (one, two, gone) = (
            running("1", "claude"),
            running("2", "claude"),
            SessionId::new("3"),
        );
        let mut messages = Messages::default();
        {
            let mut proposals = Proposals::open(&directory, 100);
            for (session, name) in [(&one.id, "bones"), (&one.id, "docs"), (&gone, "tray")] {
                proposals
                    .add(session, ("app", "scroll"), proposal(name, "Do."), "/w/x")
                    .expect("it is taken in");
            }
            proposals
                .add(&two.id, ("app", "scroll"), proposal("logo", "Do."), "")
                .expect("it is taken in");
            proposals
                .add(&two.id, ("app", "scroll"), proposal("icon", "Do."), "")
                .expect("it is taken in");
            // One that waits for the next turn, one that is written at once.
            proposals
                .dismiss(101, "", Some(&one), &mut messages)
                .expect("it is dismissed");
            proposals
                .dismiss(104, "Not now.", Some(&two), &mut messages)
                .expect("it is dismissed");
        }
        let mut messages = Messages::default();
        let mut proposals = Proposals::open(&directory, 1);
        proposals.resume(|session| *session != gone, &mut messages);
        let names = |session: &SessionId| -> Vec<String> {
            let of = proposals.of(session);
            of.into_iter().map(|proposal| proposal.name).collect()
        };
        assert_eq!(names(&one.id), ["bones"]);
        assert_eq!(names(&two.id), ["logo"]);
        assert_eq!(names(&gone), Vec::<String>::new());
        // What a session that is gone proposed waits in the main working tree.
        let left = proposals.of_repository("app");
        let left: Vec<_> = left
            .iter()
            .map(|one| (&*one.name, &*one.from_worktree))
            .collect();
        assert_eq!(left, [("tray", "scroll")]);
        assert!(proposals.is_left(102));
        assert!(proposals.of_repository("site").is_empty());
        let kept = proposals.get(100).expect("it is kept");
        assert_eq!((&*kept.repository, &*kept.directory), ("app", "/w/x"));
        // The reason is written as it was to be, the rest waits for a turn.
        assert!(messages.holds(&two.id, Topic::Dismissed));
        assert!(!messages.holds(&one.id, Topic::Dismissed));
        assert!(proposals.at_turn(&one.id, &mut messages).is_some());
        // No number is given twice.
        proposals
            .add(&one.id, ("app", "scroll"), proposal("more", "Do."), "")
            .expect("it is taken in");
        assert_eq!(proposals.of(&one.id)[1].id, 105);
        drop(proposals);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn an_agent_that_cannot_be_told_is_told_nothing() {
        let codex = running("2", "codex");
        let mut messages = Messages::default();
        let mut proposals = Proposals::new(100);
        proposals
            .add(&codex.id, ("app", "scroll"), proposal("bones", "Do."), "")
            .expect("it is taken in");
        let dismissed = proposals.dismiss(100, "No.", Some(&codex), &mut messages);
        assert_eq!(dismissed, Ok(Some(codex.id.clone())));
        assert!(!messages.holds(&codex.id, Topic::Dismissed));
        assert!(proposals.dismissed.is_empty());
        let long = "a".repeat(REASON_CHARACTERS + 1);
        assert!(proposals.dismiss(100, &long, None, &mut messages).is_err());
    }

    #[test]
    fn what_is_proposed_runs_with_what_can_be_had() {
        let agent = |name: &str, offered, preferred| AgentInfo {
            name: name.to_owned(),
            offered,
            preferred,
            takes_a_request: name != "vibe",
            converses: name == "claude",
            models: vec![AgentModel {
                name: "small".to_owned(),
                efforts: vec!["low".to_owned(), "high".to_owned()],
                ..AgentModel::default()
            }],
            ..AgentInfo::default()
        };
        let kept = [
            agent("claude", true, false),
            agent("codex", true, true),
            agent("vibe", true, false),
        ];
        let runs = |choice: [&str; 3], by: &str, agents: &[AgentInfo]| {
            let mut proposal = Proposal {
                agent: choice[0].to_owned(),
                model: choice[1].to_owned(),
                effort: choice[2].to_owned(),
                ..proposal("fix", "Do.")
            };
            choose(&mut proposal, by, agents)
                .map(|()| proposal.agent)
                .map_err(|error| error.message)
        };
        let agent_of = |choice, by| runs(choice, by, &kept);
        assert_eq!(
            agent_of(["codex", "small", "low"], "claude"),
            Ok("codex".to_owned())
        );
        // One that is said by its whole name is not known here.
        assert!(agent_of(["claude", "small-5-5", "max"], "claude").is_ok());
        let refusal = agent_of(["claude", "small", "max"], "claude").expect_err("refused");
        assert!(refusal.ends_with("it has low, high"), "{refusal}");
        let refusal = agent_of(["vibe", "small", "low"], "claude").expect_err("refused");
        assert!(refusal.ends_with("keeps claude, codex"), "{refusal}");
        // A client that says none: the one that proposes, or the preferred.
        assert_eq!(agent_of(["", "", ""], "claude"), Ok("claude".to_owned()));
        assert_eq!(agent_of(["", "", ""], "vibe"), Ok("codex".to_owned()));
        let refusal = runs(["", "", ""], "claude", &[agent("claude", false, false)]);
        assert!(refusal.is_err());
    }

    #[test]
    fn an_agent_does_not_propose_without_end() {
        let session = SessionId::new("1");
        let mut proposals = Proposals::new(1);
        let mut add =
            |name: String| proposals.add(&session, ("app", "scroll"), proposal(&name, "Do."), "");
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
        for effort in ["high -c", "\"high\"", "-c"] {
            let odd = Proposal {
                effort: effort.to_owned(),
                ..proposal("fix", "Do.")
            };
            assert!(checked(odd).is_err(), "{effort:?}");
        }
        assert_eq!(with("a\n b", "").expect("it can").summary, "a b");
        // What a terminal would obey and a page would not show is left out.
        let kept = checked(proposal("fix", "\u{1b}[8mDo\0.\n\tThen wait.\n")).expect("it can");
        assert_eq!(kept.message, "[8mDo.\n\tThen wait.");
    }
}
