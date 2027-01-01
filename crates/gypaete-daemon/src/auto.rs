//! Auto-mode (ADR 0070): what is known of the one of each repository, and
//! what is kept of it from one daemon to the next. What comes next is decided
//! in [`crate::registry`], and what takes git is in [`look`].
//!
//! It is kept with the sessions, by runtime directory: those of its agents
//! are named in it, and are only known there.

pub(crate) mod batch;
pub(crate) mod look;

use std::collections::BTreeMap;
use std::path::Path;

use gypaete_proto::{
    AgentChoice, Auto, AutoRun, AutoState, AutoStep, AutoTopic, MOST_OF_A_BATCH, SessionId,
};
use serde_json::{Value, json};

use crate::files::Keeper;

const FILE_NAME: &str = "auto.json";

/// The version of the file this program writes. A file of another version is
/// left alone.
const FILE_VERSION: u64 = 1;

/// One that runs, or that is over and was not read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) repository: String,
    /// The topics the user ticked that have no agent yet, in their order.
    pub(crate) topics: Vec<String>,
    /// What their agents run with.
    pub(crate) choice: AgentChoice,
    pub(crate) keep_going: bool,
    /// It ends with the batch under way.
    pub(crate) stopping: bool,
    pub(crate) step: AutoStep,
    /// What there is to say of the step.
    pub(crate) words: String,
    /// When the limit it waits for starts again.
    pub(crate) until: i64,
    /// The number of the batch, from 1.
    pub(crate) batch: u32,
    /// The topics that were started, of every batch.
    pub(crate) members: Vec<Member>,
    /// The session that foresees what each topic would change.
    pub(crate) foresees: Option<SessionId>,
    /// An agent was asked to repair the merge of this batch: it is once.
    pub(crate) repaired: bool,
}

/// A topic that has an agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) topic: String,
    pub(crate) title: String,
    pub(crate) branch: String,
    /// Empty until its session is there.
    pub(crate) worktree: String,
    pub(crate) session: Option<SessionId>,
    pub(crate) batch: u32,
    pub(crate) state: AutoState,
    /// Why, when there is a reason to give.
    pub(crate) words: String,
    /// It is not merged by itself at this commit, for this reason.
    pub(crate) held: Option<(String, String)>,
    /// When its agent was told what its topic lacks, in milliseconds since
    /// the Unix epoch, and why: it is once.
    pub(crate) told: Option<(u64, String)>,
}

impl Member {
    /// Nothing more comes of it.
    pub(crate) fn is_merged(&self) -> bool {
        self.state == AutoState::Merged
    }
}

impl Run {
    pub(crate) fn is_over(&self) -> bool {
        self.step == AutoStep::Over
    }

    /// Those that are not merged.
    pub(crate) fn left(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|member| !member.is_merged())
    }

    /// Whether something of the batch under way was merged.
    pub(crate) fn has_merged(&self) -> bool {
        let mut all = self.members.iter();
        all.any(|member| member.batch == self.batch && member.is_merged())
    }

    /// What clients are told of it.
    pub(crate) fn described(&self) -> AutoRun {
        let members = self.members.iter().map(|member| AutoTopic {
            name: member.topic.clone(),
            title: member.title.clone(),
            worktree: member.worktree.clone(),
            state: member.state,
            words: member.words.clone(),
        });
        let later = self.topics.iter().map(|name| AutoTopic {
            name: name.clone(),
            state: AutoState::Later,
            ..AutoTopic::default()
        });
        AutoRun {
            step: self.step,
            words: self.words.clone(),
            keep_going: self.keep_going,
            stopping: self.stopping,
            batch: self.batch,
            topics: members.chain(later).collect(),
            until: self.until,
        }
    }
}

/// What is kept from one daemon to the next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) runs: Vec<Run>,
    /// The most topics of a batch, for the repositories where the user chose.
    pub(crate) most: BTreeMap<String, u32>,
}

impl Known {
    pub(crate) fn most_of(&self, repository: &str) -> u32 {
        self.most
            .get(repository)
            .copied()
            .unwrap_or(MOST_OF_A_BATCH)
    }

    pub(crate) fn of(&self, repository: &str) -> Option<&Run> {
        self.runs.iter().find(|run| run.repository == repository)
    }

    pub(crate) fn of_mut(&mut self, repository: &str) -> Option<&mut Run> {
        let mut runs = self.runs.iter_mut();
        runs.find(|run| run.repository == repository)
    }

    /// What clients are told of a repository.
    pub(crate) fn described(&self, repository: &str) -> Auto {
        Auto {
            most: self.most_of(repository),
            run: self.of(repository).map(Run::described),
        }
    }
}

/// The file they are kept in.
pub(crate) struct Kept {
    file: Keeper,
}

impl Kept {
    /// Reads what is kept in `directory`. What cannot be used is left alone
    /// until something else is to be kept.
    pub(crate) fn open(directory: &Path) -> (Self, Known) {
        let path = directory.join(FILE_NAME);
        let text = crate::files::read(&path).unwrap_or_else(|error| {
            log::warn!("{}", error.message);
            None
        });
        let known = text.map(|text| {
            parse(&text).unwrap_or_else(|reason| {
                log::warn!("{} cannot be used: {reason}", path.display());
                Known::default()
            })
        });
        let kept = Self {
            file: Keeper::new(directory, FILE_NAME),
        };
        (kept, known.unwrap_or_default())
    }

    /// Has it written, without waiting for it.
    pub(crate) fn write(&self, known: &Known) {
        self.file.write(render(known));
    }
}

const STEPS: [(AutoStep, &str); 5] = [
    (AutoStep::Foreseeing, "foreseeing"),
    (AutoStep::Working, "working"),
    (AutoStep::Merging, "merging"),
    (AutoStep::Limited, "limited"),
    (AutoStep::Over, "over"),
];

const STATES: [(AutoState, &str); 5] = [
    (AutoState::Working, "working"),
    (AutoState::NeedsYou, "needs-you"),
    (AutoState::Ready, "ready"),
    (AutoState::Merged, "merged"),
    (AutoState::LeftOut, "left-out"),
];

fn name_of<T: Copy + PartialEq>(names: &[(T, &'static str)], one: T) -> &'static str {
    let found = names.iter().find(|(known, _)| *known == one);
    found.map_or("", |(_, name)| *name)
}

fn named<T: Copy>(names: &[(T, &str)], name: &str) -> Option<T> {
    let found = names.iter().find(|(_, known)| *known == name);
    found.map(|(one, _)| *one)
}

fn render(known: &Known) -> String {
    let session = |id: &Option<SessionId>| id.as_ref().map(ToString::to_string);
    let member = |member: &Member| {
        json!({
            "topic": member.topic,
            "title": member.title,
            "branch": member.branch,
            "worktree": member.worktree,
            "session": session(&member.session),
            "batch": member.batch,
            "state": name_of(&STATES, member.state),
            "words": member.words,
            "held": member.held,
            "told": member.told,
        })
    };
    let runs: Vec<Value> = (known.runs.iter())
        .map(|run| {
            json!({
                "repository": run.repository,
                "topics": run.topics,
                "agent": run.choice.agent,
                "model": run.choice.model,
                "effort": run.choice.effort,
                "keep_going": run.keep_going,
                "stopping": run.stopping,
                "step": name_of(&STEPS, run.step),
                "words": run.words,
                "until": run.until,
                "batch": run.batch,
                "members": run.members.iter().map(member).collect::<Vec<_>>(),
                "foresees": session(&run.foresees),
                "repaired": run.repaired,
            })
        })
        .collect();
    let all = json!({ "version": FILE_VERSION, "runs": runs, "most": known.most });
    format!("{all:#}\n")
}

fn parse(text: &str) -> Result<Known, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let version = value.get("version").and_then(Value::as_u64);
    if version != Some(FILE_VERSION) {
        return Err(format!("this Gypaete reads version {FILE_VERSION}"));
    }
    let list = |entry: &Value, key: &str| -> Vec<Value> {
        let list = entry.get(key).and_then(Value::as_array);
        list.cloned().unwrap_or_default()
    };
    let runs = list(&value, "runs")
        .iter()
        .map(run)
        .collect::<Result<_, _>>()?;
    let most = value.get("most").and_then(Value::as_object);
    let most = (most.into_iter().flatten())
        .filter_map(|(name, most)| Some((name.clone(), u32::try_from(most.as_u64()?).ok()?)))
        .map(|(name, most)| (name, most.clamp(1, MOST_OF_A_BATCH)))
        .collect();
    Ok(Known { runs, most })
}

fn string(entry: &Value, key: &str) -> String {
    let text = entry.get(key).and_then(Value::as_str);
    text.unwrap_or_default().to_owned()
}

fn flag(entry: &Value, key: &str) -> bool {
    entry.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn number(entry: &Value, key: &str) -> u32 {
    let number = entry.get(key).and_then(Value::as_u64);
    number.and_then(|it| u32::try_from(it).ok()).unwrap_or(0)
}

fn session(entry: &Value, key: &str) -> Option<SessionId> {
    let id = entry.get(key).and_then(Value::as_str);
    id.filter(|id| !id.is_empty()).map(SessionId::new)
}

fn run(entry: &Value) -> Result<Run, String> {
    let step = string(entry, "step");
    let topics = entry.get("topics").and_then(Value::as_array);
    let members = entry.get("members").and_then(Value::as_array);
    Ok(Run {
        repository: string(entry, "repository"),
        topics: (topics.into_iter().flatten())
            .filter_map(|name| Some(name.as_str()?.to_owned()))
            .collect(),
        choice: AgentChoice {
            agent: string(entry, "agent"),
            model: string(entry, "model"),
            effort: string(entry, "effort"),
        },
        keep_going: flag(entry, "keep_going"),
        stopping: flag(entry, "stopping"),
        step: named(&STEPS, &step).ok_or_else(|| format!("{step:?} is no step"))?,
        words: string(entry, "words"),
        until: entry.get("until").and_then(Value::as_i64).unwrap_or(0),
        batch: number(entry, "batch"),
        members: (members.into_iter().flatten())
            .map(member)
            .collect::<Result<_, _>>()?,
        foresees: session(entry, "foresees"),
        repaired: flag(entry, "repaired"),
    })
}

fn member(entry: &Value) -> Result<Member, String> {
    let state = string(entry, "state");
    let pair = |key: &str| {
        let pair = entry.get(key).and_then(Value::as_array)?;
        Some((pair.first()?.clone(), pair.get(1)?.as_str()?.to_owned()))
    };
    Ok(Member {
        topic: string(entry, "topic"),
        title: string(entry, "title"),
        branch: string(entry, "branch"),
        worktree: string(entry, "worktree"),
        session: session(entry, "session"),
        batch: number(entry, "batch"),
        state: named(&STATES, &state).ok_or_else(|| format!("{state:?} is no state"))?,
        words: string(entry, "words"),
        held: pair("held").and_then(|(head, why)| Some((head.as_str()?.to_owned(), why))),
        told: pair("told").and_then(|(at, why)| Some((at.as_u64()?, why))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_is_read_as_it_was() {
        let member = Member {
            topic: "one".to_owned(),
            title: "One".to_owned(),
            branch: "feat/one".to_owned(),
            worktree: "feat-one".to_owned(),
            session: Some(SessionId::new("7")),
            batch: 2,
            state: AutoState::LeftOut,
            words: "why".to_owned(),
            held: Some(("aaaa".to_owned(), "why".to_owned())),
            told: Some((1_700_000_000_000, "what".to_owned())),
        };
        let known = Known {
            runs: vec![Run {
                repository: "app".to_owned(),
                topics: vec!["two".to_owned()],
                choice: AgentChoice {
                    agent: "claude".to_owned(),
                    model: "opus".to_owned(),
                    effort: String::new(),
                },
                keep_going: true,
                stopping: true,
                step: AutoStep::Limited,
                words: "words".to_owned(),
                until: 12,
                batch: 2,
                members: vec![
                    member.clone(),
                    Member {
                        session: None,
                        held: None,
                        told: None,
                        state: AutoState::Merged,
                        ..member
                    },
                ],
                foresees: Some(SessionId::new("8")),
                repaired: true,
            }],
            most: BTreeMap::from([("app".to_owned(), 4)]),
        };
        assert_eq!(parse(&render(&known)), Ok(known.clone()));
        assert_eq!(known.most_of("app"), 4);
        assert_eq!(known.most_of("other"), MOST_OF_A_BATCH);
        assert!(parse("{\"version\": 2}").is_err());
        let told = known.described("app").run.expect("one runs");
        assert_eq!(told.topics.len(), 3);
        assert_eq!(told.topics[2].state, AutoState::Later);
    }
}
