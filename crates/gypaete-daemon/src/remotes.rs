//! What the remotes of the repositories have, and what is sent to them
//! (ADR 0035).
//!
//! What was there is what git remembers of the last time it asked. When
//! each repository was asked, and what went wrong, is only kept in memory:
//! the next daemon asks again. As all that runs git, it is called from a
//! thread of its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use gypaete_git::{GitError, Published, Worktree};
use gypaete_proto::{ErrorReply, RemoteBranch};

use crate::forge::{Following, ToTell};
use crate::launcher::Report;
use crate::leaks::is_commit;
use crate::repositories::{Known, Repositories, called, failed, git_error};

/// When the remotes of a repository were asked last, and why they did not
/// answer; empty when they did.
#[derive(Debug)]
struct Asked {
    at: Instant,
    trouble: String,
}

/// What is known of the remotes of each repository, by its main working
/// tree.
#[derive(Debug, Default)]
pub(crate) struct Remotes {
    asked: Mutex<HashMap<PathBuf, Asked>>,
    /// One repository is asked at a time: whoever comes second finds that
    /// it was just done.
    asking: Mutex<()>,
}

/// What came of asking the remotes.
pub(crate) struct Fetched {
    /// There is something that was not known.
    pub(crate) news: bool,
    /// What agents are to be told of the pull requests of their worktrees.
    pub(crate) to_tell: Vec<ToTell>,
    pub(crate) done: Result<(), ErrorReply>,
}

impl Remotes {
    fn trouble(&self, path: &Path) -> String {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked
            .get(path)
            .map_or_else(String::new, |asked| asked.trouble.clone())
    }

    fn was_asked_within(&self, path: &Path, age: Duration) -> bool {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked
            .get(path)
            .is_some_and(|asked| asked.at.elapsed() < age)
    }

    /// Notes what came of asking, and answers whether it is other than the
    /// last time.
    fn note(&self, path: &Path, trouble: String) -> bool {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = asked
            .get(path)
            .map_or(!trouble.is_empty(), |before| before.trouble != trouble);
        let at = Instant::now();
        asked.insert(path.to_owned(), Asked { at, trouble });
        changed
    }
}

impl Repositories {
    /// Where the branches of a repository go. Its worktrees are listed
    /// whether this can be told or not.
    pub(crate) fn published(&self, known: &Known) -> Vec<Published> {
        self.git.published(&known.path).unwrap_or_else(|error| {
            log::warn!(
                "cannot tell what is on the remotes of {}: {}",
                known.name,
                Report(&error)
            );
            Vec::new()
        })
    }

    /// How far a worktree is from the branch it is pushed to.
    pub(crate) fn remote_branch(
        &self,
        known: &Known,
        worktree: &Worktree,
        published: &[Published],
    ) -> Option<RemoteBranch> {
        let branch = worktree.branch.as_deref()?;
        let there = published.iter().find(|there| there.branch == branch)?;
        let counted = || -> Result<(u64, u64), GitError> {
            match &there.commit {
                Some(commit) if *commit != worktree.head => {
                    let missing =
                        |base: &str, of: &str| self.git.commits_missing_from(&known.path, base, of);
                    Ok((
                        missing(commit, &worktree.head)?,
                        missing(&worktree.head, commit)?,
                    ))
                }
                _ => Ok((0, 0)),
            }
        };
        let (ahead, behind) = counted()
            .inspect_err(|error| {
                log::warn!(
                    "cannot compare {branch} of {} with {}: {}",
                    known.name,
                    there.remote,
                    Report(error)
                );
            })
            .ok()?;
        Some(RemoteBranch {
            remote: there.remote.clone(),
            exists: there.commit.is_some(),
            ahead,
            behind,
            trouble: self.remotes.trouble(&known.path),
        })
    }

    /// The worktree that is called `name`, and where its branch goes.
    pub(crate) fn goes_to(
        &self,
        repository: &str,
        name: &str,
    ) -> Result<(Known, Worktree, Published), ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, name)?.clone();
        let Some(branch) = worktree.branch.clone() else {
            return Err(failed(format!(
                "{} is on no branch: there is none to compare with a remote",
                worktree.path.display()
            )));
        };
        let published = self.git.published(&known.path).map_err(git_error)?;
        let there = published
            .into_iter()
            .find(|there| there.branch == branch)
            .ok_or_else(|| {
                failed(format!(
                    "nothing says which remote of {} the branch {branch} goes to",
                    known.name
                ))
            })?;
        Ok((known, worktree, there))
    }

    /// Sends the branch of a worktree to its remote.
    pub(crate) fn push(&self, repository: &str, name: &str) -> Result<(), ErrorReply> {
        let (known, _, there) = self.goes_to(repository, name)?;
        self.git.push(&known.path, &there, None).map_err(git_error)
    }

    /// The same up to `commit` alone, which the user was told of. Answers how
    /// many commits the branch has since.
    pub(crate) fn push_up_to(
        &self,
        repository: &str,
        name: &str,
        commit: &str,
    ) -> Result<u64, ErrorReply> {
        let (known, worktree, there) = self.goes_to(repository, name)?;
        let path = &known.path;
        // A client gave it, and git takes other things than names.
        let has_it = is_commit(commit)
            && (self.git)
                .common_ancestor(path, commit, &worktree.head)
                .map_err(git_error)?
                .is_some_and(|ancestor| ancestor == commit);
        if !has_it {
            return Err(failed(format!(
                "{} no longer has the commit that was looked at: push it again",
                there.branch
            )));
        }
        self.git
            .push(path, &there, Some(commit))
            .map_err(git_error)?;
        self.git
            .commits_missing_from(path, commit, &worktree.head)
            .map_err(git_error)
    }

    /// Brings a worktree forward to what its remote is known to have.
    pub(crate) fn pull(&self, repository: &str, name: &str) -> Result<(), ErrorReply> {
        let _changing = self.changing();
        let (_, worktree, there) = self.goes_to(repository, name)?;
        let Some(commit) = &there.commit else {
            return Err(failed(format!(
                "{} has no branch {}",
                there.remote, there.branch
            )));
        };
        self.git
            .fast_forward(&worktree.path, commit)
            .map_err(git_error)
    }

    /// Asks the remotes of a repository, or of all of them without a name.
    /// With an age, those that were asked since are left alone, and one that
    /// cannot be asked is only noted: nobody is there to be told. Answers
    /// whether there is anything new, along with what went wrong and what the
    /// agents of worktrees are to be told.
    ///
    /// The forge is asked with them, for the repositories that chose pull
    /// requests (ADR 0065).
    pub(crate) fn fetch(
        &self,
        repository: &str,
        unless_within: Option<Duration>,
        following: &Following,
    ) -> Fetched {
        let repositories = if repository.is_empty() {
            self.load()
        } else {
            self.resolve(repository, None).map(|known| vec![known])
        };
        let mut fetched = Fetched {
            news: false,
            to_tell: Vec::new(),
            done: Ok(()),
        };
        let repositories = match repositories {
            Ok(repositories) => repositories,
            Err(error) => {
                fetched.done = Err(error);
                return fetched;
            }
        };
        for known in repositories {
            let _asking = self
                .remotes
                .asking
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if unless_within.is_some_and(|age| self.remotes.was_asked_within(&known.path, age)) {
                continue;
            }
            let mut asked = self
                .git
                .fetch(&known.path, unless_within.is_none())
                .map(|changed| fetched.news |= changed)
                .map_err(git_error);
            if asked.is_ok() && known.pull_requests {
                let (news, to_tell, done) = self.follow_pull_requests(&known, following);
                fetched.news |= news;
                fetched.to_tell.extend(to_tell);
                asked = done;
            }
            let trouble = match asked {
                Ok(()) => String::new(),
                Err(error) => {
                    log::info!("{} was not fetched: {}", known.name, error.message);
                    let words = error.message.clone();
                    if unless_within.is_none() && fetched.done.is_ok() {
                        fetched.done = Err(error);
                    }
                    words
                }
            };
            fetched.news |= self.remotes.note(&known.path, trouble);
        }
        fetched
    }
}
