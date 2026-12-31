//! What the files of a repository say its owner has to decide: the lines
//! `- Decide: ...` of its topics (ADR 0066), and the decision records that
//! are still proposed.
//!
//! It is asked for each repository, and again whenever one changed: only the
//! files of its working trees are read, and no more than some of them. As all
//! that runs git, it is called from a thread of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::Path;
use std::time::{Duration, Instant};

use gypaete_git::{LocalBranch, Worktree};
use gypaete_proto::{
    Decision, DecisionList, Document, ErrorCode, ErrorReply, ReadDecisionDocument, TopicFile,
};
use gypaete_topics::{RECORDS, Record, Topic, record_number, roadmap};

use crate::overview::{inside, text_of};
use crate::questions::DOCUMENT_BYTES;
use crate::repositories::{Repositories, name_of, usable};
use crate::topics::{self, Places};

/// The most records that are looked at in one working tree, the last ones
/// first.
const FILES: usize = 1000;

/// How much of a record is read: its status and what it says in short are at
/// its beginning.
const BEGINNING: u64 = 16 << 10;

/// How long the records are read. On a disk that is slow or far, what was
/// found by then is told.
const ENOUGH: Duration = Duration::from_secs(2);

/// The most characters of a text that is told of a decision.
const CHARACTERS: usize = 2000;

impl Repositories {
    pub(crate) fn decisions(&self, repository: &str) -> Result<DecisionList, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let head = if main.head.bytes().any(|digit| digit != b'0') {
            main.head.as_str()
        } else {
            ""
        };
        // The branches that are checked out, as git just told them: asking
        // how far each one is would take longer than all the rest.
        let branches: Vec<LocalBranch> = listed
            .iter()
            .skip(1)
            .filter(|worktree| !worktree.prunable)
            .filter_map(|worktree| {
                Some(LocalBranch {
                    name: worktree.branch.clone()?,
                    commit: worktree.head.clone(),
                    committed_at: 0,
                    subject: String::new(),
                    apart: None,
                })
            })
            .collect();
        let topics = topics::read(&Places {
            git: self.git.as_ref(),
            directory: &known.path,
            worktrees: &listed,
            head,
            branches: &branches,
        });
        let mut records = Records::new(Instant::now() + ENOUGH);
        for (index, worktree) in listed.iter().enumerate() {
            if !worktree.prunable && !worktree.bare {
                records.look_in(&worktree.path, &name_of(index, worktree));
            }
        }
        let mut decisions = of_topics(&topics.files, &listed);
        let left_out = topics.left_out + records.left_out;
        for (file, (record, worktree)) in records.proposed.into_iter().rev() {
            let document = format!("{RECORDS}/{file}");
            let title = shortened(&record.title);
            let short = shortened(&record.short);
            let mut named = false;
            for decision in decisions.iter_mut().filter(|d| d.document == document) {
                decision.record_title.clone_from(&title);
                decision.short.clone_from(&short);
                named = true;
            }
            if !named {
                decisions.push(Decision {
                    document,
                    record_title: title,
                    short,
                    worktree,
                    ..Decision::default()
                });
            }
        }
        Ok(DecisionList {
            decisions,
            left_out,
        })
    }

    /// The document of a decision that waits, and of nothing else.
    pub(crate) fn decision_document(
        &self,
        read: &ReadDecisionDocument,
    ) -> Result<Document, ErrorReply> {
        let missing = || {
            let what = format!("no decision that waits has the document {}", read.document);
            ErrorReply::new(ErrorCode::NotFound, what)
        };
        let known = self.decisions(&read.repository)?;
        let is_theirs = known.decisions.iter().any(|decision| {
            decision.document == read.document && decision.worktree == read.worktree
        });
        if !is_theirs || read.document.is_empty() {
            return Err(missing());
        }
        let known = self.resolve(&read.repository, None)?;
        let listed = self.listed(&known.path)?;
        let mut worktrees = listed.iter().enumerate();
        let worktree = worktrees.find(|(index, tree)| name_of(*index, tree) == read.worktree);
        let top = worktree.and_then(|(_, tree)| tree.path.canonicalize().ok());
        // What a topic of a branch links to can be in main only.
        let tops = top.into_iter().chain(listed[0].path.canonicalize());
        let path = tops
            .filter_map(|top| inside(&top, &read.document))
            .next()
            .ok_or_else(missing)?;
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|file| file.take(DOCUMENT_BYTES as u64).read_to_end(&mut bytes))
            .map_err(|_| missing())?;
        Ok(Document {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            text: text_of(bytes),
            path: String::new(),
        })
    }
}

/// What the topics say, each from the version of its file that its card
/// shows: that of the branch that works on it, or that of main.
fn of_topics(files: &[TopicFile], listed: &[Worktree]) -> Vec<Decision> {
    let files = files
        .iter()
        .map(|file| (file.name.as_str(), file.branch.as_str(), file.text.as_str()));
    let mut decisions = Vec::new();
    for known in roadmap::gather(files) {
        let on_a_branch = known.branches.first();
        let branch = on_a_branch.map_or("", |(branch, _)| branch.as_str());
        let Some(topic) = on_a_branch.map(|(_, topic)| topic).or(known.main.as_ref()) else {
            continue;
        };
        let mut worktrees = listed.iter().enumerate().skip(1);
        let worktree = worktrees
            .find(|(_, tree)| tree.branch.as_deref() == Some(branch))
            .map(|(index, tree)| name_of(index, tree));
        decisions.extend(of_topic(&known.name, topic, &worktree.unwrap_or_default()));
    }
    decisions
}

fn of_topic<'a>(
    name: &'a str,
    topic: &'a Topic,
    worktree: &'a str,
) -> impl Iterator<Item = Decision> + 'a {
    let asked = topic.decisions().iter();
    asked
        .filter(|decision| !decision.question.is_empty())
        .map(move |decision| Decision {
            topic: name.to_owned(),
            topic_title: shortened(topic.title()),
            purpose: shortened(topic.goal()),
            question: shortened(&decision.question),
            document: decision.document.clone().unwrap_or_default(),
            changes: shortened(&decision.changes),
            recommended: shortened(&decision.recommended),
            refused: shortened(&decision.refused),
            worktree: worktree.to_owned(),
            ..Decision::default()
        })
}

fn shortened(text: &str) -> String {
    match text.char_indices().nth(CHARACTERS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// The records of the working trees of a repository.
struct Records {
    until: Instant,
    /// Those that wait, by the name of their file, with the worktree they
    /// were read in.
    proposed: BTreeMap<String, (Record, String)>,
    /// All those that main has.
    in_main: BTreeSet<String>,
    left_out: u64,
}

impl Records {
    fn new(until: Instant) -> Self {
        Self {
            until,
            proposed: BTreeMap::new(),
            in_main: BTreeSet::new(),
            left_out: 0,
        }
    }

    /// Looks at those of a working tree, the main one before the others. One
    /// that waits in main and does not in a worktree was answered there; one
    /// that main has and that waits in a worktree only is an old copy.
    fn look_in(&mut self, top: &Path, worktree: &str) {
        let Some(folder) = folder_of(top) else {
            return;
        };
        let names = std::fs::read_dir(&folder).into_iter().flatten();
        let names = names.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
        let mut names: Vec<String> = names.filter(|name| record_number(name).is_some()).collect();
        names.sort_unstable_by(|a, b| b.cmp(a));
        let is_main = worktree.is_empty();
        if is_main {
            self.in_main = names.iter().cloned().collect();
        } else {
            names.retain(|name| !self.in_main.contains(name) || self.proposed.contains_key(name));
        }
        let mut left = names.len();
        for name in names.into_iter().take(FILES) {
            if Instant::now() > self.until {
                break;
            }
            left -= 1;
            let Some(text) = beginning(&folder.join(&name)) else {
                self.left_out += 1;
                continue;
            };
            let record = Record::read(&text);
            if !record.is_proposed {
                self.proposed.remove(&name);
            } else if !self.in_main.contains(&name) || is_main {
                let found = (record, worktree.to_owned());
                self.proposed.entry(name).or_insert(found);
            }
        }
        self.left_out += left as u64;
    }
}

/// The folder of the records of a working tree, if it is in it: a repository
/// can come from anywhere, and a link out of it is not followed.
fn folder_of(top: &Path) -> Option<std::path::PathBuf> {
    let top = top.canonicalize().ok()?;
    let folder = top.join(RECORDS).canonicalize().ok()?;
    (folder.is_dir() && folder.starts_with(&top)).then_some(folder)
}

/// The beginning of a plain file. Looked at before it is opened: opening a
/// pipe waits.
fn beginning(path: &Path) -> Option<String> {
    let is_file = std::fs::symlink_metadata(path).is_ok_and(|found| found.is_file());
    if !is_file {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(BEGINNING).read_to_end(&mut bytes))
        .ok()?;
    Some(text_of(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_are_read_no_longer_than_it_is_worth() {
        let top = std::env::temp_dir().join(format!("gypaete-records-{}", std::process::id()));
        let folder = top.join(RECORDS);
        std::fs::create_dir_all(&folder).expect("create a directory");
        for number in 1..4 {
            let path = folder.join(format!("000{number}-a.md"));
            std::fs::write(path, "# A\n\n- Status: Proposed\n").expect("write a file");
        }
        let mut late = Records::new(Instant::now() - Duration::from_millis(1));
        late.look_in(&top, "");
        assert_eq!((late.proposed.len(), late.left_out), (0, 3));
        let mut records = Records::new(Instant::now() + ENOUGH);
        records.look_in(&top, "");
        assert_eq!((records.proposed.len(), records.left_out), (3, 0));
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_long_text_is_cut_and_says_so() {
        assert_eq!(shortened("short"), "short");
        let cut = shortened(&"é".repeat(CHARACTERS + 1));
        assert_eq!(cut.chars().count(), CHARACTERS + 1);
        assert!(cut.ends_with('…'));
    }
}
