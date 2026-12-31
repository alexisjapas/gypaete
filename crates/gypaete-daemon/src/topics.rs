//! The files of the topics of a repository, for its page (ADR 0066): those of
//! main, and what the branches that work on a topic made of its file.
//!
//! What they say is for the clients to read: they are handed over as they
//! are. As all that runs git, this is called from a thread of its own.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use gypaete_git::{Git, GitError, LocalBranch, TreeFile, Worktree};
use gypaete_proto::{TopicFile, TopicFiles};
use gypaete_topics::{DIRECTORY, MOST_BYTES, Topic, Topics, roadmap};

/// The most files that are told, those of main first. The page is made for
/// sixty topics.
const FILES: usize = 200;

/// The most bytes of all those that are told. One topic is a kilobyte.
const BYTES: usize = 1 << 20;

/// What a folder has: the text of each topic by its name.
type Files = BTreeMap<String, String>;

/// Where the topics are read from.
pub(crate) struct Places<'a> {
    pub(crate) git: &'a dyn Git,
    /// The repository.
    pub(crate) directory: &'a Path,
    /// Its worktrees, the main one first.
    pub(crate) worktrees: &'a [Worktree],
    /// The commit the main one has; empty when there is none yet.
    pub(crate) head: &'a str,
    /// The branches to look at, the one committed to last first.
    pub(crate) branches: &'a [LocalBranch],
}

/// The files of the topics, by name, that of main before those of branches.
///
/// What cannot be read on one branch is passed over: it is not worth the rest
/// of the page.
pub(crate) fn read(places: &Places<'_>) -> TopicFiles {
    let main = places.worktrees.first();
    // Those of the branches are mostly the same ones: they are counted once.
    let (main, mut left_out) = main.map(|main| in_folder(&main.path)).unwrap_or_default();
    let mut trees = Trees::new(places);
    // What each branch changed since it left main, of what counts.
    let mut changed: BTreeMap<String, Vec<(&str, String)>> = BTreeMap::new();
    for branch in places.branches {
        match changed_on(branch, &main, places, &mut trees) {
            Ok(files) => {
                for (name, text) in files {
                    let versions = changed.entry(name).or_default();
                    versions.push((&branch.name, text));
                }
            }
            Err(error) => {
                let name = &branch.name;
                log::warn!("the topics of the branch {name} are not read: {error}");
            }
        }
    }
    let mut told: Vec<TopicFile> = main
        .iter()
        .map(|(name, text)| file(name, "", text))
        .collect();
    for (name, mut versions) in changed {
        // Not in main yet, and in several branches: those that work on it
        // know best, or else the one committed to last.
        if !main.contains_key(&name) {
            let theirs = |(branch, text): &(&str, String)| is_tied(&name, branch, None, text);
            if versions.iter().any(theirs) {
                versions.retain(theirs);
            } else {
                versions.truncate(1);
            }
        }
        let versions = versions.iter();
        told.extend(versions.map(|(branch, text)| file(&name, branch, text)));
    }
    let mut bytes = 0;
    let all = told.len();
    let mut files: Vec<TopicFile> = told
        .into_iter()
        .take(FILES)
        .take_while(|file| {
            bytes += file.text.len();
            bytes <= BYTES
        })
        .collect();
    left_out += all - files.len();
    // Of one topic, that of main is first, then the branches as they came.
    files.sort_by(|a, b| a.name.cmp(&b.name));
    TopicFiles {
        files,
        left_out: left_out as u64,
    }
}

/// Whether a branch works on a topic, from what main says of it, if it has
/// it, and from what the branch does.
fn is_tied(name: &str, branch: &str, main: Option<&String>, text: &str) -> bool {
    let versions = main.map(String::as_str).into_iter().chain([text]);
    let versions: Vec<Topic> = versions.map(Topic::read).collect();
    roadmap::is_tied(name, branch, &versions)
}

fn file(name: &str, branch: &str, text: &str) -> TopicFile {
    TopicFile {
        name: name.to_owned(),
        branch: branch.to_owned(),
        text: text.to_owned(),
    }
}

/// The topics of a working tree, as its files are now, and how many of them
/// cannot be read or are too many.
fn in_folder(top: &Path) -> (Files, usize) {
    let mut files = Files::new();
    let topics = Topics::of(top);
    let names = topics.names().unwrap_or_default();
    let mut left_out = names.len().saturating_sub(FILES);
    for name in names.into_iter().take(FILES) {
        match topics.read(&name) {
            Ok(topic) => {
                files.insert(name, topic.text().to_owned());
            }
            Err(_) => left_out += 1,
        }
    }
    (files, left_out)
}

/// The topics that a branch changed since it left main, among those that it
/// works on and those that main does not have: in the folder of its worktree,
/// or in its last commit when it has none.
fn changed_on(
    branch: &LocalBranch,
    main: &Files,
    places: &Places<'_>,
    trees: &mut Trees<'_>,
) -> Result<Files, GitError> {
    let mut worktrees = places.worktrees.iter().enumerate();
    let worktree = worktrees.find(|(_, tree)| tree.branch.as_ref() == Some(&branch.name));
    let mut files = match worktree {
        // That is main itself.
        Some((0, _)) => return Ok(Files::new()),
        Some((_, worktree)) => in_folder(&worktree.path).0,
        // It has nothing that main does not.
        None if branch.apart.is_some_and(|(ahead, _)| ahead == 0) => return Ok(Files::new()),
        None => trees.unlike_main(&branch.commit)?,
    };
    files.retain(|name, text| {
        let in_main = main.get(name);
        in_main != Some(text) && (in_main.is_none() || is_tied(name, &branch.name, in_main, text))
    });
    // Asked last, and mostly not at all: git has to go through the history
    // for it.
    if !files.is_empty() {
        // What is as it was then was not changed here: main went on since.
        let then = trees.when_it_left(&branch.commit, &files)?;
        files.retain(|name, text| then.get(name) != Some(text));
    }
    Ok(files)
}

/// The folders of topics that commits have, each read once.
struct Trees<'a> {
    git: &'a dyn Git,
    directory: &'a Path,
    head: &'a str,
    /// By commit.
    of: HashMap<String, String>,
    /// By tree: the files, by the name of their topic.
    files: HashMap<String, HashMap<String, TreeFile>>,
}

impl<'a> Trees<'a> {
    fn new(places: &Places<'a>) -> Self {
        let mut trees = Self {
            git: places.git,
            directory: places.directory,
            head: places.head,
            of: HashMap::new(),
            files: HashMap::new(),
        };
        let commits = places.branches.iter().map(|branch| branch.commit.as_str());
        let commits: Vec<&str> = commits
            .chain([places.head])
            .filter(|c| !c.is_empty())
            .collect();
        if let Err(error) = trees.look_at(&commits) {
            log::warn!("the topics of the branches are not read: {error}");
        }
        trees
    }

    fn look_at(&mut self, commits: &[&str]) -> Result<(), GitError> {
        if commits.is_empty() {
            return Ok(());
        }
        let trees = self.git.trees(self.directory, commits, DIRECTORY)?;
        let found = commits.iter().zip(trees);
        let found = found.filter_map(|(commit, tree)| Some(((*commit).to_owned(), tree?)));
        self.of.extend(found);
        Ok(())
    }

    /// The files a commit has that are not those of main, by what git says of
    /// them.
    fn unlike_main(&mut self, commit: &str) -> Result<Files, GitError> {
        let Some(tree) = self.of.get(commit).cloned() else {
            return Ok(Files::new());
        };
        let main = self.of.get(self.head).cloned();
        if main.as_ref() == Some(&tree) {
            return Ok(Files::new());
        }
        let main = match main {
            Some(main) => self.files(&main)?,
            None => HashMap::new(),
        };
        let mut unlike = self.files(&tree)?;
        unlike.retain(|name, file| {
            let main = main.get(name);
            main.is_none_or(|main| main.object != file.object)
        });
        let mut unlike: Vec<TreeFile> = unlike.into_values().collect();
        unlike.sort_by(|a, b| a.name.cmp(&b.name));
        unlike.truncate(FILES);
        self.read(&unlike)
    }

    /// What those of `files` were in the commit where a branch left main.
    fn when_it_left(&mut self, commit: &str, files: &Files) -> Result<Files, GitError> {
        if self.head.is_empty() {
            return Ok(Files::new());
        }
        let base = self
            .git
            .common_ancestor(self.directory, self.head, commit)?;
        let Some(base) = base else {
            return Ok(Files::new());
        };
        if !self.of.contains_key(&base) {
            self.look_at(&[&base])?;
        }
        let Some(tree) = self.of.get(&base).cloned() else {
            return Ok(Files::new());
        };
        let mut then = self.files(&tree)?;
        then.retain(|name, _| files.contains_key(name));
        self.read(&then.into_values().collect::<Vec<_>>())
    }

    fn files(&mut self, tree: &str) -> Result<HashMap<String, TreeFile>, GitError> {
        if let Some(files) = self.files.get(tree) {
            return Ok(files.clone());
        }
        let files = self.git.files(self.directory, tree)?;
        let files: HashMap<String, TreeFile> = files
            .into_iter()
            .filter_map(|file| Some((gypaete_topics::name_of_file(&file.name)?.to_owned(), file)))
            .collect();
        self.files.insert(tree.to_owned(), files.clone());
        Ok(files)
    }

    /// The text of these files, by the name of their topic. One that is too
    /// long or is not text is passed over.
    fn read(&self, files: &[TreeFile]) -> Result<Files, GitError> {
        let files: Vec<&TreeFile> = files
            .iter()
            .filter(|file| file.size <= MOST_BYTES)
            .collect();
        if files.is_empty() {
            return Ok(Files::new());
        }
        let objects: Vec<&str> = files.iter().map(|file| file.object.as_str()).collect();
        let blobs = self.git.blobs(self.directory, &objects)?;
        let texts = files.into_iter().zip(blobs);
        Ok(texts
            .filter_map(|(file, blob)| {
                let name = gypaete_topics::name_of_file(&file.name)?;
                Some((name.to_owned(), String::from_utf8(blob).ok()?))
            })
            .collect())
    }
}
