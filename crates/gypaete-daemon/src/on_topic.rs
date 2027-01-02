//! Who is on a topic: the agents, the worktrees and the proposals that are for
//! it, here and on the paired computers that answer. Two agents on one topic
//! do the same work twice, so a proposal for a topic that somebody is on is
//! refused, and the agent that made it is told of whom.
//!
//! It is found from what the daemon of any computer tells its clients, the same
//! way for this one and for the others. Which topic a worktree is for is said
//! in one place, `gypaete_topics`.

use std::path::Path;

use gypaete_git::Worktree;
use gypaete_proto::{ErrorReply, Proposal, SessionId, SessionInfo, Status, WorktreeInfo};
use gypaete_topics::roadmap::{self, topic_of_worktree};

use crate::handovers::can_be_handed_one;
use crate::repositories::{Repositories, git_error, usable};
use crate::topics::{self, Places};

/// The most branches whose topics are read, as for the page of a project.
const BRANCHES: usize = 60;

/// The topics of a repository, as main and the branches that work on them have
/// them.
pub(crate) type Topics = Vec<roadmap::Known>;

/// The sessions and the worktrees of one repository on one computer, as its
/// daemon tells them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Place {
    /// The name of a paired computer. Empty for this one.
    pub(crate) computer: String,
    /// What the repository is called there.
    pub(crate) repository: String,
    pub(crate) sessions: Vec<SessionInfo>,
    pub(crate) worktrees: Vec<WorktreeInfo>,
}

/// Somebody, or something, that is on a topic.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct There {
    /// As in [`Place`].
    pub(crate) computer: String,
    pub(crate) what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum What {
    /// An agent, running or stopped, in a worktree of the topic.
    Agent(Box<SessionInfo>),
    /// A worktree of the topic that has no agent, by its name.
    Worktree(String),
    /// What an agent proposed, which waits for the user, with the session it
    /// was proposed from. `None` when that one was closed.
    Proposal(Option<SessionId>, Box<Proposal>),
}

impl There {
    pub(crate) fn is_here(&self) -> bool {
        self.computer.is_empty()
    }

    pub(crate) fn agent(&self) -> Option<&SessionInfo> {
        match &self.what {
            What::Agent(session) => Some(session),
            _ => None,
        }
    }

    /// In a few words, for the user to read on a proposal.
    pub(crate) fn in_words(&self) -> String {
        let what = match &self.what {
            What::Agent(session) => format!("an agent in {}", session.worktree),
            What::Worktree(name) => format!("the worktree {name}"),
            What::Proposal(..) => "another proposal".to_owned(),
        };
        match &*self.computer {
            "" => what,
            computer => format!("{what}, on {computer}"),
        }
    }

    /// The line that tells the agent whose proposal is refused, or goes away,
    /// of it.
    pub(crate) fn to_an_agent(&self) -> String {
        let on = match &*self.computer {
            "" => String::new(),
            computer => format!("on the computer {computer}, "),
        };
        match &self.what {
            What::Agent(session) => format!(
                "- {on}session {} in the worktree {}: {}",
                session.id,
                session.worktree,
                gypaete_agents::agent_in_words(session)
            ),
            What::Worktree(name) => format!("- {on}the worktree {name}, which has no agent"),
            What::Proposal(by, proposal) => {
                let by = by.as_ref().map_or_else(
                    || "from a session that was closed".to_owned(),
                    |by| format!("made by the agent of session {by}"),
                );
                format!(
                    "- {on}a proposal the user has not answered, {by}: {:?}",
                    proposal.summary
                )
            }
        }
    }
}

impl Place {
    /// Who is on the topic `name` there.
    pub(crate) fn on(&self, topics: &[roadmap::Known], name: &str) -> Vec<There> {
        let there = |what| There {
            computer: self.computer.clone(),
            what,
        };
        let mut found = Vec::new();
        for worktree in &self.worktrees {
            // Where worktrees are put together is the work of nobody.
            if worktree.name.is_empty() || worktree.missing || worktree.together.is_some() {
                continue;
            }
            let topic = topic_of_worktree(topics, &worktree.branch, &worktree.topic);
            if topic.is_none_or(|topic| topic.name != name) {
                continue;
            }
            let authors = self.sessions.iter().filter(|session| {
                session.repository == self.repository
                    && session.worktree == worktree.name
                    && is_an_author(session)
            });
            if is_over(worktree, authors.clone()) {
                continue;
            }
            let agents: Vec<There> = authors
                .map(|session| there(What::Agent(Box::new(session.clone()))))
                .collect();
            if agents.is_empty() {
                found.push(there(What::Worktree(worktree.name.clone())));
            }
            found.extend(agents);
        }
        let is_for_it = |proposal: &&Proposal| proposal.topic == name;
        for session in &self.sessions {
            if session.repository == self.repository {
                let theirs = session.proposals.iter().filter(is_for_it).cloned();
                found.extend(theirs.map(|proposal| {
                    there(What::Proposal(Some(session.id.clone()), Box::new(proposal)))
                }));
            }
        }
        let left = self.worktrees.iter().flat_map(|one| &one.proposals);
        let left = left.filter(is_for_it).cloned();
        found.extend(left.map(|proposal| there(What::Proposal(None, Box::new(proposal)))));
        found
    }
}

/// Whether the work of a worktree is merged: it is about to go, and a new agent
/// starts from main then. It was said to be ready and is in main since, or
/// main has all of it without that, by git or by a forge. An agent that is at
/// work there again begins something, which is not in main yet.
fn is_over<'a>(
    worktree: &WorktreeInfo,
    mut authors: impl Iterator<Item = &'a SessionInfo>,
) -> bool {
    let is_at_work = |session: &SessionInfo| {
        !session.stopped && matches!(session.status, Status::Working | Status::Waiting)
    };
    let was_said = (worktree.readiness.as_ref()).is_some_and(|ready| ready.is_merged());
    let is_in_main = (worktree.remains.as_ref()).is_some_and(|remains| remains.is_finished());
    was_said || (is_in_main && !authors.any(is_at_work))
}

/// Whether the work of a worktree is that of this session: it has an agent, be
/// it stopped, that is not there to review.
fn is_an_author(session: &SessionInfo) -> bool {
    session.exit.is_none() && !session.agent.is_empty() && !session.is_reviewer()
}

/// What the agent of the session `by` is told when what it proposes is for a
/// `topic` that these are on: nothing was proposed, and what becomes of its
/// request is for it to say.
pub(crate) fn refusal(topic: &str, by: &SessionId, there: &[There]) -> String {
    format!(
        "the topic {topic} is taken, so nothing was proposed, and the user was shown nothing:\n\
         {}\n\n{}",
        lines(there),
        what_to_do(by, there, "the same command")
    )
}

/// What the agent of the session `by` is told when these came on the topic of
/// its `proposal` before the user answered it: with who they are, all that it
/// had written.
pub(crate) fn to_hand_over(proposal: &Proposal, by: &SessionId, there: &[There]) -> String {
    format!(
        "On the topic {}:\n{}\n\n{}\n\nWhat you had written:\n{}\n\n{}",
        proposal.topic,
        lines(there),
        what_to_do(by, there, "gypaete propose --topic"),
        proposal.summary,
        proposal.message
    )
}

fn lines(there: &[There]) -> String {
    let lines: Vec<String> = there.iter().map(There::to_an_agent).collect();
    lines.join("\n")
}

/// What the agent of the session `by` can do with a request for a topic that
/// these are on. `again` is how it proposes it all the same.
fn what_to_do(by: &SessionId, there: &[There], again: &str) -> String {
    let mut ways = Vec::new();
    for one in there.iter().filter(|one| one.is_here()) {
        match &one.what {
            What::Agent(session) if session.id == *by => {
                ways.push("- it is for your own work on this topic: do it here".to_owned());
            }
            What::Agent(session) if can_be_handed_one(session) => {
                ways.push(format!(
                    "- it adds something to that work: gypaete propose --to {} gives your message \
                     to that agent once it is at rest",
                    session.id
                ));
                ways.push(format!(
                    "- it changes the direction of that work, or that work is not to go on: \
                     gypaete propose --to {} --now gives your message to that agent after the \
                     step it is at. It can ask it to stop cleanly, and says why. Only the user \
                     can stop it otherwise",
                    session.id
                ));
            }
            What::Agent(session) => ways.push(format!(
                "- it adds something to that work: the agent of session {} cannot be given a \
                 message, tell the user to ask it there",
                session.id
            )),
            What::Worktree(name) => ways.push(format!(
                "- it goes on with the work of that worktree: gypaete propose --in {name} \
                 proposes an agent there"
            )),
            What::Proposal(Some(from), _) => ways.push(format!(
                "- it adds something to that proposal: gypaete propose --to {from} has the agent \
                 that made it propose it again with what you know"
            )),
            What::Proposal(None, _) => ways.push(
                "- that proposal says it already: leave it to the user to start it".to_owned(),
            ),
        }
    }
    if there.iter().any(|one| !one.is_here()) {
        ways.push(
            "- an agent on another computer cannot be given a message from here: when it lacks \
             something you know, tell the user in a line what it is, and where that agent is"
                .to_owned(),
        );
    }
    ways.push("- that work has it already: there is nothing to do".to_owned());
    ways.push(format!(
        "- two agents are really wanted on this topic, on parts that do not touch: {again} with \
         --beside, and a message that says what is left to the other one"
    ));
    format!(
        "You decide what becomes of your request, without asking the user. Look at what it would \
         change for that work:\n{}\n\
         Close no session and delete no worktree: that is for the user.",
        ways.join("\n")
    )
}

impl Repositories {
    /// The topics of a repository, by its name.
    pub(crate) fn topics_of(&self, repository: &str) -> Result<Topics, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        self.topics_among(&known.path, &listed)
    }

    /// The same, for the repository at `path` with these worktrees, the main
    /// one first.
    pub(crate) fn topics_among(
        &self,
        path: &Path,
        listed: &[Worktree],
    ) -> Result<Topics, ErrorReply> {
        let main = usable(&listed[0])?;
        let told = self
            .git
            .branches(path, &main.head, BRANCHES)
            .map_err(git_error)?;
        let files = topics::read(&Places {
            git: self.git.as_ref(),
            directory: path,
            worktrees: listed,
            head: &main.head,
            branches: &told.branches,
        });
        let files = files.files.iter();
        Ok(roadmap::gather(files.map(|it| {
            (it.name.as_str(), it.branch.as_str(), &*it.text)
        })))
    }
}

#[cfg(test)]
mod tests {
    use gypaete_proto::{Readiness, Remains};
    use gypaete_topics::Topic;

    use super::*;
    use crate::handovers::tests::session;

    fn worktree(name: &str, topic: &str) -> WorktreeInfo {
        WorktreeInfo {
            repository: "app".to_owned(),
            name: name.to_owned(),
            branch: name.to_owned(),
            topic: topic.to_owned(),
            ..WorktreeInfo::default()
        }
    }

    fn topics() -> Topics {
        ["voice", "phone"]
            .map(|name| roadmap::Known::in_main(name, Topic::read("# T\n\n- Stage: idea\n")))
            .to_vec()
    }

    fn place(sessions: Vec<SessionInfo>, worktrees: Vec<WorktreeInfo>) -> Place {
        Place {
            computer: String::new(),
            repository: "app".to_owned(),
            sessions,
            worktrees,
        }
    }

    fn words(there: &[There]) -> Vec<String> {
        there.iter().map(There::in_words).collect()
    }

    #[test]
    fn a_topic_has_the_agents_of_its_worktrees_whatever_these_are_called() {
        let place = place(
            vec![
                session("1", "voice"),
                session("2", "local-speech"),
                session("3", "phone"),
                // A shell in a worktree is nobody at work on it.
                SessionInfo {
                    agent: String::new(),
                    ..session("4", "voice-3")
                },
                // The same names in another project.
                SessionInfo {
                    repository: "site".to_owned(),
                    ..session("5", "voice")
                },
            ],
            vec![
                worktree("", ""),
                worktree("voice", ""),
                worktree("local-speech", "voice"),
                worktree("voice-3", "voice"),
                worktree("phone", ""),
            ],
        );
        assert_eq!(
            words(&place.on(&topics(), "voice")),
            [
                "an agent in voice",
                "an agent in local-speech",
                "the worktree voice-3"
            ]
        );
        assert!(place.on(&topics(), "other").is_empty());
    }

    #[test]
    fn what_is_merged_or_gone_is_on_no_topic_any_more() {
        let merged = WorktreeInfo {
            readiness: Some(Readiness::default()),
            ..worktree("voice", "")
        };
        let gone = WorktreeInfo {
            missing: true,
            ..worktree("speech", "voice")
        };
        let place = place(vec![session("1", "voice")], vec![merged, gone]);
        assert!(place.on(&topics(), "voice").is_empty());
    }

    #[test]
    fn what_was_merged_without_being_said_ready_is_on_no_topic_any_more() {
        let left = |files| WorktreeInfo {
            remains: Some(Remains {
                files,
                ..Remains::default()
            }),
            ..worktree("voice", "")
        };
        let agent = |status, stopped| SessionInfo {
            status,
            stopped,
            ..session("1", "voice")
        };
        let on = |sessions, worktree| place(sessions, vec![worktree]).on(&topics(), "voice").len();
        // With an agent at rest, one that is stopped, or nobody.
        assert_eq!(on(vec![agent(Status::Done, false)], left(0)), 0);
        assert_eq!(on(vec![agent(Status::Working, true)], left(0)), 0);
        assert_eq!(on(Vec::new(), left(0)), 0);
        // Something is left there, or its agent is at it again.
        assert_eq!(on(Vec::new(), left(1)), 1);
        assert_eq!(on(vec![agent(Status::Working, false)], left(0)), 1);
        // Nothing was done there yet, which is not to be merged.
        assert_eq!(
            on(vec![agent(Status::Idle, false)], worktree("voice", "")),
            1
        );
    }

    #[test]
    fn what_waits_for_the_user_is_on_its_topic_too() {
        let proposal = Proposal {
            summary: "Dictate".to_owned(),
            topic: "voice".to_owned(),
            ..Proposal::default()
        };
        let by = SessionInfo {
            proposals: vec![proposal.clone()],
            ..session("1", "phone")
        };
        let left = WorktreeInfo {
            proposals: vec![proposal],
            ..worktree("", "")
        };
        let place = Place {
            computer: "desk".to_owned(),
            ..place(vec![by], vec![left, worktree("phone", "")])
        };
        let there = place.on(&topics(), "voice");
        assert_eq!(words(&there), ["another proposal, on desk"; 2]);
        let told = refusal("voice", &SessionId::new("9"), &there);
        assert!(told.contains("on the computer desk, a proposal"), "{told}");
        assert!(!told.contains("--to"), "{told}");
    }

    #[test]
    fn whoever_is_refused_is_told_what_it_can_do_with_each() {
        let place = place(
            vec![
                session("7", "voice"),
                SessionInfo {
                    agent: "codex".to_owned(),
                    ..session("8", "voice")
                },
            ],
            vec![worktree("voice", ""), worktree("speech", "voice")],
        );
        let told = refusal("voice", &SessionId::new("9"), &place.on(&topics(), "voice"));
        for part in [
            "session 7 in the worktree voice: its agent is at work",
            "--to 7 gives",
            "session 8 cannot be given",
            "--in speech proposes",
            "--beside",
            "delete no worktree",
        ] {
            assert!(told.contains(part), "{part}: {told}");
        }
    }
}
