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
    Candidate, Combination, CombinedMember, Comparison, Conflict, ErrorReply, SessionId,
    TogetherMember,
};

use crate::files;
use crate::repositories::{
    Closing, Known, Removal, Repositories, Running, called, failed, git_error, usable,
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

impl Repositories {
    /// Where the worktrees of a repository are put together.
    pub(crate) fn merging_folder(&self, repository: &str) -> PathBuf {
        self.together_dir().join(repository).join(MERGING_FOLDER)
    }

    /// Which of these worktrees can be merged at once, in this order: each
    /// that does not conflict with those before it that can. One that is not
    /// there, or not at that commit, is not told of.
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
            has_check: has_check(&known.path).is_ok(),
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
        let mut together = base.to_owned();
        let mut taken: Vec<&Candidate> = Vec::new();
        let mut members = Vec::new();
        for candidate in candidates {
            let conflict = match self.tried(directory, &together, &candidate.head)? {
                Ok(commit) => {
                    together = commit;
                    taken.push(candidate);
                    None
                }
                Err(files) => {
                    Some(self.conflict_of(directory, base, &taken, &candidate.head, files)?)
                }
            };
            members.push(CombinedMember {
                name: candidate.name.clone(),
                conflict,
            });
        }
        Ok(members)
    }

    /// What a commit conflicts with that does not go with `taken`, one or all
    /// of them.
    fn conflict_of(
        &self,
        directory: &Path,
        base: &str,
        taken: &[&Candidate],
        head: &str,
        files: Vec<String>,
    ) -> Result<Conflict, GitError> {
        if let Err(files) = self.tried(directory, base, head)? {
            return Ok(Conflict {
                with: Vec::new(),
                files,
            });
        }
        for other in taken {
            if let Err(files) = self.tried(directory, &other.head, head)? {
                return Ok(Conflict {
                    with: vec![other.name.clone()],
                    files,
                });
            }
        }
        Ok(Conflict {
            with: taken.iter().map(|other| other.name.clone()).collect(),
            files,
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
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        has_check(&known.path)?;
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
                .readiness(main, worktree, &marks)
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
            });
        }
        let folder = self.merging_folder(&known.name);
        if folder.exists() {
            return Err(failed(format!(
                "{} is there already, and Gypaete does not know of it any more: `git worktree \
                 remove --force` removes it",
                folder.display()
            )));
        }

        let combined = self.chain(&known, &main.head, &members)?;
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
            repository: known.name,
            root: known.path,
            folder,
            branch: branch.clone(),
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
            ask: String::new(),
            failure: String::new(),
            carry: Carry::default(),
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
            let message = format!("Merge branch '{}'", member.about.branch);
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
        for member in &merge.members {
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
                was_merged: true,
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
            was_merged: false,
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
            review: 0,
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

/// Whether the repository whose main working tree is at `main` has the script
/// that runs its tests, or what is wrong with it.
pub(crate) fn has_check(main: &Path) -> Result<(), ErrorReply> {
    let script = main.join(CHECK_SCRIPT);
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
