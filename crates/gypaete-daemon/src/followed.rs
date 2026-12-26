//! What is kept of the pull requests of the worktrees (ADR 0065).
//!
//! What the forge answered last is in memory, for the worktrees to be listed
//! with it: the next daemon knows nothing until it asks. What the user
//! agreed to is on disk: which pull request was opened from here for a
//! worktree, and the commits whose failure its agent was told of. Without
//! it, a daemon that is replaced would tell an agent the same again, and
//! more times than was agreed to.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use gypaete_git::Worktree;
use gypaete_proto::{CheckOutcome, PullRequest, PullRequestState};
use serde_json::{Value, json};

use crate::files::{self, Keeper};

const FILE_NAME: &str = "pull-requests.json";
const FILE_VERSION: u64 = 1;

/// How many times an agent is told by itself that a check failed, for one
/// pull request: then it is for the user.
const MOST_TOLD: usize = 3;

/// A pull request that was opened from here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Followed {
    number: u64,
    /// The commits whose failure the agent was told of by itself, the last
    /// one last.
    told: Vec<String>,
    /// And those that the user sent it.
    by_hand: Vec<String>,
}

/// A failure that an agent is told of: it is noted once it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToldFailure {
    /// The worktree.
    pub(crate) path: PathBuf,
    pub(crate) number: u64,
    /// The commit that failed.
    pub(crate) head: String,
    /// The user sent it.
    pub(crate) by_hand: bool,
}

pub(crate) struct PullRequests {
    /// By worktree, with the branch that was asked about: another one may be
    /// checked out since.
    found: Mutex<HashMap<PathBuf, (String, PullRequest)>>,
    /// The number of the question whose answer was noted last, by worktree.
    answered: Mutex<HashMap<PathBuf, u64>>,
    questions: AtomicU64,
    followed: Mutex<HashMap<PathBuf, Followed>>,
    /// Nothing is written over a file that could not be read: a newer
    /// Gypaete may have made it.
    keeper: Option<Keeper>,
}

impl std::fmt::Debug for PullRequests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PullRequests")
            .field("found", &self.found)
            .field("followed", &self.followed)
            .finish_non_exhaustive()
    }
}

impl PullRequests {
    pub(crate) fn open(directory: &Path) -> Self {
        let path = directory.join(FILE_NAME);
        let read = files::read(&path)
            .map_err(|error| error.message)
            .and_then(|text| text.map_or_else(|| Ok(HashMap::new()), |text| parse(&text)));
        let (mut followed, readable) = match read {
            Ok(followed) => (followed, true),
            Err(why) => {
                log::warn!("{} cannot be used: {why}", path.display());
                (HashMap::new(), false)
            }
        };
        // Worktrees are also removed with git itself.
        followed.retain(|path, _| path.exists());
        Self {
            found: Mutex::default(),
            answered: Mutex::default(),
            questions: AtomicU64::default(),
            followed: Mutex::new(followed),
            keeper: readable.then(|| Keeper::new(directory, FILE_NAME)),
        }
    }

    fn found(&self) -> MutexGuard<'_, HashMap<PathBuf, (String, PullRequest)>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes what is followed, and has it written.
    fn change(&self, change: impl FnOnce(&mut HashMap<PathBuf, Followed>)) {
        let mut followed = self.followed.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut followed);
        if let Some(keeper) = &self.keeper {
            keeper.write(render(&followed));
        }
    }

    /// The one that is followed for a worktree, unless it is another than
    /// this one.
    fn followed(&self, path: &Path, number: u64) -> Option<Followed> {
        let followed = self.followed.lock().unwrap_or_else(PoisonError::into_inner);
        let of_it = followed.get(path)?;
        (of_it.number == number).then(|| of_it.clone())
    }

    /// What the forge last said of a worktree.
    pub(crate) fn of(&self, worktree: &Worktree) -> Option<PullRequest> {
        let known = self.found().get(&worktree.path).cloned();
        let (branch, pull_request) = known?;
        (worktree.branch == Some(branch)).then(|| self.described(&worktree.path, pull_request))
    }

    /// With what its agent was told of it.
    pub(crate) fn described(&self, path: &Path, mut pull_request: PullRequest) -> PullRequest {
        if let Some(followed) = self.followed(path, pull_request.number) {
            pull_request.told = u32::try_from(followed.told.len()).unwrap_or(u32::MAX);
            pull_request.told_of_head = followed.told.contains(&pull_request.head)
                || followed.by_hand.contains(&pull_request.head);
        }
        pull_request
    }

    /// The forge is about to be asked: numbers the question, for its answer to
    /// be noted with.
    pub(crate) fn ask(&self) -> u64 {
        self.questions.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Notes what was answered, and says whether it is other than before.
    /// Several can ask at once: an answer to a question that was asked before
    /// the one of the last answer is of no use.
    pub(crate) fn note(
        &self,
        question: u64,
        path: &Path,
        branch: &str,
        found: Option<&PullRequest>,
    ) -> bool {
        let mut known = self.found();
        {
            let mut answered = self.answered.lock().unwrap_or_else(PoisonError::into_inner);
            let last = answered.entry(path.to_owned()).or_default();
            if question < *last {
                return false;
            }
            *last = question;
        }
        let found = found.map(|found| (branch.to_owned(), found.clone()));
        if known.get(path) == found.as_ref() {
            return false;
        }
        match found {
            Some(found) => known.insert(path.to_owned(), found),
            None => known.remove(path),
        };
        true
    }

    /// Whether the forge is to be asked about a worktree that nobody said is
    /// ready: it has one that is open, or that was opened from here and was
    /// not heard of since.
    pub(crate) fn has_one(&self, path: &Path) -> bool {
        if let Some((_, found)) = self.found().get(path) {
            return is_open(found);
        }
        let followed = self.followed.lock().unwrap_or_else(PoisonError::into_inner);
        followed.contains_key(path)
    }

    /// One was opened from here.
    pub(crate) fn opened(&self, path: &Path, number: u64) {
        let new = Followed {
            number,
            ..Followed::default()
        };
        self.change(|followed| drop(followed.insert(path.to_owned(), new)));
    }

    /// The worktree is gone.
    pub(crate) fn forget(&self, path: &Path) {
        self.found().remove(path);
        self.answered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(path);
        let followed = self.followed.lock().unwrap_or_else(PoisonError::into_inner);
        let is_there = followed.contains_key(path);
        drop(followed);
        if is_there {
            self.change(|followed| drop(followed.remove(path)));
        }
    }

    /// Whether the agent of a worktree is to be told by itself that a check
    /// failed: once for each commit, when every check is over, for a pull
    /// request that the user opened from here.
    pub(crate) fn is_to_be_told(&self, path: &Path, pull_request: &PullRequest) -> bool {
        let has = |outcome| {
            let mut checks = pull_request.checks.iter();
            checks.any(|check| check.outcome == outcome)
        };
        is_open(pull_request)
            && has(CheckOutcome::Failed)
            && !has(CheckOutcome::Running)
            && self
                .followed(path, pull_request.number)
                .is_some_and(|followed| {
                    followed.told.len() < MOST_TOLD
                        && !followed.told.contains(&pull_request.head)
                        && !followed.by_hand.contains(&pull_request.head)
                })
    }

    /// The agent was told.
    pub(crate) fn told(&self, failure: &ToldFailure) {
        self.change(|followed| {
            let of_it = followed.get_mut(&failure.path);
            let Some(of_it) = of_it.filter(|of_it| of_it.number == failure.number) else {
                return;
            };
            let heads = if failure.by_hand {
                &mut of_it.by_hand
            } else {
                &mut of_it.told
            };
            if !heads.contains(&failure.head) {
                heads.push(failure.head.clone());
            }
        });
    }

    /// Whether what the agent of a worktree commits can be a correction that
    /// goes by itself: nothing is asked of git nor of the forge otherwise.
    pub(crate) fn may_await_a_correction(&self, path: &Path) -> bool {
        let followed = self.followed.lock().unwrap_or_else(PoisonError::into_inner);
        followed.get(path).is_some_and(|one| !one.told.is_empty())
    }

    /// Whether this pull request waits for the correction of what its agent
    /// was told by itself: it still brings the commit that failed.
    pub(crate) fn awaits_a_correction(&self, path: &Path, number: u64, head: &str) -> bool {
        self.followed(path, number)
            .is_some_and(|followed| followed.told.last().is_some_and(|told| told == head))
    }
}

pub(crate) fn is_open(pull_request: &PullRequest) -> bool {
    matches!(
        pull_request.state,
        PullRequestState::Open | PullRequestState::Draft
    )
}

fn parse(text: &str) -> Result<HashMap<PathBuf, Followed>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if value["version"].as_u64() != Some(FILE_VERSION) {
        return Err(format!(
            "it is of another version than {FILE_VERSION}, which this Gypaete reads"
        ));
    }
    let heads = |of: &Value, key: &str| -> Vec<String> {
        let heads = of[key].as_array().into_iter().flatten();
        heads
            .filter_map(|head| head.as_str().map(str::to_owned))
            .collect()
    };
    let entries = value["opened"].as_array().ok_or("it holds no list")?;
    entries
        .iter()
        .map(|entry| {
            let path = entry["path"].as_str().ok_or("one in it has no path")?;
            let number = entry["number"].as_u64().ok_or("one in it has no number")?;
            let followed = Followed {
                number,
                told: heads(entry, "told"),
                by_hand: heads(entry, "by_hand"),
            };
            Ok((PathBuf::from(path), followed))
        })
        .collect()
}

fn render(followed: &HashMap<PathBuf, Followed>) -> String {
    let mut opened: Vec<_> = followed.iter().collect();
    opened.sort_unstable_by_key(|(path, _)| *path);
    let opened: Vec<Value> = opened
        .into_iter()
        .map(|(path, followed)| {
            json!({
                "path": path.to_string_lossy(),
                "number": followed.number,
                "told": followed.told,
                "by_hand": followed.by_hand,
            })
        })
        .collect();
    let mut text = format!("{:#}", json!({ "version": FILE_VERSION, "opened": opened }));
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use gypaete_proto::Check;

    use super::*;

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let path = std::env::temp_dir().join(format!("gypaete-followed-{name}-{id}"));
            std::fs::create_dir_all(&path).expect("create it");
            Self(path)
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn failed(number: u64, head: &str) -> PullRequest {
        PullRequest {
            number,
            head: head.to_owned(),
            state: PullRequestState::Open,
            checks: vec![Check {
                outcome: CheckOutcome::Failed,
                ..Check::default()
            }],
            ..PullRequest::default()
        }
    }

    #[test]
    fn what_is_known_is_that_of_the_branch_that_is_checked_out() {
        let place = Place::new("branch");
        let known = PullRequests::open(&place.0);
        let mut worktree = Worktree {
            path: PathBuf::from("/trees/fix"),
            head: "b2".to_owned(),
            branch: Some("fix".to_owned()),
            bare: false,
            locked: false,
            prunable: false,
        };
        let one = failed(1, "b2");
        assert!(known.note(known.ask(), &worktree.path, "fix", Some(&one)));
        assert!(!known.note(known.ask(), &worktree.path, "fix", Some(&one)));
        assert_eq!(known.of(&worktree), Some(one));
        worktree.branch = Some("other".to_owned());
        assert_eq!(known.of(&worktree), None);
        assert!(known.note(known.ask(), &worktree.path, "other", None));
        assert!(!known.note(known.ask(), &worktree.path, "other", None));
    }

    #[test]
    fn an_answer_that_comes_late_does_not_replace_a_newer_one() {
        let place = Place::new("late");
        let known = PullRequests::open(&place.0);
        let path = Path::new("/trees/fix");
        let (before, after) = (known.ask(), known.ask());
        assert!(known.note(after, path, "fix", Some(&failed(1, "b2"))));
        assert!(!known.note(before, path, "fix", Some(&failed(1, "a1"))));
        assert!(!known.note(before, path, "fix", None));
        assert_eq!(known.found()[path].1.head, "b2");
        assert!(known.note(known.ask(), path, "fix", None));
    }

    #[test]
    fn an_agent_is_told_once_for_each_commit_and_three_times_at_most() {
        let place = Place::new("told");
        let path = place.0.clone();
        let known = PullRequests::open(&path);
        // One that was not opened from here is never told of by itself.
        assert!(!known.is_to_be_told(&path, &failed(7, "a")));
        known.opened(&path, 7);
        assert!(!known.is_to_be_told(&path, &failed(8, "a")));
        let tell = |known: &PullRequests, head: &str, by_hand| {
            known.told(&ToldFailure {
                path: path.clone(),
                number: 7,
                head: head.to_owned(),
                by_hand,
            });
        };
        let mut running = failed(7, "a");
        running.checks.push(Check {
            outcome: CheckOutcome::Running,
            ..Check::default()
        });
        assert!(!known.is_to_be_told(&path, &running));
        assert!(!known.may_await_a_correction(&path));
        for head in ["a", "b"] {
            assert!(known.is_to_be_told(&path, &failed(7, head)));
            tell(&known, head, false);
            assert!(!known.is_to_be_told(&path, &failed(7, head)));
        }
        assert!(known.awaits_a_correction(&path, 7, "b"));
        assert!(!known.awaits_a_correction(&path, 7, "a"));
        // What the user sends is not said again, and does not count.
        tell(&known, "c", true);
        assert!(!known.is_to_be_told(&path, &failed(7, "c")));
        assert!(!known.awaits_a_correction(&path, 7, "c"));
        assert_eq!(known.described(&path, failed(7, "c")).told, 2);

        // The next daemon knows it.
        drop(known);
        let known = PullRequests::open(&path);
        assert!(known.has_one(&path));
        assert!(!known.is_to_be_told(&path, &failed(7, "b")));
        assert!(known.is_to_be_told(&path, &failed(7, "d")));
        tell(&known, "d", false);
        let last = known.described(&path, failed(7, "e"));
        assert_eq!((last.told, last.told_of_head), (3, false));
        assert!(!known.is_to_be_told(&path, &last));
        known.forget(&path);
        assert!(!known.has_one(&path));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_as_it_is() {
        let place = Place::new("newer");
        let file = place.0.join(FILE_NAME);
        std::fs::write(&file, "{\"version\": 2}\n").expect("write it");
        let known = PullRequests::open(&place.0);
        known.opened(&place.0, 7);
        drop(known);
        let text = std::fs::read_to_string(&file).expect("read it");
        assert_eq!(text, "{\"version\": 2}\n");
    }
}
