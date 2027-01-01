//! The main branches of the same repositories on the paired computers (ADR
//! 0053): what was fetched of them, how far they are from the ones here, and
//! the ones here brought forward when that loses nothing.
//!
//! What was fetched is kept by git, under `refs/gypaete/<computer>/`. The
//! rest is only kept in memory. As all that runs git, it is called from a
//! thread of its own.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use gypaete_git::{Source, Worktree};
use gypaete_proto::{ErrorReply, MainBranch, OtherMain};

use crate::launcher::Report;
use crate::repositories::{Known, Repositories, failed, git_error, usable};

/// Where the main branch of a repository of another computer is kept.
pub(crate) fn reference(computer: &str, branch: &str) -> String {
    format!("refs/gypaete/{computer}/{branch}")
}

/// How far two commits are from each other.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Counted {
    here: String,
    there: String,
    ahead: u64,
    behind: u64,
}

/// Why a main branch could not be followed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Trouble {
    words: String,
    /// It could not be fetched, which says nothing once the other computer
    /// is gone.
    of_fetching: bool,
}

/// What is known of one repository on one other computer.
#[derive(Clone, Debug, Default)]
struct Seen {
    /// The commit of each of its branches that was fetched, by its name.
    heads: HashMap<String, String>,
    trouble: Option<Trouble>,
    counted: Option<Counted>,
}

/// What is known of the main branches of the paired computers: for each
/// computer, by the main working tree here.
#[derive(Debug, Default)]
pub(crate) struct Mains {
    computers: Mutex<BTreeMap<String, HashMap<PathBuf, Seen>>>,
}

impl Mains {
    fn computers(&self) -> MutexGuard<'_, BTreeMap<String, HashMap<PathBuf, Seen>>> {
        self.computers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes in which computers are paired: what was fetched of one that no
    /// longer is stays in git, and is not looked at.
    pub(crate) fn paired(&self, names: &[String]) {
        let mut computers = self.computers();
        computers.retain(|name, _| names.contains(name));
        for name in names {
            computers.entry(name.clone()).or_default();
        }
    }

    /// Whether something is said of the repositories of any computer that
    /// could be put right without any main branch moving.
    pub(crate) fn has_trouble(&self) -> bool {
        self.computers()
            .values()
            .flat_map(HashMap::values)
            .any(|seen| seen.trouble.is_some())
    }

    /// Changes what is known of a repository of a computer that is paired.
    /// Answers `None` for one that is not, any more.
    fn change<T>(
        &self,
        computer: &str,
        path: &Path,
        change: impl FnOnce(&mut Seen) -> T,
    ) -> Option<T> {
        let mut computers = self.computers();
        let of_it = computers.get_mut(computer)?;
        Some(change(of_it.entry(path.to_owned()).or_default()))
    }

    /// Notes what went wrong, or that nothing did. Answers whether that is
    /// other than before.
    fn note(&self, computer: &str, path: &Path, trouble: Option<Trouble>) -> bool {
        self.change(computer, path, |seen| {
            let changed = seen.trouble != trouble;
            seen.trouble = trouble;
            changed
        })
        .unwrap_or_default()
    }

    /// The main branch here has all of the one of that computer: nothing is
    /// in its way any more.
    pub(crate) fn settled(&self, computer: &str, path: &Path) {
        self.note(computer, path, None);
    }

    /// The computer is gone: that it could not be fetched from is no news.
    /// Answers whether anything is said otherwise.
    pub(crate) fn gone(&self, computer: &str) -> bool {
        let mut computers = self.computers();
        let mut changed = false;
        for seen in computers
            .get_mut(computer)
            .into_iter()
            .flat_map(HashMap::values_mut)
        {
            if seen
                .trouble
                .as_ref()
                .is_some_and(|trouble| trouble.of_fetching)
            {
                seen.trouble = None;
                changed = true;
            }
        }
        changed
    }
}

/// What came of following the main branch of another computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Followed {
    /// Something is to be said otherwise than before.
    pub(crate) news: bool,
    /// The main branch here was brought forward.
    pub(crate) forward: bool,
}

/// Whether this can be the name of a commit. It comes from another computer,
/// and is given to git.
fn is_commit(name: &str) -> bool {
    matches!(name.len(), 40 | 64) && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Which repository of another computer each of those here is (ADR 0052):
/// one that has a first commit in common with it. When several could be, as
/// a fork and its origin, each goes with the one of the same name, and what
/// is left with the first that is left.
pub(crate) fn same<'a>(
    here: &'a [Known],
    there: &'a [MainBranch],
) -> Vec<(&'a Known, &'a MainBranch)> {
    let shares = |one: &Known, other: &MainBranch| {
        one.first_commits
            .iter()
            .any(|commit| other.first_commits.contains(commit))
    };
    let mut same: Vec<(&Known, &MainBranch)> = Vec::new();
    for by_name in [true, false] {
        for other in there {
            if same.iter().any(|(_, taken)| *taken == other) {
                continue;
            }
            let found = here.iter().find(|mine| {
                shares(mine, other)
                    && (!by_name || mine.name == other.repository)
                    && !same.iter().any(|(taken, _)| taken.path == mine.path)
            });
            if let Some(mine) = found {
                same.push((mine, other));
            }
        }
    }
    same
}

impl Repositories {
    /// Where the main branch of every repository is.
    pub(crate) fn main_branches(&self) -> Result<Vec<MainBranch>, ErrorReply> {
        // With the first commits of those that were not asked for them yet.
        let known = self.list()?;
        Ok(known
            .into_iter()
            .map(|known| {
                let main = self
                    .git
                    .worktrees(Path::new(&known.path))
                    .ok()
                    .and_then(|listed| listed.into_iter().next())
                    .filter(|main| !main.bare);
                let (branch, head) = main
                    .map(|main| (main.branch.unwrap_or_default(), main.head))
                    .unwrap_or_default();
                MainBranch {
                    repository: known.name,
                    path: known.path,
                    branch,
                    head,
                    first_commits: known.first_commits,
                }
            })
            .collect())
    }

    /// Takes up what an earlier daemon fetched from a computer.
    pub(crate) fn recall_mains(&self, computer: &str) {
        let Ok(repositories) = self.load() else {
            return;
        };
        let under = reference(computer, "");
        for known in repositories {
            let found = self.git.references(&known.path, &under).unwrap_or_default();
            let heads: HashMap<String, String> = found
                .into_iter()
                .filter_map(|(name, commit)| Some((name.strip_prefix(&under)?.to_owned(), commit)))
                .collect();
            self.mains
                .change(computer, &known.path, |seen| seen.heads = heads);
        }
    }

    /// How far the main branch of a repository is from the ones of the
    /// paired computers, for those that have something it lacks.
    pub(crate) fn other_mains(&self, known: &Known, main: &Worktree) -> Vec<OtherMain> {
        let Some(branch) = &main.branch else {
            return Vec::new();
        };
        let seen: Vec<(String, Seen)> = self
            .mains
            .computers()
            .iter()
            .filter_map(|(name, of_it)| Some((name.clone(), of_it.get(&known.path)?.clone())))
            .collect();
        seen.into_iter()
            .filter_map(|(computer, seen)| {
                let trouble = seen
                    .trouble
                    .as_ref()
                    .map(|trouble| trouble.words.clone())
                    .unwrap_or_default();
                let there = seen.heads.get(branch);
                let (ahead, behind) = there
                    .and_then(|there| self.counted(known, &computer, main, there))
                    .unwrap_or_default();
                (behind > 0 || !trouble.is_empty()).then_some(OtherMain {
                    computer,
                    ahead,
                    behind,
                    trouble,
                })
            })
            .collect()
    }

    /// How many commits the main branch here has that `there` lacks, and the
    /// other way. Counted once for the two.
    fn counted(
        &self,
        known: &Known,
        computer: &str,
        main: &Worktree,
        there: &str,
    ) -> Option<(u64, u64)> {
        if main.head == there {
            return Some((0, 0));
        }
        let kept = self.mains.change(computer, &known.path, |seen| {
            seen.counted
                .clone()
                .filter(|counted| counted.here == main.head && counted.there == there)
        });
        if let Some(Some(counted)) = kept {
            return Some((counted.ahead, counted.behind));
        }
        let missing = |base: &str, of: &str| self.git.commits_missing_from(&known.path, base, of);
        let count = || Ok((missing(there, &main.head)?, missing(&main.head, there)?));
        let (ahead, behind) = count()
            .inspect_err(|error: &gypaete_git::GitError| {
                log::warn!(
                    "cannot compare {} with the one of {computer}: {}",
                    known.name,
                    Report(error)
                );
            })
            .ok()?;
        self.mains.change(computer, &known.path, |seen| {
            seen.counted = Some(Counted {
                here: main.head.clone(),
                there: there.to_owned(),
                ahead,
                behind,
            });
        });
        Some((ahead, behind))
    }

    /// Fetches the main branch another computer has of a repository, when it
    /// is not here yet, and brings the one here forward to it when that
    /// loses nothing. Only when both have the same branch checked out.
    pub(crate) fn follow_main(
        &self,
        known: &Known,
        computer: &str,
        theirs: &MainBranch,
        from: &Source,
    ) -> Followed {
        let before = self.said_of(known, computer);
        let (forward, trouble) = match self.try_to_follow(known, computer, theirs, from) {
            Ok(forward) => (forward, None),
            Err(trouble) => {
                log::info!(
                    "{} of {computer} is not followed: {}",
                    known.name,
                    trouble.words
                );
                (false, Some(trouble))
            }
        };
        let noted = self.mains.note(computer, &known.path, trouble);
        Followed {
            news: noted || self.said_of(known, computer) != before,
            forward,
        }
    }

    /// What is said of the repository of a computer.
    fn said_of(&self, known: &Known, computer: &str) -> Option<OtherMain> {
        let listed = self.listed(&known.path).ok()?;
        self.other_mains(known, &listed[0])
            .into_iter()
            .find(|main| main.computer == computer)
    }

    fn try_to_follow(
        &self,
        known: &Known,
        computer: &str,
        theirs: &MainBranch,
        from: &Source,
    ) -> Result<bool, Trouble> {
        let trouble = |of_fetching: bool| {
            move |error: ErrorReply| Trouble {
                words: error.message,
                of_fetching,
            }
        };
        let listed = self.listed(&known.path).map_err(trouble(false))?;
        let main = usable(&listed[0]).map_err(trouble(false))?;
        let branch = &theirs.branch;
        if branch.is_empty() || main.branch.as_ref() != Some(branch) || !is_commit(&theirs.head) {
            return Ok(false);
        }
        let fetched = self
            .mains
            .change(computer, &known.path, |seen| {
                seen.heads.get(branch).cloned()
            })
            .flatten();
        let there = match fetched {
            Some(head) if head == theirs.head => head,
            _ => {
                let into = reference(computer, branch);
                let head = self
                    .fetch_main(known, main, theirs, from, &into)
                    .map_err(trouble(true))?;
                self.mains.change(computer, &known.path, |seen| {
                    seen.heads.insert(branch.clone(), head.clone());
                });
                head
            }
        };
        match self.counted(known, computer, main, &there) {
            // It parted, and is joined on request.
            Some((ahead, behind)) if ahead > 0 && behind > 0 => Ok(false),
            Some((_, behind)) if behind > 0 => {
                self.go_forward(known, main, &there)
                    .map_err(trouble(false))?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Has `into` name what the other computer has. Answers with the commit.
    fn fetch_main(
        &self,
        known: &Known,
        main: &Worktree,
        theirs: &MainBranch,
        from: &Source,
        into: &str,
    ) -> Result<String, ErrorReply> {
        // It has what is here, or what was here: there is nothing to fetch.
        let has_it = main.head == theirs.head
            || self
                .git
                .commits_missing_from(&known.path, &main.head, &theirs.head)
                .is_ok_and(|missing| missing == 0);
        if has_it {
            self.git
                .set_reference(&known.path, into, &theirs.head)
                .map_err(git_error)?;
            return Ok(theirs.head.clone());
        }
        self.git
            .fetch_from(&known.path, from, &theirs.branch, into)
            .map_err(git_error)
    }

    /// Brings the main working tree, as it was listed, forward to a commit.
    pub(crate) fn go_forward(
        &self,
        known: &Known,
        main: &Worktree,
        commit: &str,
    ) -> Result<(), ErrorReply> {
        let _changing = self.changing();
        // Another change may have come first, and another branch.
        let now = self.listed(&known.path)?;
        let now = usable(&now[0])?;
        if now.branch != main.branch || now.head != main.head {
            return Err(failed(format!(
                "{} moved on meanwhile",
                main.branch.as_deref().unwrap_or(&known.name)
            )));
        }
        self.git
            .fast_forward(&main.path, commit)
            .map_err(git_error)?;
        log::info!("{} was brought forward to {commit}", known.name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(name: &str, first: &[&str]) -> Known {
        Known {
            name: name.to_owned(),
            path: PathBuf::from("/code").join(name),
            order: Vec::new(),
            review: true,
            pull_requests: false,
            leaks: true,
            first_commits: first.iter().map(|&commit| commit.to_owned()).collect(),
        }
    }

    fn there(name: &str, first: &[&str]) -> MainBranch {
        MainBranch {
            repository: name.to_owned(),
            first_commits: first.iter().map(|&commit| commit.to_owned()).collect(),
            ..MainBranch::default()
        }
    }

    #[test]
    fn a_repository_goes_with_the_one_that_has_its_first_commit() {
        let here = [
            known("app", &["a1"]),
            known("fork", &["a1"]),
            known("site", &["b2"]),
            known("new", &[]),
        ];
        let others = [
            there("empty", &[]),
            there("other", &["a1"]),
            there("app", &["a1"]),
            there("www", &["c3", "b2"]),
            there("third", &["a1"]),
        ];
        let mut found: Vec<(&str, &str)> = same(&here, &others)
            .into_iter()
            .map(|(mine, other)| (mine.name.as_str(), other.repository.as_str()))
            .collect();
        found.sort_unstable();
        assert_eq!(found, [("app", "app"), ("fork", "other"), ("site", "www")]);
    }

    #[test]
    fn only_the_name_of_a_commit_is_given_to_git() {
        assert!(is_commit(&"a1".repeat(20)));
        assert!(is_commit(&"0F".repeat(32)));
        for name in ["", "main", "--all", &"g1".repeat(20), &"a1".repeat(19)] {
            assert!(!is_commit(name), "{name:?}");
        }
    }

    #[test]
    fn what_a_computer_that_is_gone_could_not_give_is_no_trouble() {
        let mains = Mains::default();
        let (app, site) = (Path::new("/code/app"), Path::new("/code/site"));
        let trouble = |of_fetching| {
            Some(Trouble {
                words: "no".to_owned(),
                of_fetching,
            })
        };
        assert!(!mains.note("desk", app, trouble(true)), "it is not paired");
        mains.paired(&["desk".to_owned()]);
        assert!(mains.note("desk", app, trouble(true)));
        assert!(!mains.note("desk", app, trouble(true)), "nothing new");
        assert!(mains.gone("desk"));
        assert!(!mains.has_trouble());
        assert!(mains.note("desk", site, trouble(false)));
        assert!(!mains.gone("desk"), "its files are still in the way");
        assert!(mains.has_trouble());
        mains.paired(&[]);
        assert!(!mains.has_trouble());
    }
}
