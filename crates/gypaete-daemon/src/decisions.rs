//! What the files of a repository say its owner has to decide: the lines
//! `- Decide: ...` of its topics (ADR 0066), and the decision records that
//! are still proposed.
//!
//! Main and every branch that is checked out count. One of them settles what
//! another one still has when it no longer has what both started from: a
//! branch that wrote down what was decided speaks for main, which hears of it
//! once it is merged, and main speaks for a branch that is behind. One that
//! never had it says nothing of it. Where git cannot tell, it waits.
//!
//! It is asked for each repository, and again whenever one changed: only the
//! files of its working trees are read, and no more than some of them. As all
//! that runs git, it is called from a thread of its own.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gypaete_git::{Git, GitError, LocalBranch, TreeFile, Worktree};
use gypaete_proto::{
    Decision, DecisionList, Document, ErrorCode, ErrorReply, ReadDecisionDocument, TopicFile,
};
use gypaete_topics::{
    DIRECTORY, LINES_TOLD as OF_A_TOPIC, RECORDS, Record, Topic, record_number, roadmap,
};

use sha2::{Digest as _, Sha256};

use crate::overview::{inside, text_of};
use crate::questions::DOCUMENT_BYTES;
use crate::repositories::{Repositories, name_of, usable};
use crate::topics::{self, Before, Places};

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

/// The most decisions that are told of a repository: the window shows each.
const DECISIONS: usize = 100;

/// The most bytes of all their texts, and of what is told to be settled. A
/// reply that is too long would cut the client off.
const BYTES: usize = 256 << 10;
const SETTLED_BYTES: usize = 64 << 10;

/// The most bytes of a file that is read as it was in a commit.
const PAST_BYTES: u64 = 256 << 10;

/// The most other computers whose main working tree is compared.
const OTHERS: usize = 8;

impl Repositories {
    /// `other_mains` are the commits that the main working trees of the same
    /// repository have on other computers.
    pub(crate) fn decisions(
        &self,
        repository: &str,
        other_mains: &[String],
    ) -> Result<DecisionList, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let head = commit_of(main);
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
        let (topics, before) = topics::read_with_before(&Places {
            git: self.git.as_ref(),
            directory: &known.path,
            worktrees: &listed,
            head,
            branches: &branches,
        });
        let past = Past {
            git: self.git.as_ref(),
            directory: &known.path,
        };
        let mut found = of_topics(&topics.files, &before, &listed);
        found.left_out += topics.left_out;
        let until = Instant::now() + ENOUGH;
        let trees: Vec<Tree<'_>> = listed
            .iter()
            .enumerate()
            .filter(|(_, worktree)| !worktree.prunable && !worktree.bare)
            .map(|(index, worktree)| {
                Tree::look_in(
                    &worktree.path,
                    name_of(index, worktree),
                    commit_of(worktree),
                    until,
                )
            })
            .collect();
        // The same file of two worktrees is one that is not known.
        let unread: BTreeSet<&str> = trees.iter().flat_map(Tree::unread).collect();
        found.left_out += unread.len() as u64;
        found.add_records(records_that_wait(&trees, &past));
        if let Some(main) = trees.first() {
            for other in other_mains.iter().take(OTHERS) {
                let since = past.settled_since(other, main, &topics.files, topics.left_out == 0);
                found.settled.extend(since);
            }
        }
        for decision in &mut found.decisions {
            // Nothing is to be read there, and what follows a link that leads
            // nowhere can be any text.
            let is_there = shortened(&decision.document) == decision.document
                && document_path(&listed, &decision.worktree, &decision.document).is_some();
            if !is_there {
                decision.document.clear();
            }
        }
        Ok(found.told())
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
        let known = self.decisions(&read.repository, &[])?;
        let is_theirs = known.decisions.iter().any(|decision| {
            decision.document == read.document && decision.worktree == read.worktree
        });
        if !is_theirs || read.document.is_empty() {
            return Err(missing());
        }
        let known = self.resolve(&read.repository, None)?;
        let listed = self.listed(&known.path)?;
        let path = document_path(&listed, &read.worktree, &read.document).ok_or_else(missing)?;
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

/// The commit a working tree has; empty when there is none yet.
fn commit_of(worktree: &Worktree) -> &str {
    if worktree.head.bytes().any(|digit| digit != b'0') {
        &worktree.head
    } else {
        ""
    }
}

/// Where the document of a decision is: in the worktree it was read in, or
/// else in main, as what a topic of a branch links to can be there only.
fn document_path(listed: &[Worktree], worktree: &str, document: &str) -> Option<PathBuf> {
    if document.is_empty() {
        return None;
    }
    let mut worktrees = listed.iter().enumerate();
    let its = worktrees.find(|(index, tree)| name_of(*index, tree) == worktree);
    let tops = its.map(|(_, tree)| tree).into_iter().chain(listed.first());
    tops.filter_map(|tree| inside(&tree.path.canonicalize().ok()?, document))
        .next()
}

/// What was found, before it is cut to what can be told.
#[derive(Default)]
struct Found {
    decisions: Vec<Decision>,
    settled: BTreeSet<String>,
    left_out: u64,
}

impl Found {
    /// Puts each record under the questions that name it, or else after them.
    fn add_records(&mut self, records: WhatWaits) {
        self.settled.extend(records.settled);
        for (file, (found, worktree)) in records.proposed.into_iter().rev() {
            let record = Decision {
                document: format!("{RECORDS}/{file}"),
                record_title: shortened(&found.record.title),
                short: shortened(&found.record.short),
                edition: found.edition,
                worktree,
                ..Decision::default()
            };
            let mut named = false;
            let decisions = self.decisions.iter_mut();
            for decision in decisions.filter(|known| known.document == record.document) {
                decision.record_title.clone_from(&record.record_title);
                decision.short.clone_from(&record.short);
                decision.edition = record.edition;
                named = true;
            }
            if !named {
                self.decisions.push(record);
            }
        }
    }

    fn told(self) -> DecisionList {
        let all = self.decisions.len();
        let mut bytes = 0;
        let decisions = self.decisions.into_iter().take(DECISIONS);
        let decisions: Vec<Decision> = decisions
            .take_while(|decision| {
                bytes += bytes_of(decision);
                bytes <= BYTES
            })
            .collect();
        let mut bytes = 0;
        // What is not told to be settled waits, on the other computer.
        let settled = self.settled.into_iter().take_while(|key| {
            bytes += key.len();
            bytes <= SETTLED_BYTES
        });
        DecisionList {
            left_out: self.left_out + (all - decisions.len()) as u64,
            settled: settled.collect(),
            decisions,
        }
    }
}

fn bytes_of(decision: &Decision) -> usize {
    let texts = [
        &decision.topic,
        &decision.topic_title,
        &decision.purpose,
        &decision.question,
        &decision.document,
        &decision.record_title,
        &decision.short,
        &decision.changes,
        &decision.recommended,
        &decision.refused,
        &decision.worktree,
    ];
    texts.into_iter().map(String::len).sum()
}

/// What the topics say: what main waits for, unless a branch that works on
/// the topic settled it, and what those branches added.
fn of_topics(files: &[TopicFile], before: &Before, listed: &[Worktree]) -> Found {
    let files = files
        .iter()
        .map(|file| (file.name.as_str(), file.branch.as_str(), file.text.as_str()));
    let mut found = Found::default();
    for known in roadmap::gather(files) {
        let read = |topic: &Topic, worktree: &str| Lines::read(&known.name, topic, worktree);
        let main = known.main.as_ref().map(|main| read(main, ""));
        let main = main.unwrap_or_default();
        let branches: Vec<Version> = known
            .branches
            .iter()
            .map(|(branch, topic)| {
                let mut worktrees = listed.iter().enumerate().skip(1);
                let worktree = worktrees
                    .find(|(_, tree)| tree.branch.as_deref() == Some(branch))
                    .map(|(index, tree)| name_of(index, tree))
                    .unwrap_or_default();
                let then = before.get(&(known.name.clone(), branch.clone()));
                Version {
                    now: read(topic, &worktree),
                    then: then.map_or_else(Lines::default, |text| read(&Topic::read(text), "")),
                }
            })
            .collect();
        let versions = branches.iter().map(|branch| &branch.now).chain([&main]);
        found.left_out += versions.map(|lines| lines.left_out).sum::<u64>();
        for decision in &main.told {
            if branches.iter().any(|branch| branch.settled(decision)) {
                found.settled.insert(decision.key());
                continue;
            }
            // As a branch wrote it again, or else as it is where somebody
            // works on it, or in main.
            let mut theirs = branches
                .iter()
                .filter_map(|branch| branch.rewrote(decision));
            let carried = || branches.iter().find_map(|branch| branch.now.find(decision));
            let decision = theirs.next().cloned().unwrap_or_else(|| Decision {
                worktree: carried().map_or(String::new(), |known| known.worktree.clone()),
                ..decision.clone()
            });
            found.decisions.push(decision);
        }
        let mut added: Vec<Decision> = Vec::new();
        for branch in &branches {
            for decision in &branch.now.told {
                let key = decision.key();
                let is_known =
                    main.keys.contains(&key) || added.iter().any(|known| known.key() == key);
                // What it had when it left main, which main has no more, was
                // decided in main since.
                if !is_known && !branch.then.keys.contains(&key) {
                    added.push(decision.clone());
                }
            }
        }
        found.decisions.append(&mut added);
    }
    found
}

/// What one branch waits for on a topic, and what it did when it left main.
struct Version {
    now: Lines,
    then: Lines,
}

impl Version {
    /// It had it, and took it out.
    fn settled(&self, decision: &Decision) -> bool {
        let key = decision.key();
        self.then.keys.contains(&key) && !self.now.keys.contains(&key)
    }

    /// The same question with something else said of it.
    fn rewrote(&self, decision: &Decision) -> Option<&Decision> {
        let now = self.now.find(decision)?;
        let then = self.then.find(decision);
        (!then.is_some_and(|then| then.reads_as(now))).then_some(now)
    }
}

/// The decisions of one version of a topic.
#[derive(Default)]
struct Lines {
    /// No more than are told.
    told: Vec<Decision>,
    /// What tells each from the others, of all of them.
    keys: BTreeSet<String>,
    left_out: u64,
}

impl Lines {
    fn read(name: &str, topic: &Topic, worktree: &str) -> Self {
        let mut lines = Self::default();
        for line in topic.decisions() {
            let question = shortened(&line.question);
            if question.is_empty() {
                continue;
            }
            let decision = Decision {
                topic: name.to_owned(),
                question,
                ..Decision::default()
            };
            // Asked twice in the same words, it is asked once.
            if !lines.keys.insert(decision.key()) {
                continue;
            }
            if lines.told.len() == OF_A_TOPIC {
                lines.left_out += 1;
                continue;
            }
            lines.told.push(Decision {
                topic_title: shortened(topic.title()),
                purpose: shortened(topic.goal()),
                document: line.document.clone().unwrap_or_default(),
                changes: shortened(&line.changes),
                recommended: shortened(&line.recommended),
                refused: shortened(&line.refused),
                worktree: worktree.to_owned(),
                ..decision
            });
        }
        lines
    }

    fn find(&self, one: &Decision) -> Option<&Decision> {
        let key = one.key();
        self.told.iter().find(|decision| decision.key() == key)
    }
}

/// A text that is not longer than is told, without what nobody sees: an agent
/// is told some of it, and its user has to have read all that it is told.
fn shortened(text: &str) -> String {
    let text: String = text.chars().filter(|letter| is_seen(*letter)).collect();
    match text.char_indices().nth(CHARACTERS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

/// Whether a character shows, or is a blank as any other: not one that hides,
/// turns or joins those around it.
fn is_seen(letter: char) -> bool {
    !letter.is_control()
        && !matches!(letter,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A record as one working tree has it.
struct Seen {
    record: Record,
    edition: u64,
}

/// The records of a working tree.
struct Tree<'a> {
    /// By its name; empty for the main one.
    worktree: String,
    head: &'a str,
    /// By the name of their file; `None` for one that was not read.
    records: BTreeMap<String, Option<Seen>>,
}

impl<'a> Tree<'a> {
    fn look_in(top: &Path, worktree: String, head: &'a str, until: Instant) -> Self {
        let mut tree = Self {
            worktree,
            head,
            records: BTreeMap::new(),
        };
        let Some(folder) = folder_of(top) else {
            return tree;
        };
        let names = std::fs::read_dir(&folder).into_iter().flatten();
        let names = names.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
        let mut names: Vec<String> = names.filter(|name| record_number(name).is_some()).collect();
        names.sort_unstable_by(|a, b| b.cmp(a));
        for (at, name) in names.into_iter().enumerate() {
            let is_read = at < FILES && Instant::now() <= until;
            let read = is_read.then(|| beginning(&folder.join(&name))).flatten();
            let seen = read.map(|(text, edition)| Seen {
                record: Record::read(&text),
                edition,
            });
            tree.records.insert(name, seen);
        }
        tree
    }

    fn unread(&self) -> impl Iterator<Item = &str> {
        let unread = self.records.iter().filter(|(_, seen)| seen.is_none());
        unread.map(|(name, _)| name.as_str())
    }

    /// Whether a record waits there; `None` when that is not known.
    fn waits(&self, name: &str) -> Option<bool> {
        match self.records.get(name) {
            Some(Some(seen)) => Some(seen.record.is_proposed),
            Some(None) => None,
            None => Some(false),
        }
    }

    fn proposed(&self) -> impl Iterator<Item = (&String, &Seen)> {
        let read = self.records.iter();
        let read = read.filter_map(|(name, seen)| Some((name, seen.as_ref()?)));
        read.filter(|(_, seen)| seen.record.is_proposed)
    }
}

/// The records that wait, by the name of their file, with the worktree they
/// were read in, and the documents of those that a worktree settled.
#[derive(Default)]
struct WhatWaits {
    proposed: BTreeMap<String, (Seen, String)>,
    settled: BTreeSet<String>,
}

fn records_that_wait(trees: &[Tree<'_>], past: &Past<'_>) -> WhatWaits {
    let mut waits = WhatWaits::default();
    let Some((main, others)) = trees.split_first() else {
        return waits;
    };
    let mut settled: BTreeSet<&str> = BTreeSet::new();
    // By file, the worktrees that propose what main does not.
    let mut added: BTreeMap<&str, Vec<&Tree<'_>>> = BTreeMap::new();
    for tree in others {
        let names = main.proposed().chain(tree.proposed()).map(|(name, _)| name);
        let apart: BTreeSet<&str> = names
            .map(String::as_str)
            .filter(|name| match (main.waits(name), tree.waits(name)) {
                (Some(here), Some(there)) => here != there,
                // What main has could not be read: the worktree says it.
                (None, there) => there == Some(true),
                (_, None) => false,
            })
            .collect();
        let before = past.proposed_before(main.head, tree.head, &apart);
        for name in apart {
            match (tree.waits(name) == Some(true), before.contains(name)) {
                // It was answered there, and main hears of it once it is
                // merged.
                (false, true) => drop(settled.insert(name)),
                (true, false) => added.entry(name).or_default().push(tree),
                // One is an old copy of the other, or never had it.
                _ => {}
            }
        }
    }
    // One that a worktree made on top of another one settled.
    added.retain(|name, theirs| {
        let answered = others
            .iter()
            .filter(|tree| tree.records.contains_key(*name) && tree.waits(name) == Some(false));
        let answered: Vec<&Tree<'_>> = answered.collect();
        theirs.retain(|tree| {
            !answered.iter().any(|other| {
                let names = BTreeSet::from([*name]);
                !past
                    .proposed_before(tree.head, other.head, &names)
                    .is_empty()
            })
        });
        !theirs.is_empty()
    });
    let first = added.iter().map(|(name, theirs)| (*name, theirs[0]));
    let of_main = main.proposed().map(|(name, _)| (name.as_str(), main));
    let found = first.chain(of_main.filter(|(name, _)| !settled.contains(name)));
    for (name, tree) in found {
        if let Some(Some(seen)) = tree.records.get(name) {
            let seen = Seen {
                record: seen.record.clone(),
                edition: seen.edition,
            };
            let place = (seen, tree.worktree.clone());
            waits.proposed.insert(name.to_owned(), place);
        }
    }
    let documents = settled.into_iter().map(|name| format!("{RECORDS}/{name}"));
    waits.settled = documents.collect();
    waits
}

/// What the commits of a repository had.
struct Past<'a> {
    git: &'a dyn Git,
    directory: &'a Path,
}

impl Past<'_> {
    /// Which of these records were proposed where two commits parted.
    /// Nothing is known to have been when git cannot tell.
    fn proposed_before(&self, one: &str, other: &str, names: &BTreeSet<&str>) -> BTreeSet<String> {
        let read = || -> Result<BTreeSet<String>, GitError> {
            let Some(base) = self.git.common_ancestor(self.directory, one, other)? else {
                return Ok(BTreeSet::new());
            };
            let trees = self.git.trees(self.directory, &[&base], RECORDS)?;
            let [Some(tree)] = &trees[..] else {
                return Ok(BTreeSet::new());
            };
            let mut files = self.git.files(self.directory, tree)?;
            files.retain(|file| names.contains(&*file.name));
            let records = self.texts(files)?.into_iter();
            Ok(records
                .filter(|(_, text)| proposes(text))
                .map(|(name, _)| name)
                .collect())
        };
        if names.is_empty() || one.is_empty() || other.is_empty() {
            return BTreeSet::new();
        }
        read().unwrap_or_else(|error| {
            log::warn!("what branches had of the records is not known: {error}");
            BTreeSet::new()
        })
    }

    /// Some files with their text, but for those that are too long.
    fn texts(&self, mut files: Vec<TreeFile>) -> Result<Vec<(String, Vec<u8>)>, GitError> {
        files.retain(|file| file.size <= PAST_BYTES);
        files.truncate(FILES);
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let objects: Vec<&str> = files.iter().map(|file| file.object.as_str()).collect();
        let texts = self.git.blobs(self.directory, &objects)?;
        Ok(files.into_iter().map(|file| file.name).zip(texts).collect())
    }

    /// What main settled since it parted from the main working tree of
    /// another computer. Nothing when it does not know the commit of that
    /// one, which is then ahead of it.
    fn settled_since(
        &self,
        other: &str,
        main: &Tree<'_>,
        topics: &[TopicFile],
        is_whole: bool,
    ) -> BTreeSet<String> {
        let is_a_commit = matches!(other.len(), 40 | 64)
            && other.bytes().all(|digit| digit.is_ascii_hexdigit())
            && !main.head.is_empty();
        if !is_a_commit || other == main.head {
            return BTreeSet::new();
        }
        let base = self.git.common_ancestor(self.directory, main.head, other);
        let Ok(Some(base)) = base else {
            return BTreeSet::new();
        };
        let mut settled = BTreeSet::new();
        for (file, text) in self.changed_since(&base, main.head, DIRECTORY) {
            let Some(name) = gypaete_topics::name_of_file(&file) else {
                continue;
            };
            let mut mains = topics.iter().filter(|file| file.branch.is_empty());
            let now = mains.find(|file| file.name == name);
            if now.is_none() && !is_whole {
                continue;
            }
            let now = now.map(|file| Lines::read(name, &Topic::read(&file.text), ""));
            let now = now.unwrap_or_default();
            let then = Lines::read(name, &Topic::read(text_of(text)), "");
            settled.extend(then.keys.difference(&now.keys).cloned());
        }
        for (name, text) in self.changed_since(&base, main.head, RECORDS) {
            let was_answered = record_number(&name).is_some()
                && proposes(&text)
                && main.waits(&name) == Some(false);
            if was_answered {
                settled.insert(format!("{RECORDS}/{name}"));
            }
        }
        settled
    }

    /// The files right in a folder that are no longer as they were in
    /// `before`, with what they were.
    fn changed_since(&self, before: &str, now: &str, folder: &str) -> Vec<(String, Vec<u8>)> {
        let read = || -> Result<Vec<(String, Vec<u8>)>, GitError> {
            let trees = self.git.trees(self.directory, &[before, now], folder)?;
            let [Some(before), now] = &trees[..] else {
                return Ok(Vec::new());
            };
            if Some(before) == now.as_ref() {
                return Ok(Vec::new());
            }
            let now = match now {
                Some(now) => self.git.files(self.directory, now)?,
                None => Vec::new(),
            };
            let now: HashMap<&str, &str> = now
                .iter()
                .map(|file| (file.name.as_str(), file.object.as_str()))
                .collect();
            let mut files = self.git.files(self.directory, before)?;
            files.retain(|file| now.get(file.name.as_str()) != Some(&&*file.object));
            self.texts(files)
        };
        read().unwrap_or_else(|error| {
            log::warn!("what {folder} was is not known: {error}");
            Vec::new()
        })
    }
}

/// Whether a record, as git gives it, was proposed.
fn proposes(text: &[u8]) -> bool {
    let beginning = &text[..text.len().min(BEGINNING as usize)];
    Record::read(&text_of(beginning.to_vec())).is_proposed
}

/// The folder of the records of a working tree, if it is in it: a repository
/// can come from anywhere, and a link out of it is not followed.
fn folder_of(top: &Path) -> Option<PathBuf> {
    let top = top.canonicalize().ok()?;
    let folder = top.join(RECORDS).canonicalize().ok()?;
    (folder.is_dir() && folder.starts_with(&top)).then_some(folder)
}

/// The beginning of a plain file, and a number that is another one when it is
/// not the same file. Looked at before it is opened: opening a pipe waits.
fn beginning(path: &Path) -> Option<(String, u64)> {
    let found = std::fs::symlink_metadata(path).ok()?;
    if !found.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(BEGINNING).read_to_end(&mut bytes))
        .ok()?;
    let edition = edition(found.len(), &bytes);
    Some((text_of(bytes), edition))
}

/// The number of a file of this length that begins so. It is kept on disk
/// and compared between computers: it is the same for every build.
fn edition(length: u64, beginning: &[u8]) -> u64 {
    let digest = Sha256::new()
        .chain_update(length.to_be_bytes())
        .chain_update(beginning)
        .finalize();
    let number = digest.iter().take(8);
    let number = number.fold(0, |number, byte| number << 8 | u64::from(*byte));
    // Never the one that stands for no record.
    number | 1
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
        let look = |until| Tree::look_in(&top, String::new(), "", until);
        let late = look(Instant::now() - Duration::from_millis(1));
        assert_eq!((late.proposed().count(), late.unread().count()), (0, 3));
        let tree = look(Instant::now() + ENOUGH);
        assert_eq!((tree.proposed().count(), tree.unread().count()), (3, 0));
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_long_text_is_cut_and_says_so() {
        assert_eq!(shortened("short"), "short");
        let cut = shortened(&"é".repeat(CHARACTERS + 1));
        assert_eq!(cut.chars().count(), CHARACTERS + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn what_nobody_sees_is_not_told() {
        let hidden = "Which\u{200b} quay\u{202e}?\u{e0041}\u{e0042}\u{7}";
        assert_eq!(shortened(hidden), "Which quay?");
        assert_eq!(shortened("Où ça, « là » ? 桟橋"), "Où ça, « là » ? 桟橋");
    }

    #[test]
    fn no_more_is_told_than_a_reply_can_hold() {
        let decision = Decision {
            purpose: "p".repeat(CHARACTERS),
            changes: "c".repeat(CHARACTERS),
            ..Decision::default()
        };
        let found = |count: usize| Found {
            decisions: vec![decision.clone(); count],
            left_out: 2,
            ..Found::default()
        };
        let told = found(1000).told();
        assert_eq!(told.decisions.len(), BYTES / (2 * CHARACTERS));
        assert_eq!(told.left_out, 2 + 1000 - told.decisions.len() as u64);
        let mut short = found(0);
        short.decisions = vec![Decision::default(); 1000];
        assert_eq!(short.told().decisions.len(), DECISIONS);
    }
}
