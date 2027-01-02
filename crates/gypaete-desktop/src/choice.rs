//! What a session that an agent proposed is started with, and what there is
//! to choose from (ADR 0042). Nothing of the window is here.

use gypaete_client::{AgentChoice, AgentInfo, AgentModel, Proposal};

/// What is chosen, in the order it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Agent,
    Model,
    Effort,
}

impl Part {
    pub(crate) const ALL: [Self; 3] = [Self::Agent, Self::Model, Self::Effort];

    /// What the menu calls it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Model => "Model",
            Self::Effort => "Effort",
        }
    }
}

/// One of the things there is to choose from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) label: String,
    pub(crate) chosen: bool,
    /// What is chosen once it is.
    pub(crate) then: AgentChoice,
}

/// What an agent proposed to start it with.
pub(crate) fn proposed(proposal: &Proposal) -> AgentChoice {
    AgentChoice {
        agent: proposal.agent.clone(),
        model: proposal.model.clone(),
        effort: proposal.effort.clone(),
    }
}

/// Whether anything can be chosen. A daemon from before ADR 0042 says of no
/// agent that it can be, and would not read what was.
pub(crate) fn can_be_changed(agents: &[AgentInfo]) -> bool {
    agents.iter().any(|agent| agent.takes_a_request)
}

fn find<'a>(agents: &'a [AgentInfo], name: &str) -> Option<&'a AgentInfo> {
    agents.iter().find(|agent| agent.name == name)
}

fn model_of<'a>(agents: &'a [AgentInfo], choice: &AgentChoice) -> Option<&'a AgentModel> {
    let models = &find(agents, &choice.agent)?.models;
    models.iter().find(|model| model.name == choice.model)
}

/// What the agent is called.
pub(crate) fn agent_label(agents: &[AgentInfo], choice: &AgentChoice) -> String {
    find(agents, &choice.agent).map_or_else(|| choice.agent.clone(), |agent| agent.label.clone())
}

/// The model and the effort, as far as they are said.
pub(crate) fn model_and_effort(agents: &[AgentInfo], choice: &AgentChoice) -> String {
    let model = model_of(agents, choice).map_or(&choice.model, |model| &model.label);
    let said = [model, &choice.effort];
    let said: Vec<&str> = said.into_iter().map(String::as_str).collect();
    said.into_iter()
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The effort a model has after another choice: the one that was, when it
/// has it, and otherwise its usual one.
fn effort_with(model: &AgentModel, effort: &str) -> String {
    if model.efforts.iter().any(|known| known == effort) {
        effort.to_owned()
    } else {
        model.usual_effort.clone()
    }
}

/// What is chosen once the agent is: what was proposed for the one that was,
/// and the first model of another.
fn with_agent(agent: &AgentInfo, choice: &AgentChoice, proposed: &AgentChoice) -> AgentChoice {
    if agent.name == choice.agent {
        return choice.clone();
    }
    if agent.name == proposed.agent {
        return proposed.clone();
    }
    let first = agent.models.first();
    AgentChoice {
        agent: agent.name.clone(),
        model: first.map(|model| model.name.clone()).unwrap_or_default(),
        effort: first.map_or_else(String::new, |model| effort_with(model, &choice.effort)),
    }
}

/// What was chosen on one computer, on another that has these agents: the same
/// agent if it can be started there, with its model if that one is listed, and
/// otherwise what is `usual` there.
pub(crate) fn carried(
    agents: &[AgentInfo],
    choice: &AgentChoice,
    usual: &AgentChoice,
) -> AgentChoice {
    let same = find(agents, &choice.agent);
    if !same.is_some_and(|agent| agent.offered && agent.installed && agent.takes_a_request) {
        return usual.clone();
    }
    if choice.model.is_empty() {
        return choice.clone();
    }
    match model_of(agents, choice) {
        Some(model) => AgentChoice {
            effort: effort_with(model, &choice.effort),
            ..choice.clone()
        },
        None => AgentChoice {
            agent: choice.agent.clone(),
            ..AgentChoice::default()
        },
    }
}

/// What was chosen for a proposal, on the computer that it comes from: what
/// was proposed, when that one does not have it. It can have been chosen among
/// what another computer has. What was proposed can always be started there, as
/// far as its agent knew.
pub(crate) fn brought_back(
    agents: &[AgentInfo],
    choice: &AgentChoice,
    proposed: &AgentChoice,
) -> AgentChoice {
    let is_proposed = choice.agent == proposed.agent
        && (choice.model == proposed.model || choice.model.is_empty());
    let is_there = || match find(agents, &choice.agent) {
        Some(agent) if choice.model.is_empty() => agent.installed,
        Some(agent) => agent.installed && model_of(agents, choice).is_some(),
        None => false,
    };
    if is_proposed || is_there() {
        choice.clone()
    } else {
        proposed.clone()
    }
}

/// What there is to choose from for one part, with what is chosen now. What
/// is not listed and was proposed is there too: it can be come back to.
pub(crate) fn entries(
    part: Part,
    agents: &[AgentInfo],
    choice: &AgentChoice,
    proposed: &AgentChoice,
) -> Vec<Entry> {
    match part {
        Part::Agent => agents
            .iter()
            .filter(|agent| {
                (agent.offered && agent.installed && agent.takes_a_request)
                    || agent.name == choice.agent
                    || agent.name == proposed.agent
            })
            .map(|agent| Entry {
                label: agent.label.clone(),
                chosen: agent.name == choice.agent,
                then: with_agent(agent, choice, proposed),
            })
            .collect(),
        Part::Model => {
            let listed = find(agents, &choice.agent).map_or(&[][..], |agent| &agent.models);
            let mut entries: Vec<Entry> = listed
                .iter()
                .map(|model| Entry {
                    label: model.label.clone(),
                    chosen: model.name == choice.model,
                    then: AgentChoice {
                        model: model.name.clone(),
                        effort: effort_with(model, &choice.effort),
                        ..choice.clone()
                    },
                })
                .collect();
            let mut others = vec![choice];
            if proposed.agent == choice.agent && proposed.model != choice.model {
                others.push(proposed);
            }
            for other in others {
                if !listed.iter().any(|model| model.name == other.model) {
                    entries.push(Entry {
                        label: or_usual(&other.model, "its usual one"),
                        chosen: other.model == choice.model,
                        then: AgentChoice {
                            model: other.model.clone(),
                            ..choice.clone()
                        },
                    });
                }
            }
            entries
        }
        Part::Effort => {
            // Those of a model that is not listed are those of the others.
            let model =
                model_of(agents, choice).or_else(|| find(agents, &choice.agent)?.models.first());
            let mut efforts = model.map(|model| model.efforts.clone()).unwrap_or_default();
            if !efforts.contains(&choice.effort) {
                efforts.push(choice.effort.clone());
            }
            efforts
                .into_iter()
                .map(|effort| Entry {
                    label: or_usual(&effort, "its usual one"),
                    chosen: effort == choice.effort,
                    then: AgentChoice {
                        effort,
                        ..choice.clone()
                    },
                })
                .collect()
        }
    }
}

fn or_usual(name: &str, usual: &str) -> String {
    if name.is_empty() { usual } else { name }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, efforts: &[&str]) -> AgentModel {
        AgentModel {
            name: name.to_owned(),
            label: name.to_uppercase(),
            efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
            usual_effort: efforts
                .first()
                .map(|&first| first.to_owned())
                .unwrap_or_default(),
            ..AgentModel::default()
        }
    }

    fn agent(name: &str, offered: bool, models: Vec<AgentModel>) -> AgentInfo {
        AgentInfo {
            name: name.to_owned(),
            label: name.to_owned(),
            installed: true,
            offered,
            takes_a_request: name != "vibe",
            converses: name == "claude",
            models,
            ..AgentInfo::default()
        }
    }

    fn agents() -> Vec<AgentInfo> {
        vec![
            agent(
                "claude",
                true,
                vec![model("opus", &["low", "high"]), model("haiku", &["low"])],
            ),
            agent("codex", true, vec![model("luna", &["medium", "high"])]),
            agent("vibe", true, Vec::new()),
        ]
    }

    fn choice(agent: &str, model: &str, effort: &str) -> AgentChoice {
        AgentChoice {
            agent: agent.to_owned(),
            model: model.to_owned(),
            effort: effort.to_owned(),
        }
    }

    fn labels(part: Part, agents: &[AgentInfo], now: &AgentChoice) -> Vec<String> {
        let mark = |entry: &Entry| if entry.chosen { "*" } else { "" };
        entries(part, agents, now, now)
            .iter()
            .map(|entry| format!("{}{}", mark(entry), entry.label))
            .collect()
    }

    #[test]
    fn what_is_kept_can_be_chosen() {
        let (mut agents, now) = (agents(), choice("claude", "opus", "high"));
        assert_eq!(labels(Part::Agent, &agents, &now), ["*claude", "codex"]);
        assert_eq!(labels(Part::Model, &agents, &now), ["*OPUS", "HAIKU"]);
        assert_eq!(labels(Part::Effort, &agents, &now), ["low", "*high"]);
        assert_eq!(model_and_effort(&agents, &now), "OPUS, high");
        agents[1].offered = false;
        assert_eq!(labels(Part::Agent, &agents, &now), ["*claude"]);
        // A model that is said by its whole name.
        let precise = choice("claude", "opus-5", "max");
        assert_eq!(
            labels(Part::Model, &agents, &precise),
            ["OPUS", "HAIKU", "*opus-5"]
        );
        assert_eq!(
            labels(Part::Effort, &agents, &precise),
            ["low", "high", "*max"]
        );
        // What an older agent proposed says neither.
        let nothing = choice("claude", "", "");
        assert_eq!(model_and_effort(&agents, &nothing), "");
        assert_eq!(
            labels(Part::Model, &agents, &nothing),
            ["OPUS", "HAIKU", "*its usual one"]
        );
    }

    #[test]
    fn what_goes_together_follows() {
        let agents = agents();
        let proposed = choice("claude", "opus", "high");
        let then = |part, now: &AgentChoice, label: &str| {
            entries(part, &agents, now, &proposed)
                .into_iter()
                .find(|entry| entry.label == label)
                .expect("it can be chosen")
                .then
        };
        // Another agent brings its first model, with the same effort.
        let codex = then(Part::Agent, &proposed, "codex");
        assert_eq!(codex, choice("codex", "luna", "high"));
        // Back to the first one is back to what was proposed.
        assert_eq!(then(Part::Agent, &codex, "claude"), proposed);
        // An effort the model does not have.
        let haiku = then(Part::Model, &proposed, "HAIKU");
        assert_eq!(haiku, choice("claude", "haiku", "low"));
        // One whose models are not known.
        let unknown = [agents[0].clone(), agent("codex", true, Vec::new())];
        let entry = &entries(Part::Agent, &unknown, &proposed, &proposed)[1];
        assert_eq!(entry.then, choice("codex", "", ""));
    }

    #[test]
    fn what_was_chosen_goes_to_a_computer_that_has_it() {
        let (mut there, usual) = (agents(), choice("codex", "", ""));
        let to = |there: &[AgentInfo], now: &AgentChoice| carried(there, now, &usual);
        let now = choice("claude", "opus", "high");
        assert_eq!(to(&there, &now), now);
        // An effort, then a model, that it does not have.
        let most = choice("claude", "opus", "max");
        assert_eq!(to(&there, &most), choice("claude", "opus", "low"));
        let newer = choice("claude", "sonnet", "high");
        assert_eq!(to(&there, &newer), choice("claude", "", ""));
        there[0].installed = false;
        assert_eq!(to(&there, &now), usual);
    }

    #[test]
    fn what_only_the_other_computer_has_is_not_brought_back() {
        let (mut here, proposed) = (agents(), choice("claude", "opus-5", "high"));
        let back = |here: &[AgentInfo], now: &AgentChoice| brought_back(here, now, &proposed);
        let haiku = choice("claude", "haiku", "low");
        assert_eq!(back(&here, &haiku), haiku);
        // What was proposed can be a model that is not listed.
        assert_eq!(back(&here, &proposed), proposed);
        assert_eq!(back(&here, &choice("claude", "sonnet", "")), proposed);
        assert_eq!(back(&here, &choice("gemini", "pro", "")), proposed);
        let codex = choice("codex", "luna", "high");
        assert_eq!(back(&here, &codex), codex);
        here[1].installed = false;
        assert_eq!(back(&here, &codex), proposed);
    }

    #[test]
    fn an_older_daemon_offers_no_choice() {
        assert!(can_be_changed(&agents()));
        assert!(!can_be_changed(&[agent("vibe", true, Vec::new())]));
    }
}
