//! The worktrees that are being merged at once (ADR 0044): what is known of
//! each such merge, one at most in a repository, and what is kept of it from
//! one daemon to the next.
//!
//! It is kept with the sessions, by runtime directory: the session that runs
//! the tests is named in it, and is only known there.

use std::path::{Path, PathBuf};

use gypaete_proto::{SessionId, Together, TogetherMember, TogetherStep};
use serde_json::{Value, json};

use crate::files::Keeper;

const FILE_NAME: &str = "together.json";

/// The version of the file this program writes. A file of another version is
/// left alone.
const FILE_VERSION: u64 = 1;

/// Worktrees of a repository that are put together in a folder apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Merge {
    pub(crate) repository: String,
    /// Its main working tree.
    pub(crate) root: PathBuf,
    /// The folder apart.
    pub(crate) folder: PathBuf,
    /// The branch they are merged into, and the commit it had when they were
    /// put together.
    pub(crate) branch: String,
    pub(crate) base: String,
    pub(crate) members: Vec<Member>,
    /// The commit that has them all.
    pub(crate) combined: String,
    /// The commit that is tested: that one, or the last of a repair.
    pub(crate) tested: String,
    /// How many commits an agent put on top of it.
    pub(crate) repairs: u64,
    /// The sessions that the user agreed to close.
    pub(crate) close: Vec<SessionId>,
    pub(crate) delete_branches: bool,
    pub(crate) step: Step,
    /// The session of the tests, and that of the agent that repairs.
    pub(crate) tests: Option<SessionId>,
    pub(crate) agent: Option<SessionId>,
    /// The main working tree moved on meanwhile, and they were put together
    /// again. It is done by itself once.
    pub(crate) was_built_again: bool,
    /// Why the user is asked before the main working tree moves, besides what
    /// was repaired. Empty when they are not.
    pub(crate) ask: String,
    /// How the tests last failed.
    pub(crate) failure: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) about: TogetherMember,
    /// The commit that was agreed to.
    pub(crate) head: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The tests run, or are about to.
    Testing,
    /// What was tested is looked at, and the main working tree brought
    /// forward if nobody has to be asked.
    Merging,
    /// It was, and the worktrees go.
    Removing,
    /// The tests failed ([`Merge::failure`]).
    Failed,
    Repairing,
    /// The tests succeeded, and the user is asked ([`Merge::ask`]).
    Passed,
    /// Nothing goes on, for the reason in [`Merge::failure`].
    Stopped,
}

impl Step {
    const ALL: [(Step, &'static str); 7] = [
        (Step::Testing, "testing"),
        (Step::Merging, "merging"),
        (Step::Removing, "removing"),
        (Step::Failed, "failed"),
        (Step::Repairing, "repairing"),
        (Step::Passed, "passed"),
        (Step::Stopped, "stopped"),
    ];

    fn name(self) -> &'static str {
        let mut all = Self::ALL.iter();
        all.find(|(step, _)| *step == self)
            .map_or("", |(_, name)| *name)
    }

    fn from_name(name: &str) -> Option<Self> {
        let mut all = Self::ALL.iter();
        all.find(|(_, known)| *known == name).map(|(step, _)| *step)
    }
}

impl Merge {
    /// What clients are told of it.
    pub(crate) fn described(&self) -> Together {
        Together {
            step: match self.step {
                Step::Testing => TogetherStep::Testing,
                Step::Merging | Step::Removing => TogetherStep::Merging,
                Step::Failed => TogetherStep::Failed(self.failure.clone()),
                Step::Repairing => TogetherStep::Repairing,
                Step::Passed => TogetherStep::Passed(self.ask.clone()),
                Step::Stopped => TogetherStep::Stopped(self.failure.clone()),
            },
            base: self.branch.clone(),
            members: self
                .members
                .iter()
                .map(|member| member.about.clone())
                .collect(),
            tests: self.tests.clone(),
            agent: self.agent.clone(),
            repairs: self.repairs,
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
    pub(crate) fn open(directory: &Path) -> (Self, Vec<Merge>) {
        let path = directory.join(FILE_NAME);
        let text = match crate::files::read(&path) {
            Ok(text) => text,
            Err(error) => {
                log::warn!("{}", error.message);
                None
            }
        };
        let merges = text.map(|text| {
            parse(&text).unwrap_or_else(|reason| {
                log::warn!("{} cannot be used: {reason}", path.display());
                Vec::new()
            })
        });
        let kept = Self {
            file: Keeper::new(directory, FILE_NAME),
        };
        (kept, merges.unwrap_or_default())
    }

    /// Has them written, without waiting for it.
    pub(crate) fn write<'a>(&self, merges: impl Iterator<Item = &'a Merge>) {
        self.file.write(render(merges));
    }
}

fn render<'a>(merges: impl Iterator<Item = &'a Merge>) -> String {
    let session = |id: &Option<SessionId>| id.as_ref().map(ToString::to_string);
    let merges: Vec<Value> = merges
        .map(|merge| {
            let members: Vec<Value> = merge
                .members
                .iter()
                .map(|member| {
                    json!({
                        "name": member.about.name,
                        "branch": member.about.branch,
                        "summary": member.about.summary,
                        "commits": member.about.commits,
                        "head": member.head,
                    })
                })
                .collect();
            let close: Vec<&str> = merge.close.iter().map(SessionId::as_str).collect();
            json!({
                "repository": merge.repository,
                "root": merge.root.to_string_lossy(),
                "folder": merge.folder.to_string_lossy(),
                "branch": merge.branch,
                "base": merge.base,
                "members": members,
                "combined": merge.combined,
                "tested": merge.tested,
                "repairs": merge.repairs,
                "close": close,
                "delete_branches": merge.delete_branches,
                "step": merge.step.name(),
                "tests": session(&merge.tests),
                "agent": session(&merge.agent),
                "was_built_again": merge.was_built_again,
                "ask": merge.ask,
                "failure": merge.failure,
            })
        })
        .collect();
    let mut text = format!("{:#}", json!({ "version": FILE_VERSION, "merges": merges }));
    text.push('\n');
    text
}

fn parse(text: &str) -> Result<Vec<Merge>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("it does not say which version it is")?;
    if version != FILE_VERSION {
        return Err(format!(
            "it is of version {version}, and this Gypaete reads version {FILE_VERSION}"
        ));
    }
    let merges = value.get("merges").and_then(Value::as_array);
    let merges = merges.ok_or("it holds no list of merges")?;
    merges.iter().map(merge).collect()
}

fn merge(entry: &Value) -> Result<Merge, String> {
    let text = |key: &str| text_of(entry, key);
    let flag = |key: &str| entry.get(key).and_then(Value::as_bool).unwrap_or(false);
    let session = |key: &str| {
        let id = entry.get(key).and_then(Value::as_str);
        id.map(SessionId::new)
    };
    let list = |key: &str| {
        let list = entry.get(key).and_then(Value::as_array);
        list.map(Vec::as_slice).unwrap_or_default()
    };
    let member = |entry: &Value| {
        Ok(Member {
            about: TogetherMember {
                name: text_of(entry, "name")?,
                branch: text_of(entry, "branch")?,
                summary: text_of(entry, "summary")?,
                commits: count_of(entry, "commits"),
            },
            head: text_of(entry, "head")?,
        })
    };
    let step = text("step")?;
    Ok(Merge {
        repository: text("repository")?,
        root: PathBuf::from(text("root")?),
        folder: PathBuf::from(text("folder")?),
        branch: text("branch")?,
        base: text("base")?,
        members: list("members")
            .iter()
            .map(member)
            .collect::<Result<_, String>>()?,
        combined: text("combined")?,
        tested: text("tested")?,
        repairs: count_of(entry, "repairs"),
        close: list("close")
            .iter()
            .filter_map(Value::as_str)
            .map(SessionId::new)
            .collect(),
        delete_branches: flag("delete_branches"),
        step: Step::from_name(&step).ok_or_else(|| format!("{step:?} is no step of a merge"))?,
        tests: session("tests"),
        agent: session("agent"),
        was_built_again: flag("was_built_again"),
        ask: text("ask")?,
        failure: text("failure")?,
    })
}

fn text_of(entry: &Value, key: &str) -> Result<String, String> {
    let text = entry.get(key).and_then(Value::as_str);
    let text = text.ok_or_else(|| format!("a merge in it has no {key}"))?;
    Ok(text.to_owned())
}

fn count_of(entry: &Value, key: &str) -> u64 {
    entry.get(key).and_then(Value::as_u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let member = |name: &str| Member {
            about: TogetherMember {
                name: name.to_owned(),
                branch: format!("someone/{name}"),
                summary: "the \"wheel\" scrolls".to_owned(),
                commits: 3,
            },
            head: "16e6af1".to_owned(),
        };
        let merge = |step| Merge {
            repository: "app".to_owned(),
            root: PathBuf::from("/code/app"),
            folder: PathBuf::from("/data/together/app/merging..together"),
            branch: "main".to_owned(),
            base: "1090fda".to_owned(),
            members: vec![member("fix"), member("tarn")],
            combined: "aa".to_owned(),
            tested: "bb".to_owned(),
            repairs: 1,
            close: vec![SessionId::new("7")],
            delete_branches: true,
            step,
            tests: Some(SessionId::new("8")),
            agent: None,
            was_built_again: true,
            ask: "the tests ended while no daemon ran".to_owned(),
            failure: "exit code 1".to_owned(),
        };
        for (step, _) in Step::ALL {
            let merges = vec![merge(step)];
            assert_eq!(parse(&render(merges.iter())), Ok(merges));
        }
        assert_eq!(parse(&render([].iter())), Ok(Vec::new()));
        assert!(parse(r#"{"version": 2, "merges": []}"#).is_err());
        assert!(parse(r#"{"version": 1, "merges": [{}]}"#).is_err());
    }
}
