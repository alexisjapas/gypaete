//! Putting worktrees together, for them to be tested as one and merged at
//! once (ADR 0044): what it takes of git and of the disk.
//!
//! Which step a merge is at, and what comes next, is for the thread that owns
//! the state of the daemon (`registry::together`). As all that runs git, what
//! is here is called from a thread of its own.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gypaete_git::{Against, Checkout, Combined, Git, GitError, MergeCommit, Worktree};
use gypaete_proto::local::MERGING_FOLDER;
use gypaete_proto::{
    Candidate, Combination, CombinedMember, Comparison, Conflict, ErrorReply, Looked, SessionId,
    TogetherMember,
};

use crate::files;
use crate::mains::reference;
use crate::repositories::{
    Closing, How, Known, Removal, Repositories, Running, called, failed, git_error, usable,
};
use crate::together::{Agreed, Carry, Member, Merge, Step};

/// Where the script that runs the tests of a repository is, from its main
/// working tree.
pub(crate) const CHECK_SCRIPT: &str = ".gypaete/check";

/// How many answers of git are kept. Far more than a few worktrees need, and
/// little enough to be forgotten all at once.
const KEPT_ANSWERS: usize = 1000;

/// What came of putting two commits together, by their names: the commit that
/// a trial makes of them, or the files that conflict. It never changes.
pub(crate) type Answers = HashMap<(String, String), Result<String, Vec<String>>>;

/// What became of bringing the main working tree forward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It has what was tested.
    Merged,
    /// Nothing is in the way, and it was only asked whether something is.
    CanBe,
    /// It has commits that what was tested does not.
    MainMoved,
    /// Not as things are. It can be asked again, once the user did something
    /// about it.
    Refused(String),
    /// What was tested is not what would be merged.
    NotTested(String),
    /// It cannot be any more.
    Over(String),
}

/// What an agent that repaired says is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Repaired {
    pub(crate) head: String,
    /// How many commits it made, since the worktrees were put together.
    pub(crate) commits: u64,
}

/// What two commits make together, as a commit nobody has, or the files that
/// conflict: what `answers` keeps, or else what git says, which is kept.
pub(crate) fn try_pair(
    git: &dyn Git,
    answers: &Mutex<Answers>,
    directory: &Path,
    onto: &str,
    merged: &str,
) -> Result<Result<String, Vec<String>>, GitError> {
    let kept = || answers.lock().unwrap_or_else(PoisonError::into_inner);
    let pair = (onto.to_owned(), merged.to_owned());
    if let Some(answer) = kept().get(&pair) {
        return Ok(answer.clone());
    }
    let answer = match git.combine(directory, onto, merged)? {
        Combined::Conflict { files } => Err(files),
        Combined::Clean { tree } => Ok(git.commit_merge(
            directory,
            MergeCommit {
                tree: &tree,
                onto,
                merged,
                message: "Trial",
                trial: true,
            },
        )?),
    };
    let mut answers = kept();
    if answers.len() >= KEPT_ANSWERS {
        answers.clear();
    }
    answers.insert(pair, answer.clone());
    Ok(answer)
}

/// Above so many that go with the main branch, the largest set is not looked
/// for: each is taken, in the order of the list, that goes with those before
/// it. Up to there, the sets that are gone through are at most 2^16, which
/// takes no time beside one run of git.
const LARGEST_AMONG: usize = 16;

/// What [`try_pair`] answers: the commit two make, or the files that
/// conflict.
type Trial = Result<String, Vec<String>>;

/// Which of these commits are merged at once onto `base`: the most of them,
/// and of sets as large, the one whose first ones come first in the list.
/// They are merged in the order of the list. Each that is left out says what
/// it conflicts with: the main branch, one that goes, or all of them
/// together.
///
/// Each one is tried on `base`, then each pair, the second on what the first
/// makes with `base`: for ten, 10 + 45 trials, which `tried` keeps. The
/// largest set where no two conflict is then merged one after the other,
/// which costs one trial more for each beyond the second: the first two are
/// already known. One that conflicts all the same, as three can where no two
/// do, gives way to the next, but not to more than one for each candidate.
pub(crate) fn largest_set<E>(
    base: &str,
    candidates: &[&Candidate],
    mut tried: impl FnMut(&str, &str) -> Result<Trial, E>,
) -> Result<Vec<CombinedMember>, E> {
    let alone = (candidates.iter())
        .map(|candidate| tried(base, &candidate.head))
        .collect::<Result<Vec<Trial>, E>>()?;
    let fine: Vec<usize> = (0..candidates.len())
        .filter(|&at| alone[at].is_ok())
        .collect();
    let mut chosen = None;
    if fine.len() <= LARGEST_AMONG {
        // Which of them conflict two by two, as bits of their places in `fine`.
        let mut apart = vec![0_u32; fine.len()];
        for first in 0..fine.len() {
            for second in first + 1..fine.len() {
                let onto = made(base, &alone, fine[first]);
                if tried(onto, &candidates[fine[second]].head)?.is_err() {
                    apart[first] |= 1 << second;
                    apart[second] |= 1 << first;
                }
            }
        }
        let mut failed = 0;
        'sizes: for size in (1..=fine.len()).rev() {
            for set in combinations(fine.len(), size) {
                let bits = set.iter().fold(0_u32, |bits, &at| bits | 1 << at);
                if set.iter().any(|&at| apart[at] & bits != 0) {
                    continue;
                }
                let members: Vec<usize> = set.iter().map(|&at| fine[at]).collect();
                if chained(base, candidates, &members, &mut tried)?.is_some() {
                    chosen = Some(members);
                    break 'sizes;
                }
                failed += 1;
                if failed > fine.len() {
                    break 'sizes;
                }
            }
        }
    }
    let chosen = match chosen {
        Some(chosen) => chosen,
        None => {
            let mut together = base.to_owned();
            let mut chosen = Vec::new();
            for &at in &fine {
                if let Ok(commit) = tried(&together, &candidates[at].head)? {
                    together = commit;
                    chosen.push(at);
                }
            }
            chosen
        }
    };
    let together = chained(base, candidates, &chosen, &mut tried)?;
    let mut members = Vec::with_capacity(candidates.len());
    for (at, candidate) in candidates.iter().enumerate() {
        let conflict = if chosen.contains(&at) {
            None
        } else if let Err(files) = &alone[at] {
            Some(Conflict {
                with: Vec::new(),
                files: files.clone(),
            })
        } else {
            let mut with_one = None;
            for &other in &chosen {
                let (first, second) = (at.min(other), at.max(other));
                let onto = made(base, &alone, first);
                if let Err(files) = tried(onto, &candidates[second].head)? {
                    with_one = Some(Conflict {
                        with: vec![candidates[other].name.clone()],
                        files,
                    });
                    break;
                }
            }
            let files = match (&with_one, &together) {
                (None, Some(together)) => tried(together, &candidate.head)?.err(),
                _ => None,
            };
            Some(with_one.unwrap_or_else(|| {
                Conflict {
                    with: (chosen.iter())
                        .map(|&other| candidates[other].name.clone())
                        .collect(),
                    files: files.unwrap_or_default(),
                }
            }))
        };
        members.push(CombinedMember {
            name: candidate.name.clone(),
            conflict,
        });
    }
    Ok(members)
}

/// What the candidate at `at` makes with `base`, which goes.
fn made<'a>(base: &'a str, alone: &'a [Trial], at: usize) -> &'a str {
    alone[at].as_deref().unwrap_or(base)
}

/// What these candidates make, merged one after the other onto `base`, or
/// nothing if one of them conflicts.
fn chained<E>(
    base: &str,
    candidates: &[&Candidate],
    members: &[usize],
    tried: &mut impl FnMut(&str, &str) -> Result<Trial, E>,
) -> Result<Option<String>, E> {
    let mut together = base.to_owned();
    for &at in members {
        match tried(&together, &candidates[at].head)? {
            Ok(commit) => together = commit,
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(together))
}

/// The sets of `size` numbers below `count`, each in increasing order, the
/// sets in the order of a dictionary: those with the smallest numbers first.
fn combinations(count: usize, size: usize) -> impl Iterator<Item = Vec<usize>> {
    let mut next = (size <= count).then(|| (0..size).collect::<Vec<usize>>());
    std::iter::from_fn(move || {
        let current = next.take()?;
        let mut moved = current.clone();
        // The last place that can still go further.
        let last = (0..size)
            .rev()
            .find(|&place| moved[place] < count - size + place);
        if let Some(place) = last {
            moved[place] += 1;
            for after in place + 1..size {
                moved[after] = moved[after - 1] + 1;
            }
            next = Some(moved);
        }
        Some(current)
    })
}

impl Repositories {
    /// Where the worktrees of a repository are put together.
    pub(crate) fn merging_folder(&self, repository: &str) -> PathBuf {
        self.together_dir().join(repository).join(MERGING_FOLDER)
    }

    /// Which of these worktrees can be merged at once: the most of them, in
    /// the order of the list (see [`largest_set`]). One that is not there, or
    /// not at that commit, is not told of.
    pub(crate) fn try_together(
        &self,
        repository: &str,
        candidates: &[Candidate],
    ) -> Result<Combination, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let mut combination = Combination {
            base: main.branch.clone().unwrap_or_default(),
            has_check: has_check(&self.file_of(&known.name, &known.path, CHECK_SCRIPT)).is_ok(),
            members: Vec::new(),
        };
        if main.head.is_empty() {
            return Ok(combination);
        }
        let there: Vec<&Candidate> = candidates
            .iter()
            .filter(|candidate| {
                let worktree = called(&listed, &known.name, &candidate.name);
                !candidate.name.is_empty()
                    && worktree.is_ok_and(|worktree| worktree.head == candidate.head)
            })
            .collect();
        combination.members = match self.chain_of_trials(&main.path, &main.head, &there) {
            Ok(members) => members,
            // A trial that git forgot since: they are made again.
            Err(_) => {
                self.answers().clear();
                self.chain_of_trials(&main.path, &main.head, &there)
                    .map_err(git_error)?
            }
        };
        Ok(combination)
    }

    fn chain_of_trials(
        &self,
        directory: &Path,
        base: &str,
        candidates: &[&Candidate],
    ) -> Result<Vec<CombinedMember>, GitError> {
        largest_set(base, candidates, |onto, merged| {
            self.tried(directory, onto, merged)
        })
    }

    /// What two commits make together, as a commit nobody has, or the files
    /// that conflict.
    pub(crate) fn tried(
        &self,
        directory: &Path,
        onto: &str,
        merged: &str,
    ) -> Result<Result<String, Vec<String>>, GitError> {
        try_pair(&*self.git, self.kept_answers(), directory, onto, merged)
    }

    /// Puts worktrees together in the folder apart, as the user agreed to
    /// them. When it is refused nothing was done.
    pub(crate) fn put_together(
        &self,
        repository: &str,
        candidates: &[Candidate],
        close: Vec<SessionId>,
        delete_branches: bool,
    ) -> Result<Merge, ErrorReply> {
        let _changing = self.changing();
        let known = self.resolve(repository, None)?;
        by_pull_request(&known)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        has_check(&self.file_of(&known.name, &known.path, CHECK_SCRIPT))?;
        let Some(branch) = &main.branch else {
            return Err(failed(format!(
                "{} is on no branch: there is none to merge into",
                main.path.display()
            )));
        };
        if candidates.is_empty() {
            return Err(failed("no worktree is given to merge"));
        }
        let marks = self.marks()?;
        let mut members = Vec::new();
        for candidate in candidates {
            let worktree = called(&listed, &known.name, &candidate.name)?;
            let ready = self
                .readiness(&known.name, main, worktree, &marks)
                .filter(|readiness| worktree.head == candidate.head && !readiness.is_merged());
            let (Some(ready), Some(branch)) = (ready, &worktree.branch) else {
                return Err(failed(format!(
                    "{} is not ready any more: it changed, or was merged",
                    candidate.name
                )));
            };
            members.push(Member {
                about: TogetherMember {
                    name: candidate.name.clone(),
                    branch: branch.clone(),
                    summary: ready.summary,
                    commits: ready.ahead,
                },
                head: worktree.head.clone(),
                computer: String::new(),
            });
        }
        self.set_apart(&known, main, branch, members, close, delete_branches)
    }

    /// Puts commits together in the folder apart, onto what the main working
    /// tree has. Whoever calls holds [`Self::changing`].
    fn set_apart(
        &self,
        known: &Known,
        main: &Worktree,
        branch: &str,
        members: Vec<Member>,
        close: Vec<SessionId>,
        delete_branches: bool,
    ) -> Result<Merge, ErrorReply> {
        let folder = self.merging_folder(&known.name);
        if folder.exists() {
            return Err(failed(format!(
                "{} is there already, and Gypaete does not know of it any more: `git worktree \
                 remove --force` removes it",
                folder.display()
            )));
        }

        let combined = self.chain(known, &main.head, &members)?;
        self.git
            .in_the_way(&main.path, &combined)
            .map_err(git_error)?;
        if let Some(parent) = folder.parent() {
            files::create_dir(parent)?;
        }
        self.git
            .add_worktree(&known.path, &folder, Checkout::Detached(&combined))
            .map_err(git_error)?;
        Ok(Merge {
            repository: known.name.clone(),
            root: known.path.clone(),
            folder,
            branch: branch.to_owned(),
            base: main.head.clone(),
            members,
            tested: combined.clone(),
            combined,
            repairs: 0,
            close,
            delete_branches,
            step: Step::Testing,
            tests: None,
            agent: None,
            was_built_again: false,
            by_auto: false,
            ask: String::new(),
            failure: String::new(),
            carry: Carry::default(),
            review: None,
            asked_from: None,
            leaks: Vec::new(),
            more_leaks: 0,
            looked: Looked::Unknown,
            trouble: String::new(),
        })
    }

    /// Merges commits one after the other, each with a commit of the user, on
    /// no branch.
    fn chain(&self, known: &Known, base: &str, members: &[Member]) -> Result<String, ErrorReply> {
        let mut together = base.to_owned();
        for member in members {
            let missing = |commit: &str, from: &str| {
                self.git
                    .commits_missing_from(&known.path, from, commit)
                    .map_err(git_error)
            };
            // It came with another one, whose branch has it.
            if missing(&member.head, &together)? == 0 {
                continue;
            }
            let name = &member.about.name;
            let combined = self.git.combine(&known.path, &together, &member.head);
            let tree = match combined.map_err(git_error)? {
                Combined::Clean { tree } => tree,
                Combined::Conflict { files } => {
                    return Err(failed(format!(
                        "{name} does not go with the others: it conflicts in {}",
                        files.join(", ")
                    )));
                }
            };
            let message = member.message();
            together = self
                .git
                .commit_merge(
                    &known.path,
                    MergeCommit {
                        tree: &tree,
                        onto: &together,
                        merged: &member.head,
                        message: &message,
                        trial: false,
                    },
                )
                .map_err(git_error)?;
        }
        Ok(together)
    }

    /// Puts the same together again, on what the main working tree has now. A
    /// repair is kept: it is merged as it is, with all it was made on.
    pub(crate) fn put_together_again(&self, merge: &Merge) -> Result<Merge, ErrorReply> {
        let _changing = self.changing();
        let known = self.resolve(&merge.repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        self.folder_of(merge, &listed)?;
        let combined = if merge.repairs == 0 {
            self.chain(&known, &main.head, &merge.members)?
        } else {
            let combined = self.git.combine(&known.path, &main.head, &merge.tested);
            let Combined::Clean { tree } = combined.map_err(git_error)? else {
                return Err(failed(format!(
                    "what {} has now conflicts with it",
                    merge.branch
                )));
            };
            let names: Vec<String> = merge
                .members
                .iter()
                .map(|member| format!("'{}'", member.about.branch))
                .collect();
            let message = format!("Merge branches {}", names.join(", "));
            self.git
                .commit_merge(
                    &known.path,
                    MergeCommit {
                        tree: &tree,
                        onto: &main.head,
                        merged: &merge.tested,
                        message: &message,
                        trial: false,
                    },
                )
                .map_err(git_error)?
        };
        self.git
            .in_the_way(&main.path, &combined)
            .map_err(git_error)?;
        self.git
            .move_to(&merge.folder, &combined)
            .map_err(git_error)?;
        Ok(Merge {
            base: main.head.clone(),
            tested: combined.clone(),
            combined,
            repairs: 0,
            ..merge.clone()
        })
    }

    /// Brings the main working tree forward to what was tested, if that is
    /// still what the folder apart holds. With `only_look`, nothing is done
    /// but to tell whether it could be.
    pub(crate) fn bring_forward(&self, merge: &Merge, only_look: bool) -> Outcome {
        let _changing = self.changing();
        self.try_to_bring_forward(merge, only_look)
            .unwrap_or_else(|error| Outcome::Refused(error.message))
    }

    fn try_to_bring_forward(&self, merge: &Merge, only_look: bool) -> Result<Outcome, ErrorReply> {
        let known = self.resolve(&merge.repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        // Before anything else: it was done, and not told.
        if main.head == merge.tested {
            return Ok(Outcome::Merged);
        }
        if main.branch.as_ref() != Some(&merge.branch) {
            return Ok(Outcome::Over(format!(
                "{} has {} checked out now, and not {}",
                main.path.display(),
                main.branch.as_deref().unwrap_or("no branch"),
                merge.branch
            )));
        }
        let folder = match self.folder_of(merge, &listed) {
            Ok(folder) => folder,
            Err(error) => return Ok(Outcome::Over(error.message)),
        };
        if folder.head != merge.tested {
            return Ok(Outcome::NotTested(
                "the folder where they were tested has another commit now than the one that was"
                    .to_owned(),
            ));
        }
        let changes = self
            .git
            .changes(
                &merge.folder,
                &merge.tested,
                Against::WorkingTree,
                usize::MAX,
            )
            .map_err(git_error)?;
        let changed: Vec<String> = changes
            .files
            .iter()
            .filter(|file| !file.untracked)
            .map(|file| file.path.to_string_lossy().into_owned())
            .collect();
        if !changed.is_empty() {
            let more = changed.len().saturating_sub(3);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let named = changed[..changed.len().min(3)].join(", ");
            return Ok(Outcome::NotTested(format!(
                "the tests changed files that git keeps, {named}{more}: what was tested is not \
                 what would be merged"
            )));
        }
        if only_look {
            return Ok(Outcome::CanBe);
        }
        if main.head != merge.base {
            return Ok(Outcome::MainMoved);
        }
        match self.git.fast_forward(&main.path, &merge.tested) {
            Ok(()) => Ok(Outcome::Merged),
            // Two things moved it at the same instant, and one of them won.
            Err(_) if self.listed(&known.path)?[0].head != merge.base => Ok(Outcome::MainMoved),
            Err(error) => Ok(Outcome::Refused(git_error(error).message)),
        }
    }

    /// Notes, for each worktree that was merged, whether it would have gone
    /// without the user (ADR 0058). Returns the names of those. `asked` is
    /// those whose agent asked something that was not answered when the user
    /// agreed, or since.
    pub(crate) fn note_merged_together(&self, merge: &Merge, asked: &[String]) -> Vec<String> {
        let known = self.resolve(&merge.repository, None);
        let Ok(listed) = known.and_then(|known| self.listed(&known.path)) else {
            return Vec::new();
        };
        let mut would_go = Vec::new();
        for member in &merge.members {
            let name = &member.about.name;
            // One that is gone was noted before the daemon was restarted.
            let Ok(worktree) = called(&listed, &merge.repository, name) else {
                continue;
            };
            let how = How {
                checked: true,
                asked: asked.contains(name),
            };
            if self.note_merged(&merge.repository, worktree, &merge.base, &member.head, how) {
                would_go.push(name.clone());
            }
        }
        would_go
    }

    /// Removes the worktrees that were merged, then the folder apart. Returns
    /// a sentence for each that is still there.
    ///
    /// `running` and `end` are those of [`Repositories::remove_worktree`].
    pub(crate) fn remove_merged(
        &self,
        merge: &Merge,
        running: impl Fn() -> Option<Running>,
        end: impl Fn(Vec<SessionId>) -> Option<()>,
    ) -> Vec<String> {
        let mut left = Vec::new();
        // The main branch of another computer is no worktree to remove.
        let worktrees = merge
            .members
            .iter()
            .filter(|member| member.computer.is_empty());
        for member in worktrees {
            let name = &member.about.name;
            match self.head_of(&merge.repository, name) {
                // The user removed it meanwhile.
                Ok(None) => continue,
                Ok(Some(head)) if head != member.head => {
                    left.push(format!(
                        "{name} stays: it got commits meanwhile, which are not merged"
                    ));
                    continue;
                }
                Ok(Some(_)) => {}
                Err(error) => {
                    left.push(format!("{name} stays: {}", error.message));
                    continue;
                }
            }
            let removal = Removal {
                repository: &merge.repository,
                name,
                merge: None,
                asked: false,
                was_merged: true,
                finished_at: None,
                force: false,
                close: Closing::These(&merge.close),
                delete_branch: merge.delete_branches,
            };
            if let Err(error) = self.remove_worktree(removal, &running, &end) {
                left.push(format!("{name}: {}", error.message));
            }
        }
        if let Err(error) = self.remove_folder(merge, running, end) {
            left.push(format!(
                "the folder where they were put together stays: {}",
                error.message
            ));
        }
        left
    }

    /// Removes the folder apart with all that runs there.
    pub(crate) fn remove_folder(
        &self,
        merge: &Merge,
        running: impl FnOnce() -> Option<Running>,
        end: impl FnOnce(Vec<SessionId>) -> Option<()>,
    ) -> Result<(), ErrorReply> {
        let repository = &merge.repository;
        if self.head_of(repository, MERGING_FOLDER)?.is_none() {
            return Ok(());
        }
        let removal = Removal {
            repository,
            name: MERGING_FOLDER,
            merge: None,
            asked: false,
            was_merged: false,
            finished_at: None,
            force: true,
            close: Closing::All,
            delete_branch: false,
        };
        self.remove_worktree(removal, running, end)
    }

    /// Takes in that the agent which repairs is done, from the folder apart:
    /// all of it has to be committed, on top of what was put together.
    pub(crate) fn repaired(&self, merge: &Merge) -> Result<(Repaired, Comparison), ErrorReply> {
        let _changing = self.changing();
        let known = self.resolve(&merge.repository, None)?;
        let listed = self.listed(&known.path)?;
        let head = self.folder_of(merge, &listed)?.head.clone();
        if self.git.has_changes(&merge.folder).map_err(git_error)? {
            return Err(failed(
                "this folder holds changes that are not committed, or files that git does not \
                 track: commit what is part of the repair, have git ignore the rest or delete \
                 it, and try again",
            ));
        }
        let missing = |commit: &str, from: &str| {
            self.git
                .commits_missing_from(&known.path, from, commit)
                .map_err(git_error)
        };
        if missing(&merge.combined, &head)? > 0 {
            return Err(failed(format!(
                "this folder has not all that was put together here any more: go back to a commit \
                 that has {}, and put the repair on top of it",
                merge.combined
            )));
        }
        let commits = missing(&head, &merge.combined)?;
        let comparison = Comparison {
            branch: String::new(),
            base: merge.branch.clone(),
            ahead: commits,
            ..Comparison::default()
        };
        Ok((Repaired { head, commits }, comparison))
    }

    fn folder_of<'a>(
        &self,
        merge: &Merge,
        listed: &'a [Worktree],
    ) -> Result<&'a Worktree, ErrorReply> {
        listed
            .iter()
            .find(|worktree| worktree.path == merge.folder && !worktree.prunable)
            .ok_or_else(|| {
                failed(format!(
                    "the folder where they were put together, {}, is gone",
                    merge.folder.display()
                ))
            })
    }

    /// The commit a worktree has. `None` when there is no such worktree.
    fn head_of(&self, repository: &str, name: &str) -> Result<Option<String>, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        Ok(called(&listed, &known.name, name)
            .ok()
            .map(|worktree| worktree.head.clone()))
    }
}

/// What joining the main branch of another computer comes to (ADR 0053).
#[derive(Debug)]
pub(crate) enum Joining {
    /// The one here has all of it.
    Nothing,
    /// The one here had nothing it lacks, and was brought forward to it.
    Forward,
    /// Both are merged, and nothing says how the repository is tested.
    Untested,
    /// Both are put together apart, to be tested first.
    Apart(Box<Merge>),
    /// They conflict in these files: an agent is to resolve it.
    Conflict {
        /// The name of the repository, and its main branch.
        repository: String,
        branch: String,
        reference: String,
        files: Vec<String>,
    },
}

impl Repositories {
    /// Merges the main branch of a paired computer, as it was last fetched,
    /// into the one here.
    pub(crate) fn join(&self, repository: &str, computer: &str) -> Result<Joining, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let Some(branch) = &main.branch else {
            return Err(failed(format!(
                "{} is on no branch: there is none to merge into",
                main.path.display()
            )));
        };
        let reference = reference(computer, branch);
        let there = self
            .git
            .references(&known.path, &reference)
            .map_err(git_error)?;
        let Some((_, there)) = there.into_iter().find(|(name, _)| *name == reference) else {
            return Err(failed(format!(
                "nothing was fetched yet of {branch} of {computer}"
            )));
        };
        let missing = |commit: &str, from: &str| {
            self.git
                .commits_missing_from(&known.path, from, commit)
                .map_err(git_error)
        };
        let commits = missing(&there, &main.head)?;
        if commits == 0 {
            return Ok(Joining::Nothing);
        }
        if missing(&main.head, &there)? == 0 {
            self.go_forward(&known, main, &there)?;
            self.mains.settled(computer, &known.path);
            return Ok(Joining::Forward);
        }
        let combined = self
            .git
            .combine(&known.path, &main.head, &there)
            .map_err(git_error)?;
        if let Combined::Conflict { files } = combined {
            let agents = join_branch(computer);
            if listed
                .iter()
                .any(|worktree| worktree.branch.as_ref() == Some(&agents))
            {
                return Err(failed(format!(
                    "they conflict, and the worktree {agents} is there to resolve it already"
                )));
            }
            return Ok(Joining::Conflict {
                repository: known.name,
                branch: branch.clone(),
                reference,
                files,
            });
        }
        let member = Member {
            about: TogetherMember {
                name: format!("{branch} of {computer}"),
                branch: branch.clone(),
                summary: format!("what was merged on {computer}"),
                commits,
            },
            head: there,
            computer: computer.to_owned(),
        };
        // A script that is there and cannot be run is said, not left out.
        let script = self.file_of(&known.name, &known.path, CHECK_SCRIPT);
        if script.exists() {
            has_check(&script)?;
            let _changing = self.changing();
            return self
                .set_apart(&known, main, branch, vec![member], Vec::new(), false)
                .map(|merge| Joining::Apart(Box::new(merge)));
        }
        let joined = self.chain(&known, &main.head, &[member])?;
        self.go_forward(&known, main, &joined)?;
        Ok(Joining::Untested)
    }
}

/// The branch, and the worktree, where an agent joins the main branch of a
/// computer.
pub(crate) fn join_branch(computer: &str) -> String {
    format!("join-{computer}")
}

/// What a worktree whose agent resolved its conflicts with the main branch
/// holds, as far as git tells it without anyone reading it (ADR 0056).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Checked {
    pub(crate) agreed: Agreed,
    /// The commit it has now.
    pub(crate) head: String,
    /// The files it resolved, or what goes beyond resolving them.
    pub(crate) resolved: Result<Vec<String>, String>,
}

impl Repositories {
    /// Looks at each worktree, now at `head`, against what the user agreed
    /// to, and tells which of those that keep to the bounds go together.
    pub(crate) fn check_resolutions(
        &self,
        repository: &str,
        worktrees: &[(Agreed, String)],
    ) -> Result<(Vec<Checked>, Combination), ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let base = main.branch.clone().unwrap_or_default();
        let base = if base.is_empty() {
            "the main branch"
        } else {
            &base
        };
        let checked: Vec<Checked> = worktrees
            .iter()
            .map(|(agreed, head)| Checked {
                agreed: agreed.clone(),
                head: head.clone(),
                resolved: self.resolution(&main.path, &agreed.head, head, &main.head, base),
            })
            .collect();
        let candidates: Vec<Candidate> = checked
            .iter()
            .filter(|checked| checked.resolved.is_ok())
            .map(|checked| Candidate {
                name: checked.agreed.name.clone(),
                head: checked.head.clone(),
            })
            .collect();
        let combination = self.try_together(repository, &candidates)?;
        Ok((checked, combination))
    }

    /// The files that the commits from `agreed` to `head` resolved, if they
    /// are nothing but merges of `main` that change, beyond what git merges
    /// by itself, only the files that conflicted. Else what goes beyond, in
    /// words.
    fn resolution(
        &self,
        root: &Path,
        agreed: &str,
        head: &str,
        main: &str,
        base: &str,
    ) -> Result<Vec<String>, String> {
        let git = |error: GitError| git_error(error).message;
        if head == agreed {
            return Ok(Vec::new());
        }
        if self
            .git
            .commits_missing_from(root, head, agreed)
            .map_err(git)?
            > 0
        {
            return Err("its branch no longer has the commits you agreed to".to_owned());
        }
        let after = self
            .git
            .commits_after(root, head, &[agreed, main])
            .map_err(git)?;
        let mut files = Vec::new();
        for made in &after {
            let [onto, merged] = &made.parents[..] else {
                return Err(format!("it has commits besides a merge of {base}"));
            };
            if self
                .git
                .commits_missing_from(root, main, merged)
                .map_err(git)?
                > 0
            {
                return Err(format!("it merged something else than {base}"));
            }
            let conflicted = match self.git.combine(root, onto, merged).map_err(git)? {
                Combined::Clean { .. } => Vec::new(),
                Combined::Conflict { files } => files,
            };
            let resolved = self.git.resolved_in(root, &made.commit).map_err(git)?;
            let beyond: Vec<&str> = resolved
                .iter()
                .filter(|file| !conflicted.contains(file))
                .map(String::as_str)
                .collect();
            if !beyond.is_empty() {
                return Err(format!(
                    "its merge of {base} changed {} besides what conflicted",
                    beyond.join(", ")
                ));
            }
            files.extend(resolved);
        }
        files.sort_unstable();
        files.dedup();
        Ok(files)
    }
}

/// Refuses a repository whose worktrees are merged by pull request: it is
/// tested on the forge, and each is merged there (ADR 0065).
pub(crate) fn by_pull_request(known: &Known) -> Result<(), ErrorReply> {
    if known.pull_requests {
        return Err(failed(format!(
            "the worktrees of {} are merged one by one, by pull request",
            known.name
        )));
    }
    Ok(())
}

/// Whether the script that runs the tests of a repository is there, or what is
/// wrong with it.
pub(crate) fn has_check(script: &Path) -> Result<(), ErrorReply> {
    let about = script.metadata();
    let about = about.ok().filter(std::fs::Metadata::is_file);
    let Some(about) = about else {
        return Err(failed(format!(
            "this repository does not say how it is tested: {} is missing",
            script.display()
        )));
    };
    if about.permissions().mode() & 0o111 == 0 {
        return Err(failed(format!("{} is not executable", script.display())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::convert::Infallible;

    use super::*;

    /// A git where a commit is the names that were merged, after `base`, and
    /// where these sets conflict once all of them are in. A set of one
    /// conflicts with the main branch. It counts what it is asked, once for
    /// each pair, as `answers` keeps them.
    struct Trials {
        conflicts: Vec<Vec<&'static str>>,
        answers: HashMap<(String, String), Trial>,
    }

    impl Trials {
        fn new(conflicts: &[&[&'static str]]) -> Self {
            Self {
                conflicts: conflicts.iter().map(|set| set.to_vec()).collect(),
                answers: HashMap::new(),
            }
        }

        fn choose(&mut self, names: &[&str]) -> Vec<(String, Option<Vec<String>>)> {
            let candidates: Vec<Candidate> = (names.iter())
                .map(|name| Candidate {
                    name: (*name).to_owned(),
                    head: (*name).to_owned(),
                })
                .collect();
            let candidates: Vec<&Candidate> = candidates.iter().collect();
            let members = largest_set("base", &candidates, |onto, merged| {
                Ok::<_, Infallible>(self.tried(onto, merged))
            });
            let members = members.unwrap_or_else(|never| match never {});
            (members.into_iter())
                .map(|member| (member.name, member.conflict.map(|conflict| conflict.with)))
                .collect()
        }

        fn tried(&mut self, onto: &str, merged: &str) -> Trial {
            let pair = (onto.to_owned(), merged.to_owned());
            if let Some(answer) = self.answers.get(&pair) {
                return answer.clone();
            }
            let mut there: Vec<&str> = onto.split('+').skip(1).collect();
            there.push(merged);
            let conflicts = self
                .conflicts
                .iter()
                .any(|set| set.contains(&merged) && set.iter().all(|name| there.contains(name)));
            let answer = if conflicts {
                Err(vec![format!("{merged}.rs")])
            } else {
                Ok(format!("{onto}+{merged}"))
            };
            self.answers.insert(pair, answer.clone());
            answer
        }
    }

    fn goes(name: &str) -> (String, Option<Vec<String>>) {
        (name.to_owned(), None)
    }

    fn out(name: &str, with: &[&str]) -> (String, Option<Vec<String>>) {
        let with = with.iter().map(|other| (*other).to_owned()).collect();
        (name.to_owned(), Some(with))
    }

    #[test]
    fn the_first_that_conflicts_with_two_that_go_together_is_left_out() {
        // As on 2026-12-25: the first conflicted with each of the two others.
        let first = "review-in-words-step-1";
        let mut trials = Trials::new(&[&[first, "zoom"], &[first, "proposal-in-its-tile"]]);
        assert_eq!(
            trials.choose(&[first, "zoom", "proposal-in-its-tile"]),
            [
                out(first, &["zoom"]),
                goes("zoom"),
                goes("proposal-in-its-tile"),
            ]
        );
    }

    #[test]
    fn of_sets_as_large_the_one_of_the_first_goes() {
        let mut trials = Trials::new(&[&["a", "b"]]);
        assert_eq!(
            trials.choose(&["a", "b", "c"]),
            [goes("a"), out("b", &["a"]), goes("c")]
        );
        let mut trials = Trials::new(&[&["a", "b"], &["a", "c"], &["b", "c"]]);
        assert_eq!(
            trials.choose(&["a", "b", "c"]),
            [goes("a"), out("b", &["a"]), out("c", &["a"])]
        );
    }

    #[test]
    fn three_that_conflict_only_together_leave_one_out() {
        let mut trials = Trials::new(&[&["a", "b", "c"]]);
        assert_eq!(
            trials.choose(&["a", "b", "c", "d"]),
            [goes("a"), goes("b"), out("c", &["a", "b", "d"]), goes("d")]
        );
    }

    #[test]
    fn one_that_conflicts_with_the_main_branch_says_so() {
        let mut trials = Trials::new(&[&["a"]]);
        assert_eq!(
            trials.choose(&["a", "b", "c"]),
            [out("a", &[]), goes("b"), goes("c")]
        );
    }

    #[test]
    fn ten_that_are_ready_cost_a_trial_for_each_pair() {
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        let mut trials = Trials::new(&[]);
        assert!(trials.choose(&names).iter().all(|(_, out)| out.is_none()));
        // Each on the main branch, each pair, and the eight that are added
        // to the first two.
        assert_eq!(trials.answers.len(), 10 + 45 + 8);
        // Asked again, nothing is run.
        trials.choose(&names);
        assert_eq!(trials.answers.len(), 63);

        // The first conflicts with all others: it costs no more.
        let conflicts: Vec<[&str; 2]> = names[1..].iter().map(|name| ["a", *name]).collect();
        let conflicts: Vec<&[&str]> = conflicts.iter().map(<[&str; 2]>::as_slice).collect();
        let mut trials = Trials::new(&conflicts);
        let chosen = trials.choose(&names);
        assert_eq!(chosen[0], out("a", &["b"]));
        assert!(chosen[1..].iter().all(|(_, out)| out.is_none()));
        assert_eq!(trials.answers.len(), 10 + 45 + 7);
    }

    #[test]
    fn many_are_taken_in_the_order_of_the_list() {
        let names: Vec<String> = (0..=LARGEST_AMONG).map(|at| format!("w{at}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut trials = Trials::new(&[&["w0", "w1"]]);
        let chosen = trials.choose(&names);
        assert_eq!(chosen[1], out("w1", &["w0"]));
        assert!(chosen.iter().filter(|(_, out)| out.is_some()).count() == 1);
    }

    #[test]
    fn combinations_come_in_the_order_of_a_dictionary() {
        let all: Vec<Vec<usize>> = combinations(4, 2).collect();
        assert_eq!(
            all,
            [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]].map(Vec::from)
        );
        assert_eq!(combinations(3, 3).count(), 1);
        assert_eq!(combinations(2, 3).count(), 0);
    }
}
