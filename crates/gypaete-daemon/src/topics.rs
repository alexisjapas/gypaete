//! The files of the topics of a repository, for its page (ADR 0066): those of
//! main, and what the branches that work on a topic made of its file.
//!
//! What they say is for the clients to read: they are handed over as they
//! are. As all that runs git, this is called from a thread of its own.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use gypaete_git::{Git, GitError, LocalBranch, TreeFile, Worktree};
use gypaete_proto::{TopicFile, TopicFiles};
use gypaete_topics::{DIRECTORY, MOST_BYTES, Topic, Topics, roadmap};

/// The most files that are told, those of main first. The page is made for
/// sixty topics.
const FILES: usize = 200;

/// The most bytes of all those that are told. One topic is a kilobyte.
const BYTES: usize = 1 << 20;

/// The most bytes that are read of what one branch has and main has not, and
/// of what all of them have. Most of what is read there is not told, but it
/// has to be read to know.
const BRANCH_BYTES: usize = 256 << 10;
const BRANCHES_BYTES: usize = 8 << 20;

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

/// What the files that branches changed were when each branch left main, by
/// the name of the topic and that of the branch.
pub(crate) type Before = HashMap<(String, String), String>;

/// The files of the topics, by name, that of main before those of branches.
///
/// What cannot be read on one branch is passed over: it is not worth the rest
/// of the page.
pub(crate) fn read(places: &Places<'_>) -> TopicFiles {
    read_all(places, None)
}

/// The same, with what each branch started from.
pub(crate) fn read_with_before(places: &Places<'_>) -> (TopicFiles, Before) {
    let mut before = Before::new();
    let files = read_all(places, Some(&mut before));
    (files, before)
}

fn read_all(places: &Places<'_>, mut before: Option<&mut Before>) -> TopicFiles {
    let main = places.worktrees.first();
    // Those of the branches are mostly the same ones: they are counted once.
    let (main, mut left_out) = main.map(|main| of_main(&main.path)).unwrap_or_default();
    let mut trees = Trees::new(places);
    let mut allowance = Allowance {
        branch: 0,
        all: BRANCHES_BYTES,
        left_out: 0,
    };
    // What each branch changed since it left main, of what counts.
    let mut changed: BTreeMap<String, Vec<(&str, String)>> = BTreeMap::new();
    for branch in places.branches {
        allowance.branch = BRANCH_BYTES;
        let is_whole = before.is_some();
        match changed_on(branch, &main, places, &mut trees, &mut allowance, is_whole) {
            Ok((files, then)) => {
                if let Some(before) = before.as_deref_mut() {
                    let then = then.into_iter();
                    before.extend(then.map(|(name, text)| ((name, branch.name.clone()), text)));
                }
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
    left_out += allowance.left_out;
    let mut told: Vec<TopicFile> = main
        .topics
        .iter()
        .map(|(name, topic)| file(name, "", topic.text()))
        .collect();
    for (name, mut versions) in changed {
        // Not in main yet, and in several branches: those that work on it
        // know best, or else the one committed to last.
        if !main.topics.contains_key(&name) {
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
fn is_tied(name: &str, branch: &str, main: Option<&Topic>, text: &str) -> bool {
    roadmap::is_tied(name, branch, main) || roadmap::is_tied(name, branch, [&Topic::read(text)])
}

fn file(name: &str, branch: &str, text: &str) -> TopicFile {
    TopicFile {
        name: name.to_owned(),
        branch: branch.to_owned(),
        text: text.to_owned(),
    }
}

/// The topics of main.
#[derive(Default)]
struct Main {
    topics: BTreeMap<String, Topic>,
    /// Those that were not read, as there is too much of them: what a branch
    /// has of them cannot be compared.
    unread: BTreeSet<String>,
}

/// The topics of the main working tree, as its files are now, and how many of
/// them cannot be read or are too many.
fn of_main(top: &Path) -> (Main, usize) {
    let mut main = Main::default();
    let mut left_out = 0;
    let mut bytes = 0;
    let folder = Topics::of(top);
    for name in folder.names().unwrap_or_default() {
        if main.topics.len() == FILES || !main.unread.is_empty() {
            main.unread.insert(name);
            continue;
        }
        match folder.text(&name) {
            Ok(text) if bytes + text.len() <= BYTES => {
                bytes += text.len();
                main.topics.insert(name, Topic::read(text));
            }
            Ok(_) => {
                main.unread.insert(name);
            }
            Err(_) => left_out += 1,
        }
    }
    left_out += main.unread.len();
    (main, left_out)
}

/// How much can still be read of the branches.
struct Allowance {
    /// Of the one that is looked at.
    branch: usize,
    all: usize,
    /// How many files were not read, or not kept, for that.
    left_out: usize,
}

impl Allowance {
    /// Whether a file of so many bytes can be read. It is left out otherwise.
    fn takes(&mut self, bytes: usize) -> bool {
        let is_taken = bytes <= self.branch.min(self.all);
        if is_taken {
            self.branch -= bytes;
            self.all -= bytes;
        } else {
            self.left_out += 1;
        }
        is_taken
    }

    /// The first files of a branch, with the topics that matter the most to it
    /// before the others: its own, then those that only it has.
    fn first<T>(
        &mut self,
        mut files: Vec<T>,
        name: impl Fn(&T) -> &str,
        branch: &str,
        main: &Main,
    ) -> Vec<T> {
        files.retain(|file| !main.unread.contains(name(file)));
        files.sort_by(|a, b| {
            let rank = |file| {
                let name = name(file);
                let is_its_own = roadmap::is_tied(name, branch, None);
                (!is_its_own, main.topics.contains_key(name), name)
            };
            rank(a).cmp(&rank(b))
        });
        self.left_out += files.len().saturating_sub(FILES);
        files.truncate(FILES);
        files
    }
}

/// The topics of the working tree of a branch, as its files are now, that are
/// not as in main.
fn in_worktree(top: &Path, branch: &str, main: &Main, allowance: &mut Allowance) -> Files {
    let folder = Topics::of(top);
    let names = folder.names().unwrap_or_default();
    let mut files = Files::new();
    for name in allowance.first(names, |name| name, branch, main) {
        let Ok(text) = folder.text(&name) else {
            continue;
        };
        let in_main = main.topics.get(&name);
        let is_the_same = in_main.is_some_and(|topic| topic.text() == text);
        if !is_the_same && allowance.takes(text.len()) {
            files.insert(name, text);
        }
    }
    files
}

/// The topics that a branch changed since it left main, among those that it
/// works on and those that main does not have: in the folder of its worktree,
/// or in its last commit when it has none. With what they were then: of those
/// that had another length only when `is_whole`.
fn changed_on(
    branch: &LocalBranch,
    main: &Main,
    places: &Places<'_>,
    trees: &mut Trees<'_>,
    allowance: &mut Allowance,
    is_whole: bool,
) -> Result<(Files, Files), GitError> {
    let nothing = || Ok((Files::new(), Files::new()));
    let mut worktrees = places.worktrees.iter().enumerate();
    let worktree = worktrees.find(|(_, tree)| tree.branch.as_ref() == Some(&branch.name));
    let mut files = match worktree {
        // That is main itself.
        Some((0, _)) => return nothing(),
        Some((_, worktree)) => in_worktree(&worktree.path, &branch.name, main, allowance),
        // It has nothing that main does not.
        None if branch.apart.is_some_and(|(ahead, _)| ahead == 0) => return nothing(),
        None => trees.unlike_main(branch, main, allowance)?,
    };
    files.retain(|name, text| {
        let in_main = main.topics.get(name);
        in_main
            .is_none_or(|topic| topic.text() != text && is_tied(name, &branch.name, in_main, text))
    });
    // Asked last, and mostly not at all: git has to go through the history
    // for it.
    if files.is_empty() {
        return nothing();
    }
    // What is as it was then was not changed here: main went on since.
    let then = trees.when_it_left(&branch.commit, &files, is_whole)?;
    files.retain(|name, text| then.get(name) != Some(text));
    Ok((files, then))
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
    fn unlike_main(
        &mut self,
        branch: &LocalBranch,
        of_main: &Main,
        allowance: &mut Allowance,
    ) -> Result<Files, GitError> {
        let Some(tree) = self.of.get(&branch.commit).cloned() else {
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
        let unlike = unlike.into_iter().collect();
        let unlike = allowance.first(unlike, |(name, _)| name, &branch.name, of_main);
        // Their sizes are known before they are read.
        let unlike = unlike.into_iter().map(|(_, file)| file);
        let unlike = unlike.filter(|file| file.size <= MOST_BYTES);
        let unlike: Vec<TreeFile> = unlike
            .filter(|file| usize::try_from(file.size).is_ok_and(|size| allowance.takes(size)))
            .collect();
        self.read(&unlike)
    }

    /// What those of `files` were in the commit where a branch left main. One
    /// that had another length was another one, and is read only when that is
    /// wanted.
    fn when_it_left(
        &mut self,
        commit: &str,
        files: &Files,
        is_whole: bool,
    ) -> Result<Files, GitError> {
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
        then.retain(|name, file| {
            let now = files.get(name);
            now.is_some_and(|text| is_whole || text.len() as u64 == file.size)
        });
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
