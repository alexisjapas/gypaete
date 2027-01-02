//! Where a request that is off topic can go (ADR 0038): what `gypaete
//! propose` answers when it is not told. An agent reads it. It is told how
//! to pass a request on here, and not when its conversation starts: the
//! agents and the worktrees that are there come first in what it reads, and
//! nothing of it is paid for by the conversations that never need it.

use std::fmt::Write as _;

use gypaete_agents::{Agent, agent_in_words, shell_word, shorten};
use gypaete_client::{AgentInfo, Proposal, SessionInfo, WorktreeInfo};

/// How much is said of a model or of what is ready, in characters.
const ABOUT: usize = 160;

/// What the agent of the session `here` is to know to pass a request on.
/// `worktrees` are those of its repository, `agents` are those there are, and
/// `program` is what it typed to run this one.
pub(crate) fn told(
    here: &SessionInfo,
    sessions: &[SessionInfo],
    worktrees: &[WorktreeInfo],
    agents: &[AgentInfo],
    program: &str,
) -> String {
    let there = places(here, sessions, worktrees);
    let propose = format!("{} propose", shell_word(program));
    let mut told = String::new();
    if there.is_empty() {
        let _ = writeln!(
            told,
            "No other agent and no other worktree is there in {}: propose a new one with --name.",
            here.repository
        );
    } else {
        let _ = writeln!(
            told,
            "The other agents and worktrees of {}, with what is known of their work:\n",
            here.repository
        );
        for line in there {
            let _ = writeln!(told, "- {line}");
        }
        let _ = writeln!(
            told,
            "\nLook for the one on the subject of the request: the same feature, or changes to \
             the same code. What belongs to your own work after all is done here. For the \
             rest, the first of these that applies is what to do:\n\
             1. An agent is on that subject: --to <session> hands the request over to it. It is \
             given it when it is at rest, without the user having to do anything. With --now it \
             is given it after the step it is at: only for what would make its work wrong, or to \
             ask it to stop.\n\
             2. A worktree is on that subject and has no agent: --in <worktree> proposes to the \
             user to start one there.\n\
             3. None is: --name <short-name> proposes to the user to start one in a new worktree, \
             made from what the main working tree has checked out: not for what needs work that \
             is not merged there. What is proposed already is not proposed twice."
        );
    }
    let _ = write!(
        told,
        "\n{propose} <one of these> \"<what it is about, in one line>\" <<'END'\n\
         <the message for the other agent>\n\
         END\n\n\
         That message is all the other agent will know of this conversation: give what the user \
         asked for, in their words, and what you know that it needs.\n\n\
         When it is for a topic of this project, which {topics} shows, say so with --topic <name>: \
         a new worktree is then called as the topic, unless you give --name. Gypaete refuses it, \
         and shows the user nothing, when somebody is on that topic already, here or on another \
         computer: it tells you who, and what you can do.\n\n\
         {}\n\n\
         Then tell the user in one line where the request went, and go on with the work here.",
        what_it_runs_with(here, agents),
        topics = format_args!("{} topic list", shell_word(program)),
    );
    told
}

/// How to choose what an agent to start runs with, and what there is to
/// choose from (ADR 0042).
fn what_it_runs_with(here: &SessionInfo, agents: &[AgentInfo]) -> String {
    let kept: Vec<&AgentInfo> = agents
        .iter()
        .filter(|agent| agent.offered && agent.takes_a_request)
        .collect();
    let own = kept.iter().find(|agent| agent.name == here.agent);
    let preferred = kept.iter().find(|agent| agent.preferred);
    let Some(usual) = own.or(preferred).or(kept.first()) else {
        return "--in and --name cannot be used: the user keeps no agent that can be started on a \
                message. Tell them."
            .to_owned();
    };
    let whose = if own.is_some() {
        "your own agent"
    } else {
        "the agent the user starts most"
    };
    let mut told = format!(
        "With --in and --name, say also what the new agent runs with: --agent, --model and \
         --effort, all three. The user reads them before they start it, to judge what it costs \
         and whether it is enough. Take --agent {}, {whose}, unless the user named another one. \
         Take the smallest model that does this task well, and the lowest effort: medium for a \
         feature with a clear scope, less for a small change, more for what is hard or has to be \
         verified. Do not take what you run with yourself for that reason alone.",
        usual.name
    );
    for agent in kept {
        let _ = write!(told, "\n--agent {}", agent.name);
        if agent.models.is_empty() {
            let _ = write!(
                told,
                ": its models are not known here, give the name of one that you know it has"
            );
        }
        // Said once where all of them have the same.
        let shared = agent.models.first().map(|model| &model.efforts);
        let shared =
            shared.filter(|efforts| agent.models.iter().all(|model| model.efforts == **efforts));
        for model in &agent.models {
            let _ = write!(told, "\n  --model {}", shell_word(&model.name));
            if !model.about.is_empty() {
                let _ = write!(told, ": {}", shorten(&model.about, ABOUT));
            }
            if shared.is_none() {
                let _ = write!(told, "; --effort {}", model.efforts.join(", "));
            }
        }
        if let Some(efforts) = shared {
            let _ = write!(told, "\n  --effort {}", efforts.join(", "));
        }
    }
    told
}

/// One line for each agent of the repository but the one `here`, and for
/// each worktree that has none.
fn places(here: &SessionInfo, sessions: &[SessionInfo], worktrees: &[WorktreeInfo]) -> Vec<String> {
    let mut lines = Vec::new();
    // Where worktrees are put together to be merged is no place to work.
    let is_a_place = |worktree: &&WorktreeInfo| !worktree.missing && worktree.together.is_none();
    for worktree in worktrees.iter().filter(is_a_place) {
        let agents: Vec<&SessionInfo> = sessions
            .iter()
            .filter(|session| {
                session.repository == worktree.repository
                    && session.worktree == worktree.name
                    && session.exit.is_none()
                    && !session.agent.is_empty()
            })
            .collect();
        let is_main = worktree.name.is_empty();
        let name = if is_main {
            "the main working tree"
        } else {
            &worktree.name
        };
        let ready = worktree.readiness.as_ref();
        let is_merged = ready.is_some_and(gypaete_client::Readiness::is_merged);
        let mut about = String::new();
        if !is_main && !worktree.branch.is_empty() && worktree.branch != worktree.name {
            let _ = write!(about, ", branch {}", worktree.branch);
        }
        if !worktree.topic.is_empty() && worktree.topic != worktree.name {
            let _ = write!(about, ", for the topic {}", worktree.topic);
        }
        if let Some(ready) = ready {
            let state = if is_merged {
                "merged already"
            } else {
                "said to be ready"
            };
            let _ = write!(about, ", {state}");
            if !ready.summary.is_empty() {
                let _ = write!(about, ": {:?}", shorten(&ready.summary, ABOUT));
            }
        }
        for agent in agents.iter().filter(|agent| agent.id != here.id) {
            let known = Agent::from_name(&agent.agent);
            let option = if known.is_some_and(Agent::takes_messages) {
                format!("--to {}", agent.id)
            } else {
                "cannot be handed a request: tell the user to ask it there".to_owned()
            };
            lines.push(format!(
                "{name}{about}; {}; {option}",
                agent_in_words(agent)
            ));
        }
        // What was merged is about to be removed, and nobody works in the
        // main working tree unless the user puts them there.
        if agents.is_empty() && !is_main && !is_merged {
            lines.push(format!(
                "{name}{about}; no agent; --in {}",
                shell_word(&worktree.name)
            ));
        }
    }
    // What waits for the user to start it, but for what it proposed itself.
    for session in sessions.iter().filter(|one| one.id != here.id) {
        if session.repository == here.repository {
            let by = format!("the agent of session {0}; --to {0}", session.id);
            lines.extend(session.proposals.iter().map(|one| proposed(one, &by)));
        }
    }
    let left = worktrees.iter().flat_map(|worktree| &worktree.proposals);
    lines.extend(left.map(|one| proposed(one, "an agent that is closed; leave it to the user")));
    lines
}

/// The line of what waits for the user to start it.
fn proposed(proposal: &Proposal, by: &str) -> String {
    let name = match &*proposal.worktree {
        "" => &proposal.name,
        worktree => worktree,
    };
    let topic = match &*proposal.topic {
        "" => String::new(),
        topic if topic == name => String::new(),
        topic => format!(", for the topic {topic}"),
    };
    format!(
        "{name}{topic}; proposed to the user, who did not start it yet: {:?}, by {by}",
        shorten(&proposal.summary, ABOUT)
    )
}

#[cfg(test)]
mod tests {
    use gypaete_client::{AgentModel, Readiness, Status};

    use super::*;
    use crate::tests::session;

    fn agent(id: &str, worktree: &str, status: Status) -> SessionInfo {
        SessionInfo {
            repository: "app".to_owned(),
            worktree: worktree.to_owned(),
            agent: "claude".to_owned(),
            status,
            ..session(id, "claude", "/")
        }
    }

    fn worktree(name: &str) -> WorktreeInfo {
        WorktreeInfo {
            repository: "app".to_owned(),
            name: name.to_owned(),
            branch: if name.is_empty() { "main" } else { name }.to_owned(),
            ..WorktreeInfo::default()
        }
    }

    #[test]
    fn each_agent_and_each_worktree_without_one_is_told_with_what_to_type() {
        let here = agent("1", "scroll", Status::Working);
        let sessions = [
            here.clone(),
            SessionInfo {
                title: "✳ Turn the \"bones\"".to_owned(),
                status_detail: "They turn.".to_owned(),
                ..agent("2", "bones", Status::Done)
            },
            SessionInfo {
                stopped: true,
                proposals: vec![Proposal {
                    name: "speech".to_owned(),
                    topic: "voice".to_owned(),
                    summary: "Dictate".to_owned(),
                    ..Proposal::default()
                }],
                ..agent("3", "", Status::None)
            },
            SessionInfo {
                agent: "codex".to_owned(),
                ..agent("4", "tray", Status::Working)
            },
            // A shell is no agent.
            SessionInfo {
                agent: String::new(),
                ..agent("5", "docs", Status::None)
            },
        ];
        let docs = WorktreeInfo {
            branch: "docs/all".to_owned(),
            readiness: Some(Readiness {
                summary: "Everything is written".to_owned(),
                ahead: 1,
                ..Readiness::default()
            }),
            ..worktree("docs")
        };
        let gone = WorktreeInfo {
            missing: true,
            ..worktree("gone")
        };
        let worktrees = [
            worktree(""),
            worktree("bones"),
            docs,
            gone,
            worktree("scroll"),
            WorktreeInfo {
                topic: "icon".to_owned(),
                ..worktree("tray")
            },
        ];
        assert_eq!(
            places(&here, &sessions, &worktrees),
            [
                "the main working tree; its agent is stopped, the user can start it again; --to 3",
                "bones; its agent is at rest, on \"Turn the \\\"bones\\\"\", said last \
                 \"They turn.\"; --to 2",
                "docs, branch docs/all, said to be ready: \"Everything is written\"; no agent; \
                 --in docs",
                "tray, for the topic icon; its agent is at work; cannot be handed a request: tell \
                 the user to ask it there",
                "speech, for the topic voice; proposed to the user, who did not start it yet: \
                 \"Dictate\", by the agent of session 3; --to 3",
            ]
        );
        let told = told(&here, &sessions, &worktrees, &[], "/opt/some where/gypaete");
        assert!(told.contains("\n'/opt/some where/gypaete' propose <one of these> "));
        assert!(told.contains("cannot be used"), "{told}");
    }

    #[test]
    fn what_there_is_to_choose_from_is_told_with_how_to_choose() {
        let model = |name: &str, about: &str, efforts: &[&str]| AgentModel {
            name: name.to_owned(),
            about: about.to_owned(),
            efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
            ..AgentModel::default()
        };
        let kept = |name: &str, models: Vec<AgentModel>| AgentInfo {
            name: name.to_owned(),
            offered: true,
            takes_a_request: true,
            converses: false,
            models,
            ..AgentInfo::default()
        };
        let agents = [
            kept(
                "claude",
                vec![
                    model("opus", "most coding", &["low", "high"]),
                    model("opus[1m]", "", &["low", "high"]),
                ],
            ),
            kept(
                "codex",
                vec![
                    model("small", "easier tasks", &["low"]),
                    model("large", "", &["low", "max"]),
                ],
            ),
            // One that is known, and that the user does not keep.
            AgentInfo {
                offered: false,
                ..kept("vibe", Vec::new())
            },
        ];
        let here = agent("1", "scroll", Status::Working);
        let told = what_it_runs_with(&here, &agents);
        assert!(
            told.contains("Take --agent claude, your own agent, unless"),
            "{told}"
        );
        assert!(
            told.ends_with(
                "\n--agent claude\n  --model opus: most coding\n  --model 'opus[1m]'\n  \
                 --effort low, high\n--agent codex\n  --model small: easier tasks; --effort \
                 low\n  --model large; --effort low, max"
            ),
            "{told}"
        );
        // Its own is not kept.
        let told = what_it_runs_with(&here, &agents[1..]);
        assert!(
            told.contains("Take --agent codex, the agent the user"),
            "{told}"
        );
    }

    #[test]
    fn with_nobody_else_there_is_only_a_new_one_to_propose() {
        let here = agent("1", "scroll", Status::Working);
        let worktrees = [worktree(""), worktree("scroll")];
        let told = told(
            &here,
            std::slice::from_ref(&here),
            &worktrees,
            &[],
            "gypaete",
        );
        assert!(told.contains("with --name."), "{told}");
        assert!(!told.contains("--to "), "{told}");
    }
}
