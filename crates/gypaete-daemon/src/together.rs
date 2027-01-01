//! The worktrees that are being merged at once (ADR 0044): what is known of
//! each such merge, one at most in a repository, and what is kept of it from
//! one daemon to the next.
//!
//! It is kept with the sessions, by runtime directory: the session that runs
//! the tests is named in it, and is only known there.

use std::path::{Path, PathBuf};

use gypaete_proto::{Leak, Looked, SessionId, Together, TogetherMember, TogetherStep};
use serde_json::{Value, json};

use crate::files::Keeper;
use crate::reviews::{self, Kept as Reviewed};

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
    /// Auto-mode began it, and not the user: it goes on with it, and gives it
    /// up, by itself (ADR 0070).
    pub(crate) by_auto: bool,
    /// Why the user is asked before the main working tree moves, besides what
    /// was repaired. Empty when they are not.
    pub(crate) ask: String,
    /// How the tests last failed.
    pub(crate) failure: String,
    /// What goes on after it (ADR 0056).
    pub(crate) carry: Carry,
    /// The review of what an agent repaired (ADR 0058).
    pub(crate) review: Option<Reviewed>,
    /// The number of the first question that can have been asked since the
    /// user agreed. `None` for a merge that an older Gypaete began.
    pub(crate) asked_from: Option<u64>,
    /// What was found in it that should perhaps not leave this computer, and
    /// that the user was not told of: they are asked before the main working
    /// tree moves. And how much more there is.
    pub(crate) leaks: Vec<Leak>,
    pub(crate) more_leaks: u32,
    /// Who looked for them, and why not all of it could be looked at: it is
    /// told, and nobody is asked for it alone.
    pub(crate) looked: Looked,
    pub(crate) trouble: String,
}

/// What goes on after a merge, when the user agreed to more than it: those
/// that conflict go next, once their agents resolved it (ADR 0056).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Carry {
    /// The worktrees that go next, at the commits the user agreed to.
    pub(crate) then: Vec<Agreed>,
    /// How many sets went by themselves before this one: 0 for the one the
    /// user agreed to.
    pub(crate) round: u32,
    /// What is told once it is merged: a sentence for each that was
    /// resolved, with its files.
    pub(crate) resolved: Vec<String>,
    /// The worktrees whose agent was asked to repair what failed the check:
    /// it is asked once.
    pub(crate) asked_to_fix: Vec<String>,
    /// The questions that the user knew they had not answered when they
    /// agreed: these stop nothing.
    pub(crate) unanswered: Vec<u64>,
    /// The commits whose leaks the user was told of, and agreed to merge.
    pub(crate) seen: Vec<String>,
}

/// A worktree, and the commit the user agreed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Agreed {
    pub(crate) name: String,
    pub(crate) head: String,
}

/// The worktrees that go next, between two merges: their agents take in
/// what was merged (ADR 0056).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Carried {
    pub(crate) repository: String,
    /// `then` is those that are still to go, and `round` how many sets went
    /// by themselves already.
    pub(crate) carry: Carry,
    /// What the user agreed to for the first set.
    pub(crate) close: Vec<SessionId>,
    pub(crate) delete_branches: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) about: TogetherMember,
    /// The commit that was agreed to.
    pub(crate) head: String,
    /// The paired computer whose main branch it is (ADR 0053); empty for a
    /// worktree.
    pub(crate) computer: String,
}

impl Member {
    /// What clients are told of it. What it is called there is what tells
    /// the main branch of another computer from the one here.
    fn told(&self) -> TogetherMember {
        let mut told = self.about.clone();
        if !self.computer.is_empty() {
            told.branch.clone_from(&told.name);
        }
        told
    }

    /// What the merge commit of it says.
    pub(crate) fn message(&self) -> String {
        if self.computer.is_empty() {
            format!("Merge branch '{}'", self.about.branch)
        } else {
            format!("Merge branch '{}' of {}", self.about.branch, self.computer)
        }
    }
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
    /// The tests succeeded, and what was repaired is being reviewed.
    Reviewing,
    /// The tests succeeded, and the user is asked ([`Merge::ask`]).
    Passed,
    /// Nothing goes on, for the reason in [`Merge::failure`].
    Stopped,
}

impl Step {
    const ALL: [(Step, &'static str); 8] = [
        (Step::Testing, "testing"),
        (Step::Merging, "merging"),
        (Step::Removing, "removing"),
        (Step::Failed, "failed"),
        (Step::Repairing, "repairing"),
        (Step::Reviewing, "reviewing"),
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
    /// It is to be looked at again, or the user agreed to them.
    pub(crate) fn forget_leaks(&mut self) {
        self.leaks.clear();
        self.more_leaks = 0;
        self.trouble.clear();
    }

    /// Why the user is asked before it goes on, and what they have to know
    /// first.
    fn to_agree_to(&self) -> String {
        let not_looked_at = (!self.trouble.is_empty()).then(|| {
            format!(
                "not all of it was looked at for what should not leave this computer: {}",
                self.trouble
            )
        });
        let why = Some(self.ask.clone()).filter(|ask| !ask.is_empty());
        let all: Vec<String> = why.into_iter().chain(not_looked_at).collect();
        all.join(" · ")
    }

    /// What clients are told of it.
    pub(crate) fn described(&self) -> Together {
        // What was read before the last repair says nothing of it.
        let review = self.review.as_ref().map(|kept| &kept.review);
        let review = review.filter(|review| review.head == self.tested);
        Together {
            step: match self.step {
                Step::Testing => TogetherStep::Testing,
                Step::Merging | Step::Removing => TogetherStep::Merging,
                Step::Failed => TogetherStep::Failed(self.failure.clone()),
                Step::Repairing => TogetherStep::Repairing,
                Step::Reviewing => TogetherStep::Reviewing,
                Step::Passed => TogetherStep::Passed(self.to_agree_to()),
                Step::Stopped => TogetherStep::Stopped(self.failure.clone()),
            },
            base: self.branch.clone(),
            members: self.members.iter().map(Member::told).collect(),
            tests: self.tests.clone(),
            agent: self.agent.clone(),
            repairs: self.repairs,
            review: review.cloned(),
            leaks: self.leaks.clone(),
            more_leaks: self.more_leaks,
        }
    }
}

/// What is kept from one daemon to the next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) merges: Vec<Merge>,
    pub(crate) carried: Vec<Carried>,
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
        let text = match crate::files::read(&path) {
            Ok(text) => text,
            Err(error) => {
                log::warn!("{}", error.message);
                None
            }
        };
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

    /// Has them written, without waiting for it.
    pub(crate) fn write<'a>(
        &self,
        merges: impl Iterator<Item = &'a Merge>,
        carried: impl Iterator<Item = &'a Carried>,
    ) {
        self.file.write(render(merges, carried));
    }
}

fn render<'a>(
    merges: impl Iterator<Item = &'a Merge>,
    carried: impl Iterator<Item = &'a Carried>,
) -> String {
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
                        "computer": member.computer,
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
                "by_auto": merge.by_auto,
                "ask": merge.ask,
                "failure": merge.failure,
                "carry": render_carry(&merge.carry),
                "review": merge.review.as_ref().map(reviews::to_json),
                "asked_from": merge.asked_from,
                "leaks": render_leaks(&merge.leaks),
                "more_leaks": merge.more_leaks,
                "looked": name_of(merge.looked),
                "trouble": merge.trouble,
            })
        })
        .collect();
    let carried: Vec<Value> = carried
        .map(|carried| {
            let close: Vec<&str> = carried.close.iter().map(SessionId::as_str).collect();
            json!({
                "repository": carried.repository,
                "carry": render_carry(&carried.carry),
                "close": close,
                "delete_branches": carried.delete_branches,
            })
        })
        .collect();
    let all = json!({ "version": FILE_VERSION, "merges": merges, "carried": carried });
    let mut text = format!("{all:#}");
    text.push('\n');
    text
}

const LOOKED: [(Looked, &str); 4] = [
    (Looked::Off, "off"),
    (Looked::WithoutScanner, "without-scanner"),
    (Looked::WithBetterleaks, "betterleaks"),
    (Looked::WithScript, "script"),
];

fn name_of(looked: Looked) -> &'static str {
    let mut known = LOOKED.iter();
    known
        .find(|(known, _)| *known == looked)
        .map_or("", |(_, name)| *name)
}

fn render_leaks(leaks: &[Leak]) -> Vec<Value> {
    let render = |leak: &Leak| {
        json!({
            "path": leak.path,
            "line": leak.line,
            "kind": leak.kind,
            "commit": leak.commit,
        })
    };
    leaks.iter().map(render).collect()
}

fn render_carry(carry: &Carry) -> Value {
    let then: Vec<Value> = (carry.then.iter())
        .map(|agreed| json!({ "name": agreed.name, "head": agreed.head }))
        .collect();
    json!({
        "then": then,
        "round": carry.round,
        "resolved": carry.resolved,
        "asked_to_fix": carry.asked_to_fix,
        "unanswered": carry.unanswered,
        "seen": carry.seen,
    })
}

fn parse(text: &str) -> Result<Known, String> {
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
    // A file of an older Gypaete has none.
    let carried = value.get("carried").and_then(Value::as_array);
    Ok(Known {
        merges: merges.iter().map(merge).collect::<Result<_, String>>()?,
        carried: carried
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(carried_of)
            .collect::<Result<_, String>>()?,
    })
}

fn texts_of(entry: &Value, key: &str) -> Vec<String> {
    let list = entry.get(key).and_then(Value::as_array);
    let list = list.map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn sessions_of(entry: &Value, key: &str) -> Vec<SessionId> {
    texts_of(entry, key)
        .into_iter()
        .map(SessionId::new)
        .collect()
}

fn carry_of(entry: &Value) -> Result<Carry, String> {
    let Some(carry) = entry.get("carry") else {
        return Ok(Carry::default());
    };
    let then = carry.get("then").and_then(Value::as_array);
    let then = then.map(Vec::as_slice).unwrap_or_default();
    Ok(Carry {
        then: then
            .iter()
            .map(|agreed| {
                Ok(Agreed {
                    name: text_of(agreed, "name")?,
                    head: text_of(agreed, "head")?,
                })
            })
            .collect::<Result<_, String>>()?,
        round: number_of(carry, "round"),
        resolved: texts_of(carry, "resolved"),
        asked_to_fix: texts_of(carry, "asked_to_fix"),
        unanswered: (carry.get("unanswered").and_then(Value::as_array))
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect(),
        seen: texts_of(carry, "seen"),
    })
}

fn carried_of(entry: &Value) -> Result<Carried, String> {
    Ok(Carried {
        repository: text_of(entry, "repository")?,
        carry: carry_of(entry)?,
        close: sessions_of(entry, "close"),
        delete_branches: entry
            .get("delete_branches")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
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
            // A file of an older Gypaete does not say.
            computer: text_of(entry, "computer").unwrap_or_default(),
        })
    };
    let leak = |entry: &Value| {
        Ok(Leak {
            path: text_of(entry, "path")?,
            line: number_of(entry, "line"),
            kind: text_of(entry, "kind")?,
            commit: text_of(entry, "commit")?,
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
        close: sessions_of(entry, "close"),
        delete_branches: flag("delete_branches"),
        step: Step::from_name(&step).ok_or_else(|| format!("{step:?} is no step of a merge"))?,
        tests: session("tests"),
        agent: session("agent"),
        was_built_again: flag("was_built_again"),
        by_auto: flag("by_auto"),
        ask: text("ask")?,
        failure: text("failure")?,
        carry: carry_of(entry)?,
        // A file of an older Gypaete has none.
        review: entry
            .get("review")
            .filter(|review| review.is_object())
            .map(reviews::from_json)
            .transpose()?,
        asked_from: entry.get("asked_from").and_then(Value::as_u64),
        leaks: list("leaks")
            .iter()
            .map(leak)
            .collect::<Result<_, String>>()?,
        more_leaks: number_of(entry, "more_leaks"),
        looked: LOOKED
            .iter()
            .find(|(_, name)| entry.get("looked").and_then(Value::as_str) == Some(name))
            .map_or(Looked::Unknown, |(looked, _)| *looked),
        trouble: text("trouble").unwrap_or_default(),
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

/// A number that this program wrote, and that is not larger than it writes.
fn number_of(entry: &Value, key: &str) -> u32 {
    u32::try_from(count_of(entry, key)).unwrap_or(u32::MAX)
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
            computer: if name == "main" { "desk" } else { "" }.to_owned(),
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
            by_auto: true,
            ask: "the tests ended while no daemon ran".to_owned(),
            failure: "exit code 1".to_owned(),
            carry: Carry {
                then: vec![Agreed {
                    name: "wren".to_owned(),
                    head: "aa01".to_owned(),
                }],
                round: 1,
                resolved: vec!["fix: its agent resolved src/tabs.rs".to_owned()],
                asked_to_fix: vec!["tarn".to_owned()],
                unanswered: vec![27],
                seen: vec!["aa".to_owned()],
            },
            review: Some(Reviewed {
                author: Some(SessionId::new("5")),
                since: "aa".to_owned(),
                ..Reviewed::default()
            }),
            asked_from: Some(28),
            leaks: vec![Leak {
                path: "src/tabs.rs".to_owned(),
                line: 12,
                kind: "e-mail address".to_owned(),
                commit: "bb".to_owned(),
            }],
            more_leaks: 2,
            looked: Looked::WithScript,
            trouble: "it took too long".to_owned(),
        };
        let carried = Carried {
            repository: "app".to_owned(),
            carry: merge(Step::Testing).carry,
            close: vec![SessionId::new("9")],
            delete_branches: true,
        };
        for (step, _) in Step::ALL {
            let known = Known {
                merges: vec![merge(step)],
                carried: vec![carried.clone()],
            };
            let text = render(known.merges.iter(), known.carried.iter());
            assert_eq!(parse(&text), Ok(known));
        }
        assert_eq!(parse(&render([].iter(), [].iter())), Ok(Known::default()));
        // As an older Gypaete wrote it.
        let older = render([merge(Step::Testing)].iter(), [].iter());
        let older = older.replace(r#""carried": [],"#, "");
        let parsed = parse(&older).expect("it is read");
        assert!(parsed.carried.is_empty());
        assert!(parse(r#"{"version": 2, "merges": []}"#).is_err());
        assert!(parse(r#"{"version": 1, "merges": [{}]}"#).is_err());
    }
}
