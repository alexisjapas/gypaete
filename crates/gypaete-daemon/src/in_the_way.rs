//! Whose way merging a worktree that is ready would be in: the other
//! worktrees whose agents would have to adapt, as far as what they committed
//! tells. It is told and prevents nothing.
//!
//! It comes from the same trials of `git merge-tree` as those of the
//! worktrees that go together (ADR 0044), kept by pair of commits. A listing
//! only reads what git already answered, so that it takes no longer: what git
//! was not asked yet is asked on a thread of its own, which says so once it
//! knows more, for the clients to list again. A commit, a worktree that
//! becomes ready and a main that moves are each a new pair, and nothing else
//! makes one.

use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;

use gypaete_proto::WorktreeInfo;

use crate::combine::{self, Answers};
use crate::launcher::Report;
use crate::repositories::Repositories;

/// Two commits, the second merged into the first.
type Pair = (String, String);

/// What git is asked away from the listings.
#[derive(Debug, Default)]
pub(crate) struct Trying {
    /// What it is being asked, so that two listings do not ask it twice.
    pairs: Mutex<HashSet<Pair>>,
    /// Who is told when it answered something new.
    news: OnceLock<News>,
}

/// What is done when git answered something new.
struct News(Box<dyn Fn() + Send + Sync>);

impl fmt::Debug for News {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("News")
    }
}

impl Trying {
    /// Says who is told when git answered something new: once.
    pub(crate) fn tell_with(&self, news: impl Fn() + Send + Sync + 'static) {
        let _ = self.news.set(News(Box::new(news)));
    }

    fn pairs(&self) -> std::sync::MutexGuard<'_, HashSet<Pair>> {
        self.pairs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Repositories {
    /// Says, of each worktree of one repository that is ready, whose way its
    /// merge would be in, when git already answered all that it takes. The
    /// main working tree is the first of `worktrees`. What git was not asked
    /// yet is asked away from here.
    pub(crate) fn tell_in_the_way(&self, directory: &Path, worktrees: &mut [WorktreeInfo]) {
        let Some((main, rest)) = worktrees.split_first_mut() else {
            return;
        };
        if !main.name.is_empty() || main.head.is_empty() {
            return;
        }
        // Those that have something of their own to lose. One that is being
        // merged with others is not at work.
        let others: Vec<(String, String)> = rest
            .iter()
            .filter(|other| !other.missing && !other.head.is_empty())
            .filter(|other| other.together.is_none())
            .map(|other| (other.name.clone(), other.head.clone()))
            .collect();
        let mut unknown = HashSet::new();
        let answers = self.answers();
        for worktree in rest.iter_mut() {
            let Some(readiness) = worktree.readiness.as_mut() else {
                continue;
            };
            if !readiness.is_ready() {
                continue;
            }
            let Some(after) = after_merge(&answers, &main.head, &worktree.head, readiness.behind)
            else {
                continue;
            };
            let mut in_the_way = Vec::new();
            let mut known = true;
            for (name, head) in &others {
                if *name == worktree.name {
                    continue;
                }
                let before = (main.head.clone(), head.clone());
                let with = (after.clone(), head.clone());
                match (answers.get(&before), answers.get(&with)) {
                    (Some(before), Some(with)) => {
                        if adds_a_conflict(before, with) {
                            in_the_way.push(name.clone());
                        }
                    }
                    (before_known, with_known) => {
                        known = false;
                        if before_known.is_none() {
                            unknown.insert(before);
                        }
                        if with_known.is_none() {
                            unknown.insert(with);
                        }
                    }
                }
            }
            readiness.in_the_way_of = known.then_some(in_the_way);
        }
        drop(answers);
        self.try_away(directory, unknown);
    }

    /// Asks git what it was not asked yet, on a thread of its own, and says
    /// so once it answered something.
    fn try_away(&self, directory: &Path, pairs: HashSet<Pair>) {
        let pairs: Vec<Pair> = {
            let mut asked = self.trying.pairs();
            pairs
                .into_iter()
                .filter(|pair| asked.insert(pair.clone()))
                .collect()
        };
        if pairs.is_empty() {
            return;
        }
        let git = Arc::clone(&self.git);
        let answers: Arc<Mutex<Answers>> = Arc::clone(self.kept_answers());
        let trying = Arc::clone(&self.trying);
        let directory = directory.to_owned();
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let mut learned = false;
                for (onto, merged) in &pairs {
                    match combine::try_pair(&*git, &answers, &directory, onto, merged) {
                        Ok(_) => learned = true,
                        Err(error) => log::warn!(
                            "cannot tell whether {merged} goes with {onto}: {}",
                            Report(&error)
                        ),
                    }
                }
                trying.pairs().retain(|pair| !pairs.contains(pair));
                if learned && let Some(news) = trying.news.get() {
                    (news.0)();
                }
            });
        if let Err(error) = spawned {
            log::warn!("failed to start a thread to try merges: {error}");
        }
    }
}

/// What the main working tree would have once `head` is merged into it: that
/// commit itself when it has all of the main one, or else their trial, when
/// git answered it. Readiness asks it of one that is behind.
fn after_merge(answers: &Answers, main: &str, head: &str, behind: u64) -> Option<String> {
    if behind == 0 {
        return Some(head.to_owned());
    }
    match answers.get(&(main.to_owned(), head.to_owned()))? {
        Ok(trial) => Some(trial.clone()),
        Err(_) => None,
    }
}

/// Whether a worktree conflicts with what main would have after the merge,
/// in a file where it does not with main as it is: that conflict comes from
/// the merge. One it already has is for its agent to resolve anyway.
fn adds_a_conflict(
    before: &Result<String, Vec<String>>,
    with: &Result<String, Vec<String>>,
) -> bool {
    match (before, with) {
        (_, Ok(_)) => false,
        (Ok(_), Err(_)) => true,
        (Err(before), Err(with)) => with.iter().any(|file| !before.contains(file)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conflict_that_was_already_there_is_not_the_merge() {
        let clean = Ok("trial".to_owned());
        let on = |files: &[&str]| Err(files.iter().map(|file| (*file).to_owned()).collect());
        assert!(!adds_a_conflict(&clean, &clean));
        assert!(adds_a_conflict(&clean, &on(&["a"])));
        assert!(!adds_a_conflict(&on(&["a"]), &on(&["a"])));
        assert!(adds_a_conflict(&on(&["a"]), &on(&["a", "b"])));
        assert!(!adds_a_conflict(&on(&["a"]), &clean));
    }

    #[test]
    fn what_main_would_have_is_the_trial_of_one_that_is_behind() {
        let mut answers = Answers::new();
        assert_eq!(after_merge(&answers, "m", "r", 0).as_deref(), Some("r"));
        assert_eq!(after_merge(&answers, "m", "r", 1), None);
        answers.insert(("m".to_owned(), "r".to_owned()), Ok("t".to_owned()));
        assert_eq!(after_merge(&answers, "m", "r", 1).as_deref(), Some("t"));
        answers.insert(("m".to_owned(), "r".to_owned()), Err(Vec::new()));
        assert_eq!(after_merge(&answers, "m", "r", 1), None);
    }
}
