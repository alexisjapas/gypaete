//! Auto-mode: topics started in batches, and merged (ADR 0070).

use crate::message::{AgentChoice, StartSession, start_from_wire, start_to_wire};
use crate::{ProtocolError, wire};

/// The most topics of a batch, whatever the user chooses.
pub const MOST_OF_A_BATCH: u32 = 9;

/// What is asked about the auto-mode of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoRequest {
    Begin(BeginAuto),
    /// With `now`, nothing more is started nor merged. Otherwise the batch
    /// under way is brought to its end first.
    Stop {
        now: bool,
    },
    /// The most topics of a batch from now on, from 1 to
    /// [`MOST_OF_A_BATCH`].
    SetMost(u32),
    /// What one that is over came to was read.
    Dismiss,
    /// Which topics should merge without a conflict is to be said in
    /// [`Auto::foresight`].
    Foresee(ForeseeTopics),
    /// From a newer client.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BeginAuto {
    /// The topics that may be taken, by name, those that matter most first.
    pub topics: Vec<String>,
    /// What their agents run with.
    pub choice: AgentChoice,
    /// Batch after batch, until nothing can start. Otherwise one batch.
    pub keep_going: bool,
    /// What the sessions are given.
    pub start: StartSession,
}

/// Topics that the user may start together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForeseeTopics {
    /// By name, those that matter most first.
    pub topics: Vec<String>,
    /// What the session that foresees is given.
    pub start: StartSession,
    /// Chosen by the client, which finds it again in [`Foresight::marks`].
    pub mark: u64,
}

/// What is foreseen of a topic: the files the work on it would change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForeseenTopic {
    pub name: String,
    /// `None` when they cannot be told.
    pub files: Option<Vec<String>>,
}

/// The auto-mode of a repository ([`crate::WorktreeInfo::auto`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Auto {
    /// The most topics of a batch.
    pub most: u32,
    /// `None` when none runs, and once what it came to was read.
    pub run: Option<AutoRun>,
    /// `None` when nothing was asked of this daemon.
    pub foresight: Option<Foresight>,
}

/// Which topics should merge without a conflict, for those the user starts
/// together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Foresight {
    /// The requests it is the answer to, the last ones only.
    pub marks: Vec<u64>,
    /// It is being looked for: nothing else is said yet.
    pub looking: bool,
    /// Why it cannot be told; empty otherwise.
    pub failure: String,
    pub topics: Vec<TopicForesight>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopicForesight {
    pub name: String,
    /// It is of the largest set where no two change a same file, ideas left
    /// out.
    pub together: bool,
    /// The files it would change cannot be told.
    pub unknown: bool,
    /// Work that is under way changes some of the same files.
    pub taken: bool,
    /// The others that would change some of the same files, by name.
    pub shares_with: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoRun {
    pub step: AutoStep,
    /// What there is to say of the step.
    pub words: String,
    pub keep_going: bool,
    /// It ends with the batch under way.
    pub stopping: bool,
    /// The number of the batch, from 1.
    pub batch: u32,
    pub topics: Vec<AutoTopic>,
    /// When the limit that is waited for starts again, in seconds since the
    /// Unix epoch; 0 when none is.
    pub until: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoStep {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    /// What the next batch is made of is being looked for.
    Foreseeing,
    /// Agents work on the topics of the batch.
    Working,
    /// What is ready is put together, tested and merged.
    Merging,
    /// The next batch waits for a limit of the account to start again.
    Limited,
    Over,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoTopic {
    pub name: String,
    pub title: String,
    /// Empty until it has one.
    pub worktree: String,
    pub state: AutoState,
    /// Why, when there is a reason to give.
    pub words: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoState {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    /// For a later batch.
    Later,
    /// Its agent works, or its reviewer.
    Working,
    /// It cannot go on without the user.
    NeedsYou,
    Ready,
    Merged,
    /// It is not merged by itself.
    LeftOut,
}

const STEPS: [(AutoStep, wire::auto_run::Step); 6] = {
    use wire::auto_run::Step;
    [
        (AutoStep::Unknown, Step::Unspecified),
        (AutoStep::Foreseeing, Step::Foreseeing),
        (AutoStep::Working, Step::Working),
        (AutoStep::Merging, Step::Merging),
        (AutoStep::Limited, Step::Limited),
        (AutoStep::Over, Step::Over),
    ]
};

const STATES: [(AutoState, wire::auto_topic::State); 7] = {
    use wire::auto_topic::State;
    [
        (AutoState::Unknown, State::Unspecified),
        (AutoState::Later, State::Later),
        (AutoState::Working, State::Working),
        (AutoState::NeedsYou, State::NeedsYou),
        (AutoState::Ready, State::Ready),
        (AutoState::Merged, State::Merged),
        (AutoState::LeftOut, State::LeftOut),
    ]
};

/// The other side of a pair, or what stands for what is not known.
fn there<A: Copy + PartialEq, B: Copy + Default>(pairs: &[(A, B)], one: A) -> B {
    let found = pairs.iter().find(|(known, _)| *known == one);
    found.map(|(_, other)| *other).unwrap_or_default()
}

fn back<A: Copy + Default, B: Copy + PartialEq>(pairs: &[(A, B)], one: B) -> A {
    let found = pairs.iter().find(|(_, known)| *known == one);
    found.map(|(other, _)| *other).unwrap_or_default()
}

pub(crate) fn request_to_wire(repository: &str, request: &AutoRequest) -> wire::AutoRequest {
    use wire::auto_request::Body;
    let body = match request {
        AutoRequest::Begin(begin) => Some(Body::Begin(wire::BeginAuto {
            topics: begin.topics.clone(),
            choice: Some(wire::AgentChoice {
                agent: begin.choice.agent.clone(),
                model: begin.choice.model.clone(),
                effort: begin.choice.effort.clone(),
            }),
            keep_going: begin.keep_going,
            start: Some(start_to_wire(&begin.start)),
        })),
        AutoRequest::Stop { now } => Some(Body::Stop(wire::StopAuto { now: *now })),
        AutoRequest::SetMost(most) => Some(Body::Most(*most)),
        AutoRequest::Dismiss => Some(Body::Dismiss(wire::DismissAuto {})),
        AutoRequest::Foresee(foresee) => Some(Body::Foresee(wire::ForeseeTopics {
            topics: foresee.topics.clone(),
            start: Some(start_to_wire(&foresee.start)),
            mark: foresee.mark,
        })),
        AutoRequest::Unknown => None,
    };
    wire::AutoRequest {
        repository: repository.to_owned(),
        body,
    }
}

pub(crate) fn request_from_wire(
    request: wire::AutoRequest,
) -> Result<(String, AutoRequest), ProtocolError> {
    use wire::auto_request::Body;
    let body = match request.body {
        Some(Body::Begin(begin)) => {
            let choice = begin.choice.unwrap_or_default();
            AutoRequest::Begin(BeginAuto {
                topics: begin.topics,
                choice: AgentChoice {
                    agent: choice.agent,
                    model: choice.model,
                    effort: choice.effort,
                },
                keep_going: begin.keep_going,
                start: start_from_wire(begin.start.unwrap_or_default())?,
            })
        }
        Some(Body::Stop(stop)) => AutoRequest::Stop { now: stop.now },
        Some(Body::Most(most)) => AutoRequest::SetMost(most),
        Some(Body::Dismiss(_)) => AutoRequest::Dismiss,
        Some(Body::Foresee(foresee)) => AutoRequest::Foresee(ForeseeTopics {
            topics: foresee.topics,
            start: start_from_wire(foresee.start.unwrap_or_default())?,
            mark: foresee.mark,
        }),
        None => AutoRequest::Unknown,
    };
    Ok((request.repository, body))
}

pub(crate) fn foreseen_to_wire(topics: &[ForeseenTopic]) -> wire::Foreseen {
    let topic = |topic: &ForeseenTopic| wire::foreseen::Topic {
        name: topic.name.clone(),
        files: topic.files.clone().unwrap_or_default(),
        unknown: topic.files.is_none(),
    };
    wire::Foreseen {
        topics: topics.iter().map(topic).collect(),
    }
}

pub(crate) fn foreseen_from_wire(foreseen: wire::Foreseen) -> Vec<ForeseenTopic> {
    let topic = |topic: wire::foreseen::Topic| ForeseenTopic {
        name: topic.name,
        files: (!topic.unknown).then_some(topic.files),
    };
    foreseen.topics.into_iter().map(topic).collect()
}

fn foresight_to_wire(foresight: &Foresight) -> wire::Foresight {
    let topic = |topic: &TopicForesight| wire::foresight::Topic {
        name: topic.name.clone(),
        together: topic.together,
        unknown: topic.unknown,
        taken: topic.taken,
        shares_with: topic.shares_with.clone(),
    };
    wire::Foresight {
        marks: foresight.marks.clone(),
        looking: foresight.looking,
        failure: foresight.failure.clone(),
        topics: foresight.topics.iter().map(topic).collect(),
    }
}

fn foresight_from_wire(foresight: wire::Foresight) -> Foresight {
    let topic = |topic: wire::foresight::Topic| TopicForesight {
        name: topic.name,
        together: topic.together,
        unknown: topic.unknown,
        taken: topic.taken,
        shares_with: topic.shares_with,
    };
    Foresight {
        marks: foresight.marks,
        looking: foresight.looking,
        failure: foresight.failure,
        topics: foresight.topics.into_iter().map(topic).collect(),
    }
}

pub(crate) fn auto_to_wire(auto: &Auto) -> wire::Auto {
    let topic = |topic: &AutoTopic| wire::AutoTopic {
        name: topic.name.clone(),
        title: topic.title.clone(),
        worktree: topic.worktree.clone(),
        state: there(&STATES, topic.state).into(),
        words: topic.words.clone(),
    };
    wire::Auto {
        most: auto.most,
        run: auto.run.as_ref().map(|run| wire::AutoRun {
            step: there(&STEPS, run.step).into(),
            words: run.words.clone(),
            keep_going: run.keep_going,
            stopping: run.stopping,
            batch: run.batch,
            topics: run.topics.iter().map(topic).collect(),
            until: run.until,
        }),
        foresight: auto.foresight.as_ref().map(foresight_to_wire),
    }
}

pub(crate) fn auto_from_wire(auto: wire::Auto) -> Auto {
    let topic = |topic: wire::AutoTopic| AutoTopic {
        state: back(&STATES, topic.state()),
        name: topic.name,
        title: topic.title,
        worktree: topic.worktree,
        words: topic.words,
    };
    Auto {
        most: auto.most,
        run: auto.run.map(|run| AutoRun {
            step: back(&STEPS, run.step()),
            words: run.words,
            keep_going: run.keep_going,
            stopping: run.stopping,
            batch: run.batch,
            topics: run.topics.into_iter().map(topic).collect(),
            until: run.until,
        }),
        foresight: auto.foresight.map(foresight_from_wire),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_and_state_goes_and_comes_back() {
        for (step, _) in STEPS {
            for (state, _) in STATES {
                let auto = Auto {
                    most: 4,
                    run: Some(AutoRun {
                        step,
                        words: "why".to_owned(),
                        keep_going: true,
                        stopping: true,
                        batch: 2,
                        topics: vec![AutoTopic {
                            name: "one".to_owned(),
                            title: "One".to_owned(),
                            worktree: "feat-one".to_owned(),
                            state,
                            words: "a reason".to_owned(),
                        }],
                        until: 1_800_000_000,
                    }),
                    foresight: Some(Foresight {
                        marks: vec![1, u64::MAX],
                        looking: true,
                        failure: "a reason".to_owned(),
                        topics: vec![TopicForesight {
                            name: "one".to_owned(),
                            together: true,
                            unknown: true,
                            taken: true,
                            shares_with: vec!["two".to_owned()],
                        }],
                    }),
                };
                assert_eq!(auto_from_wire(auto_to_wire(&auto)), auto);
            }
        }
    }
}
