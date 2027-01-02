//! What auto-mode asks git and the files of a repository (ADR 0070): which
//! topics can go, and whether what an agent did can be merged without its
//! user. It is called from threads of their own.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use gypaete_git::{Against, Change, Changes, Extent, Worktree};
use gypaete_proto::{Candidate, Combination, ErrorReply};
use gypaete_topics::roadmap::{self, Live, Roadmap, State};
use gypaete_topics::{DIRECTORY, RECORDS, Record, Stage, Topic, Topics};

use crate::combine::{CHECK_SCRIPT, by_pull_request, has_check};
use crate::repositories::{Repositories, called, failed, git_error, name_of, usable};
use crate::together::Merge;
use crate::topics::{self, Places};

/// A file that work under way changed by so many lines is taken. On the
/// merges that ADR 0070 tells of, two branches that changed a same file by as
/// many conflicted there 10 times of 12.
const MANY_LINES: u64 = 20;

/// The most branches whose topics are read, as for the page of a project.
const BRANCHES: usize = 60;

/// The most of a decision record that is read.
const RECORD_BYTES: u64 = 256 << 10;

/// A topic that an agent can be started on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ready {
    pub(crate) name: String,
    pub(crate) title: String,
    /// The branch that has begun it, or the one it gets.
    pub(crate) branch: String,
    pub(crate) has_begun: bool,
    pub(crate) is_idea: bool,
}

/// What the next batch can be made of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Planned {
    /// Where its agents are started from.
    pub(crate) root: PathBuf,
    /// The commit of the main branch it was looked at from.
    pub(crate) head: String,
    pub(crate) ready: Vec<Ready>,
    /// The ticked topics that cannot go now, and why. The others that are
    /// gone from the list are done, or are no topic any more.
    pub(crate) later: Vec<(String, String)>,
    /// The files that work under way changed.
    pub(crate) taken: BTreeSet<String>,
}

/// Why a worktree is not merged by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// It is for its agent to correct.
    ForItsAgent(String),
    ForTheUser(String),
}

/// A worktree that is ready, with the topic it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToCheck {
    pub(crate) worktree: Candidate,
    pub(crate) topic: String,
}

/// Worktrees that are ready, each with what keeps it, if anything does.
pub(crate) type Checked = Vec<(ToCheck, Option<Why>)>;

impl Repositories {
    /// Refuses a repository where nothing can be merged by itself.
    pub(crate) fn can_run_auto(&self, repository: &str) -> Result<(), ErrorReply> {
        let known = self.resolve(repository, None)?;
        by_pull_request(&known)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        if main.branch.is_none() {
            return Err(failed(format!(
                "{} is on no branch: there is none to merge into",
                main.path.display()
            )));
        }
        has_check(&self.file_of(&known.name, &known.path, CHECK_SCRIPT))?;
        if !known.review {
            return Err(failed(format!(
                "the work of the worktrees of {repository} is not reviewed: nothing is merged \
                 without you unless a second agent read it"
            )));
        }
        Ok(())
    }

    /// Which of the topics `wanted` can go now. `busy` is the worktrees that
    /// have an agent.
    pub(crate) fn plan_batch(
        &self,
        repository: &str,
        wanted: &[String],
        busy: &[String],
    ) -> Result<Planned, ErrorReply> {
        self.can_run_auto(repository)?;
        self.topics_to_start(repository, wanted, busy)
    }

    /// The same where nothing is merged without the user: a repository needs
    /// no check and no review for it.
    pub(crate) fn topics_to_start(
        &self,
        repository: &str,
        wanted: &[String],
        busy: &[String],
    ) -> Result<Planned, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let told = self
            .git
            .branches(&known.path, &main.head, BRANCHES)
            .map_err(git_error)?;
        let files = topics::read(&Places {
            git: self.git.as_ref(),
            directory: &known.path,
            worktrees: &listed,
            head: &main.head,
            branches: &told.branches,
        });
        let files = files.files.iter();
        let topics =
            roadmap::gather(files.map(|it| (it.name.as_str(), it.branch.as_str(), &*it.text)));
        // What work under way holds: the topics, and the files.
        let marks = self.marks()?;
        let mut live = HashMap::new();
        let mut is_to_merge = BTreeSet::new();
        let mut taken = BTreeSet::new();
        for (index, worktree) in listed.iter().enumerate().skip(1) {
            let has_agent = busy.contains(&name_of(index, worktree));
            let readiness = self.readiness(&known.name, main, worktree, &marks);
            let is_ready = readiness.is_some_and(|readiness| !readiness.is_merged());
            if worktree.prunable || !(has_agent || is_ready) {
                continue;
            }
            let branch = worktree.branch.as_deref().unwrap_or_default();
            let mut all = topics.iter();
            if let Some(topic) = all.find(|topic| topic.is_worked_on_by(branch)) {
                if has_agent {
                    live.insert(topic.name.clone(), Live::Working);
                } else {
                    is_to_merge.insert(topic.name.clone());
                }
            }
            taken.extend(self.changed_much(main, worktree)?);
        }
        let roadmap = Roadmap::new(&topics, &live);
        let mut planned = Planned {
            root: main.path.clone(),
            head: main.head.clone(),
            taken,
            ..Planned::default()
        };
        for name in wanted {
            let Some(topic) = roadmap.find(name).map(|at| &roadmap.topics[at]) else {
                continue;
            };
            let why = match topic.state {
                State::Shipped | State::Trial | State::Dropped => continue,
                State::Ready if is_to_merge.contains(name) => {
                    "its work is ready, and waits for you to merge it".to_owned()
                }
                State::Ready => {
                    planned.ready.push(Ready {
                        name: name.clone(),
                        title: topic.title().to_owned(),
                        branch: topic.from.clone().unwrap_or_else(|| name.clone()),
                        has_begun: topic.from.is_some(),
                        is_idea: matches!(topic.stage, None | Some(Stage::Idea)),
                    });
                    continue;
                }
                State::Working | State::Waiting => "an agent is on it already".to_owned(),
                State::Paused => "it is put aside".to_owned(),
                State::Missing(_) => {
                    let needs: Vec<&str> = (topic.missing.iter())
                        .map(|at| roadmap.topics[*at].title())
                        .collect();
                    format!("it needs {} first", needs.join(", "))
                }
            };
            planned.later.push((name.clone(), why));
        }
        Ok(planned)
    }

    /// The files that a worktree changed by many lines since it left main,
    /// committed or not.
    fn changed_much(
        &self,
        main: &Worktree,
        worktree: &Worktree,
    ) -> Result<Vec<String>, ErrorReply> {
        let base = self
            .git
            .common_ancestor(&worktree.path, &main.head, &worktree.head)
            .map_err(git_error)?;
        let Some(base) = base else {
            return Ok(Vec::new());
        };
        let changes = self
            .git
            .changes(&worktree.path, &base, Against::WorkingTree, usize::MAX)
            .map_err(git_error)?;
        let is_much = |change: &&Change| match change.extent {
            Extent::Lines { added, removed } => added + removed >= MANY_LINES,
            Extent::Binary | Extent::Large => true,
        };
        let much = changes.files.iter().filter(is_much);
        Ok(much.flat_map(paths).collect())
    }

    /// Looks at worktrees that are ready and reviewed: what keeps each from
    /// being merged without the user, and which of the others go together.
    pub(crate) fn check_for_auto(
        &self,
        repository: &str,
        ready: &[ToCheck],
    ) -> Result<(Checked, Combination), ErrorReply> {
        self.can_run_auto(repository)?;
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let mut checked = Vec::new();
        for one in ready {
            let worktree = called(&listed, &known.name, &one.worktree.name)?;
            let why = if worktree.head == one.worktree.head {
                let changes = self.changes_of(&worktree.path, &main.head, &worktree.head)?;
                what_keeps(&worktree.path, &changes, &one.topic)
            } else {
                Some(Why::ForTheUser("it changed meanwhile".to_owned()))
            };
            checked.push((one.clone(), why));
        }
        let going: Vec<Candidate> = (checked.iter())
            .filter(|(_, why)| why.is_none())
            .map(|(one, _)| one.worktree.clone())
            .collect();
        let combination = self.try_together(repository, &going)?;
        Ok((checked, combination))
    }

    /// Why what an agent repaired in the folder of a merge is for the user,
    /// if it is.
    pub(crate) fn what_keeps_the_repair(
        &self,
        merge: &Merge,
    ) -> Result<Option<String>, ErrorReply> {
        let changes = self.changes_of(&merge.folder, &merge.combined, &merge.tested)?;
        Ok(guards(&changes).or_else(|| is_to_decide(&merge.folder, &changes)))
    }

    fn changes_of(&self, path: &Path, from: &str, to: &str) -> Result<Changes, ErrorReply> {
        let base = self
            .git
            .common_ancestor(path, from, to)
            .map_err(git_error)?;
        let base = base.ok_or_else(|| failed("it has no commit in common with the main branch"))?;
        self.git
            .changes(path, &base, Against::Commit(to), usize::MAX)
            .map_err(git_error)
    }
}

/// Where a file that changed is, and was.
fn paths(change: &Change) -> Vec<String> {
    let all = [Some(&change.path), change.old_path.as_ref()];
    let all = all.into_iter().flatten();
    all.map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// Whether a file guards the merges themselves: what agents are told and may
/// do, and what Gypaete runs. An agent that could change it unseen would make
/// the check and the review worthless.
fn is_a_guard(path: &str) -> bool {
    let path = Path::new(path);
    let name = path.file_name().and_then(|name| name.to_str());
    let is_told = name.is_some_and(|name| {
        [
            "AGENTS.md",
            "CLAUDE.md",
            "CLAUDE.local.md",
            "AGENTS.override.md",
        ]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
    });
    let is_in = |folder: &str| path.iter().any(|part| part.eq_ignore_ascii_case(folder));
    is_told || is_in(".claude") || (is_in(".gypaete") && !path.starts_with(DIRECTORY))
}

fn guards(changes: &Changes) -> Option<String> {
    if changes.left_out > 0 {
        return Some("it changes too much to be looked at".to_owned());
    }
    let mut all = changes.files.iter().flat_map(paths);
    all.find(|path| is_a_guard(path))
        .map(|path| format!("it changes {path}, which guards what is merged without you"))
}

/// What the changes of the worktree at `top` leave for the user to decide: a
/// record that is proposed, or a question written in a topic. What cannot be
/// read counts as one.
fn is_to_decide(top: &Path, changes: &Changes) -> Option<String> {
    let all: Vec<String> = changes.files.iter().flat_map(paths).collect();
    for path in all.iter().filter(|path| path.starts_with(RECORDS)) {
        match read(&top.join(path)) {
            Ok(Some(text)) if Record::read(&text).is_proposed => {
                return Some(format!("{path} waits for you to accept it"));
            }
            Ok(_) => {}
            Err(why) => return Some(format!("{path} is for you to look at: {why}")),
        }
    }
    let entries = match Topics::of(top).list() {
        Ok(entries) => entries,
        Err(_) if all.iter().all(|path| !path.starts_with(DIRECTORY)) => return None,
        Err(error) => return Some(error.to_string()),
    };
    entries
        .iter()
        .filter(|entry| all.contains(&format!("{DIRECTORY}/{}.md", entry.name)))
        .filter_map(|entry| entry.topic.as_ref().ok())
        .find_map(|topic| topic.decisions().first().map(|one| one.question.clone()))
        .map(|question| format!("it has something for you to decide: {question}"))
}

/// What keeps the work of the worktree at `top` from being merged without the
/// user, or sends it back to its agent.
fn what_keeps(top: &Path, changes: &Changes, topic: &str) -> Option<Why> {
    if let Some(why) = guards(changes) {
        return Some(Why::ForTheUser(why));
    }
    let all: Vec<String> = changes.files.iter().flat_map(paths).collect();
    if let Some(why) = is_to_decide(top, changes) {
        return Some(Why::ForTheUser(why));
    }
    let file = format!("{DIRECTORY}/{topic}.md");
    if !top.join(&file).exists() && all.contains(&file) {
        return Some(Why::ForTheUser(format!("it takes {file} away")));
    }
    if !all.contains(&file) {
        return Some(Why::ForItsAgent(format!(
            "{file} was not changed: tick the steps that are done and move its stage"
        )));
    }
    let wrong = match Topics::of(top).list() {
        Ok(entries) => {
            let of_it = entries.iter().find(|entry| entry.name == topic);
            match of_it.map(|entry| &entry.topic) {
                Some(Ok(known)) => problem_of(known).or_else(|| {
                    let all = roadmap::problems(&entries);
                    let mut of_it = all.iter().filter(|(name, _)| name == topic);
                    of_it.next().map(|(_, problem)| problem.to_string())
                }),
                Some(Err(error)) => Some(error.to_string()),
                None => Some("it cannot be found".to_owned()),
            }
        }
        Err(error) => Some(error.to_string()),
    };
    wrong.map(|wrong| Why::ForItsAgent(format!("{file} is to be corrected: {wrong}")))
}

fn problem_of(topic: &Topic) -> Option<String> {
    topic.problems().first().map(ToString::to_string)
}

/// A plain file of a worktree; `None` when it is not there.
fn read(path: &Path) -> Result<Option<String>, String> {
    let about = match std::fs::symlink_metadata(path) {
        Ok(about) => about,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !about.is_file() {
        return Err("it is no plain file".to_owned());
    }
    if about.len() > RECORD_BYTES {
        return Err("it is too long to be read".to_owned());
    }
    let text = std::fs::read_to_string(path);
    text.map(Some).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_guards_the_merges_is_for_the_user() {
        for path in [
            "AGENTS.md",
            "crates/app/CLAUDE.md",
            ".gypaete/check",
            ".gypaete/review",
            "app/.gypaete/setup",
            ".claude/settings.json",
        ] {
            assert!(is_a_guard(path), "{path}");
        }
        for path in [
            ".gypaete/topics/one.md",
            "src/agents.rs",
            "docs/agents.md.txt",
            "Cargo.toml",
            "scripts/release",
        ] {
            assert!(!is_a_guard(path), "{path}");
        }
    }
}
