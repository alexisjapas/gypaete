//! The repositories the daemon knows, and their worktrees (ADR 0018).
//!
//! Git is the record of which worktrees exist, and the host of each session
//! keeps where its session was started. All that is stored here is the list
//! of repositories: a name and a path each, in one file, in the order its
//! users gave them (ADR 0037), and for each the names of its worktrees in
//! their order (ADR 0041), which says nothing of which there are. What was
//! said to be ready to be merged is kept beside it, by [`crate::ready`].
//!
//! Everything here runs git or touches the disk, which can take time: it is
//! called from a thread of its own, never from the one that owns the state
//! of the daemon.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

use gypaete_git::{Against, Checkout, Forge, Git, GitError, Worktree};
use gypaete_proto::{
    Card, Comparison, ErrorCode, ErrorReply, InWorktree, PointAnswer, Readiness, RepositoryInfo,
    Review, ReviewStep, SessionId, SessionInfo, Status, Together, WorktreeInfo,
    local::{REPOSITORY_VARIABLE, WORKTREE_VARIABLE},
};
use serde_json::{Value, json};

use crate::combine::{self, Answers, CHECK_SCRIPT};
use crate::dry_run;
use crate::files;
use crate::followed::PullRequests;
use crate::in_the_way::Trying;
use crate::launcher::Report;
use crate::leaks::LeakTools;
use crate::mains::Mains;
use crate::names;
use crate::ready::{Mark, Marks};
use crate::remotes::Remotes;
use crate::reviews::{self, Kept, Next, Since};
use crate::setup::{self, Audits, Histories, Programs};
use crate::started_on::StartedOn;
use crate::together::Merge;

const FILE_NAME: &str = "repositories.json";

/// The version of the file this program writes. A file of a later version
/// is left alone: a newer Gypaete wrote it, and may have put in it what
/// this one would lose.
const FILE_VERSION: u64 = 1;

/// The longest name a repository can be given.
const NAME_CHARACTERS: usize = 64;

/// What a repository is called when its directory has nothing a name can
/// be made of.
const UNNAMED: &str = "repository";

/// Where the setup script of a repository is, from its main working tree.
pub(crate) const SETUP_SCRIPT: &str = ".gypaete/setup";
/// And the one that clears what is kept for a worktree outside of it.
pub(crate) const TEARDOWN_SCRIPT: &str = ".gypaete/teardown";
/// And what its reviewers are told besides (ADR 0058).
pub(crate) const REVIEW_RULES: &str = ".gypaete/review";

/// What is known of whoever says that a worktree is ready, for its review.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reviewing {
    /// It is an agent whose work is reviewed: Claude Code, in a session of
    /// that worktree, and not a reviewer.
    pub(crate) by_an_author: bool,
    /// What it answers to the blocking points it does not correct.
    pub(crate) answers: Vec<PointAnswer>,
    pub(crate) now_unix_ms: u64,
}

/// A worktree that was said to be ready.
#[derive(Debug)]
pub(crate) struct Readied {
    pub(crate) comparison: Comparison,
    pub(crate) path: PathBuf,
    /// The commit that is ready.
    pub(crate) head: String,
    /// Where its review is, if it is reviewed.
    pub(crate) kept: Option<Kept>,
    /// What its reviewer is to be told, when a review begins.
    pub(crate) plan: Option<Plan>,
}

/// What a reviewer that begins is told of the place and of the change.
#[derive(Clone, Debug, Default)]
pub(crate) struct Plan {
    pub(crate) repository: String,
    pub(crate) worktree: String,
    pub(crate) branch: String,
    pub(crate) base_branch: String,
    pub(crate) head: String,
    /// Where its branch left the main working tree.
    pub(crate) base: String,
    pub(crate) main_head: String,
    /// The messages of its commits, the newest first.
    pub(crate) commits: Vec<String>,
    /// `.gypaete/review` of the main working tree.
    pub(crate) rules: Option<String>,
}

/// Where a session works: a worktree of a repository the daemon knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// The name of the repository.
    pub(crate) repository: String,
    /// Its main working tree.
    pub(crate) root: PathBuf,
    /// The name of the worktree; empty for the main working tree.
    pub(crate) worktree: String,
    /// The worktree itself.
    pub(crate) path: PathBuf,
}

/// The worktree a session was asked to start in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entered {
    pub(crate) place: Place,
    /// The worktree was just created, and its repository has a script to
    /// set it up, which has not run yet.
    pub(crate) setup: Option<PathBuf>,
    /// The worktree was just created, rather than found.
    pub(crate) created: bool,
}

/// What the daemon runs at one moment, for a worktree not to be removed
/// under a program.
#[derive(Clone, Debug, Default)]
pub(crate) struct Running {
    /// The sessions that exist: those that run, and those that are stopped
    /// and would run where they did when they are started again.
    pub(crate) sessions: Vec<SessionInfo>,
    /// The sessions that are being started.
    pub(crate) starting: Vec<Pending>,
}

/// How many worktrees that were wanted under one name can have it, with a
/// number.
const MOST_OF_A_NAME: u32 = 99;

/// A session that is being started, by what was asked of it: where it will
/// run is told by the session itself, once it is there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pending {
    /// The directory it was asked for.
    pub(crate) cwd: String,
    /// The branch in whose worktree it was asked to run, if it was.
    pub(crate) branch: Option<String>,
    /// The repository and the topic it is started on, in one text. Empty for
    /// none.
    pub(crate) topic: String,
}

/// A worktree that is to be deleted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Removal<'a> {
    /// The repository, by its name or by a path inside it.
    pub(crate) repository: &'a str,
    /// The name of the worktree.
    pub(crate) name: &'a str,
    /// Merge it first, into what the main working tree has checked out, if
    /// it is ready and this is the commit it has.
    pub(crate) merge: Option<&'a str>,
    /// Its agent asked something that the user did not answer: they merge it
    /// all the same.
    pub(crate) asked: bool,
    /// It was merged with others: as when it is to be merged, it stays while an
    /// agent works there.
    pub(crate) was_merged: bool,
    /// Only if it is finished, with this commit, and nobody is seen at work
    /// there.
    pub(crate) finished_at: Option<&'a str>,
    /// Also when it holds work that is not committed.
    pub(crate) force: bool,
    /// The sessions that may be closed for it.
    pub(crate) close: Closing<'a>,
    /// Delete its branch too, once it is gone and if it is merged.
    pub(crate) delete_branch: bool,
}

/// How a worktree was merged, for the dry run (ADR 0058).
#[derive(Clone, Copy, Debug)]
pub(crate) struct How {
    /// The check of the repository ran on what was merged.
    pub(crate) checked: bool,
    /// Something its agent asked was not answered.
    pub(crate) asked: bool,
}

/// Which sessions of a worktree are closed for it to be removed.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Closing<'a> {
    These(&'a [SessionId]),
    /// All of them: nobody works there but for Gypaete.
    All,
}

impl Closing<'_> {
    fn has(self, session: &SessionId) -> bool {
        match self {
            Closing::These(sessions) => sessions.contains(session),
            Closing::All => true,
        }
    }
}

/// A repository whose directory was moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Relocated {
    pub(crate) repository: RepositoryInfo,
    /// Where its main working tree was, and where it is.
    pub(crate) from: PathBuf,
    pub(crate) to: PathBuf,
}

/// Where what was at `path` is once the directory `from` became `to`, if it
/// was in that directory.
pub(crate) fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let inside = path.strip_prefix(from).ok()?;
    // Joining nothing would leave a slash at the end.
    Some(if inside.as_os_str().is_empty() {
        to.to_owned()
    } else {
        to.join(inside)
    })
}

/// A repository as the file holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) name: String,
    /// Its main working tree.
    pub(crate) path: PathBuf,
    /// The names of its other worktrees, in the order they are listed in.
    /// Git says which there are: one that is not here goes last.
    pub(crate) order: Vec<String>,
    /// The work of its worktrees is reviewed when it is ready (ADR 0058).
    pub(crate) review: bool,
    /// It is merged by pull request (ADR 0065).
    pub(crate) pull_requests: bool,
    /// What a merge or a push would add is looked at for what should not leave
    /// this computer.
    pub(crate) leaks: bool,
    /// The commits without a parent its main branch goes back to, which
    /// tell it on another computer (ADR 0052). Asked of git once, when it
    /// is added or, for one added before they were kept, when it is next
    /// listed. Empty while it has no commit: it is asked again then.
    pub(crate) first_commits: Vec<String>,
}

impl Known {
    fn info(&self) -> RepositoryInfo {
        RepositoryInfo {
            name: self.name.clone(),
            path: self.path.to_string_lossy().into_owned(),
            review: self.review,
            pull_requests: self.pull_requests,
            first_commits: self.first_commits.clone(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Repositories {
    pub(crate) git: Arc<dyn Git>,
    pub(crate) forge: Arc<dyn Forge>,
    /// The same, where nothing is to be fetched by reading.
    offline: Option<Box<dyn Git>>,
    /// What the daemon keeps from one run to the next.
    data_dir: PathBuf,
    /// The worktrees that were said to be ready to be merged.
    ready: Marks,
    /// The topic an agent was last started on in each worktree.
    pub(crate) started_on: StartedOn,
    /// When the remotes were asked last, and what came of it.
    pub(crate) remotes: Remotes,
    /// What the forge last said of the pull requests of the worktrees.
    pub(crate) pull_requests: PullRequests,
    /// What is known of the main branches of the paired computers.
    pub(crate) mains: Mains,
    /// Which commits go together, as far as git was asked.
    answers: Arc<Mutex<Answers>>,
    /// What git is being asked, to tell whose way a merge is in.
    pub(crate) trying: Arc<Trying>,
    /// What looks for what should not leave this computer.
    pub(crate) leak_tools: LeakTools,
    /// What is drawn of the window for the review in words (ADR 0059).
    pub(crate) drawing: Arc<crate::pictures::Drawing>,
    /// The programs a project can need, for what is set up in it.
    pub(crate) programs: Programs,
    /// What they found in what the projects use.
    pub(crate) audits: Audits,
    /// What was found in what they committed.
    pub(crate) histories: Histories,
    /// One change at a time: two requests for the same new worktree must
    /// not both create it.
    changing: Mutex<()>,
}

impl Repositories {
    pub(crate) fn new(
        git: Arc<dyn Git>,
        forge: Arc<dyn Forge>,
        data_dir: PathBuf,
        leak_tools: LeakTools,
    ) -> Self {
        // Git is given the paths of worktrees from their repository, and
        // programs are started in them: whatever the directory was given
        // as, it is one place.
        let data_dir = std::path::absolute(&data_dir).unwrap_or(data_dir);
        Self {
            offline: git.without_network(),
            git,
            forge,
            ready: Marks::new(data_dir.clone()),
            started_on: StartedOn::new(data_dir.clone()),
            remotes: Remotes::default(),
            pull_requests: PullRequests::open(&data_dir),
            mains: Mains::default(),
            answers: Arc::default(),
            trying: Arc::default(),
            leak_tools,
            drawing: Arc::default(),
            programs: Programs::default(),
            audits: Audits::default(),
            histories: Histories::default(),
            data_dir,
            changing: Mutex::new(()),
        }
    }

    /// Git, to look at a repository without the network.
    pub(crate) fn offline(&self) -> &dyn Git {
        self.offline.as_deref().unwrap_or(self.git.as_ref())
    }

    /// The same, with where the programs of the projects are looked for.
    pub(crate) fn with_programs(self, programs: Programs) -> Self {
        Self { programs, ..self }
    }

    /// What the daemon keeps from one run to the next.
    pub(crate) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Held by whoever changes the repositories or their worktrees.
    pub(crate) fn changing(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the worktrees this daemon creates go: a directory per
    /// repository, and one per worktree in it.
    fn worktrees_dir(&self) -> PathBuf {
        self.data_dir.join("worktrees")
    }

    /// Where worktrees are put together: a directory per repository, and one
    /// folder in it.
    pub(crate) fn together_dir(&self) -> PathBuf {
        self.data_dir.join("together")
    }

    /// The answers of git, for a thread that asks it more.
    pub(crate) fn kept_answers(&self) -> &Arc<Mutex<Answers>> {
        &self.answers
    }

    pub(crate) fn answers(&self) -> MutexGuard<'_, Answers> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The worktrees that were said to be ready.
    pub(crate) fn marks(&self) -> Result<Vec<Mark>, ErrorReply> {
        self.ready.load()
    }

    // ------------------------------------------------------- Repositories

    /// Makes the repository `path` is in known.
    pub(crate) fn add(&self, path: &str, name: &str) -> Result<RepositoryInfo, ErrorReply> {
        if !Path::new(path).is_absolute() {
            return Err(invalid(format!("{path:?} is not an absolute path")));
        }
        let listed = self.listed(Path::new(path))?;
        let main = usable(&listed[0])?;
        // A name that is given is taken as it is, or refused. Without one,
        // the repository is called after its directory, as near as a name
        // can be: whoever cannot give a name, such as a window where a
        // folder is only chosen, must not be left with a repository that
        // cannot be added.
        let asked = !name.is_empty();
        if asked && !is_name(name) {
            return Err(invalid(format!(
                "{name:?} cannot be the name of a repository: a name is made of letters, \
                 digits, '.', '_' and '-', starts with a letter or a digit and has at most \
                 {NAME_CHARACTERS} characters"
            )));
        }
        let wanted = if asked {
            name.to_owned()
        } else {
            let directory = main.path.file_name().map(|name| name.to_string_lossy());
            name_from(directory.as_deref().unwrap_or_default())
        };
        // Before the lock: git can take its time. A repository that is
        // known already keeps those it has.
        let first_commits = self.first_commits_of(&main.path);

        self.change(|known| {
            if let Some(existing) = known.iter().find(|known| same(&known.path, &main.path)) {
                if asked && existing.name != wanted {
                    return Err(invalid(format!(
                        "{} is already known, as {}",
                        existing.path.display(),
                        existing.name
                    )));
                }
                return Ok(existing.info());
            }
            let taken = |name: &str| known.iter().any(|known| known.name == name);
            let name = if !asked {
                unused(&wanted, taken)
            } else if taken(&wanted) {
                return Err(invalid(format!(
                    "another repository is already called {wanted}: this one needs another name"
                )));
            } else {
                wanted
            };
            let added = Known {
                name,
                path: main.path.clone(),
                order: Vec::new(),
                review: true,
                pull_requests: false,
                leaks: true,
                first_commits,
            };
            let info = added.info();
            known.push(added);
            Ok(info)
        })
    }

    /// Takes note that the directory of a repository was moved: `path` is
    /// inside it, where it is now. The repository keeps its name, and git
    /// is made to find its worktrees again.
    pub(crate) fn relocate(&self, name: &str, path: &str) -> Result<Relocated, ErrorReply> {
        if !Path::new(path).is_absolute() {
            return Err(invalid(format!("{path:?} is not an absolute path")));
        }
        let _changing = self.changing();
        let listed = self.listed(Path::new(path))?;
        let to = usable(&listed[0])?.path.clone();

        let relocated = self.change(|known| {
            if let Some(other) = known
                .iter()
                .find(|known| known.name != name && same(&known.path, &to))
            {
                return Err(invalid(format!(
                    "{} is another repository, {}",
                    to.display(),
                    other.name
                )));
            }
            let Some(known) = known.iter_mut().find(|known| known.name == name) else {
                return Err(no_repository(name));
            };
            let from = std::mem::replace(&mut known.path, to.clone());
            Ok(Relocated {
                repository: known.info(),
                from,
                to: to.clone(),
            })
        })?;

        // The worktrees that were inside the directory went with it, and
        // git still looks for them where they were.
        let with_it: Vec<PathBuf> = listed[1..]
            .iter()
            .filter(|worktree| worktree.prunable)
            .filter_map(|worktree| moved(&worktree.path, &relocated.from, &to))
            .filter(|path| path.is_dir())
            .collect();
        // The repository is found again whether this works or not: a
        // worktree that could not be tied to it is listed as missing.
        if let Err(error) = self.git.repair_worktrees(&to, &with_it) {
            log::warn!(
                "the worktrees of {name} could not all be repaired: {}",
                Report(&error)
            );
        }
        Ok(relocated)
    }

    /// Forgets a repository. Nothing is deleted: what is kept of it on this
    /// computer is put aside.
    pub(crate) fn remove(&self, name: &str) -> Result<(), ErrorReply> {
        self.change(|known| {
            let before = known.len();
            known.retain(|known| known.name != name);
            if known.len() == before {
                return Err(no_repository(name));
            }
            setup::put_aside(&self.data_dir, name)
        })
    }

    /// Has the work of the worktrees of a repository reviewed when it is
    /// ready, or not.
    pub(crate) fn set_review(&self, repository: &str, on: bool) -> Result<(), ErrorReply> {
        let name = self.resolve(repository, None)?.name;
        self.change(|known| {
            let found = known.iter_mut().find(|known| known.name == name);
            found.ok_or_else(|| no_repository(&name))?.review = on;
            Ok(())
        })
    }

    /// Keeps whether the work of the worktrees of a repository is merged by
    /// pull request.
    pub(crate) fn choose_pull_requests(&self, name: &str, on: bool) -> Result<(), ErrorReply> {
        self.change(|known| {
            let found = known.iter_mut().find(|known| known.name == name);
            found.ok_or_else(|| no_repository(name))?.pull_requests = on;
            Ok(())
        })
    }

    /// Has what a merge or a push of a repository would add looked at for what
    /// should not leave this computer, or not.
    pub(crate) fn set_leaks_of(&self, repository: &str, on: bool) -> Result<(), ErrorReply> {
        let name = self.resolve(repository, None)?.name;
        self.change(|known| {
            let found = known.iter_mut().find(|known| known.name == name);
            found.ok_or_else(|| no_repository(&name))?.leaks = on;
            Ok(())
        })
    }

    /// Puts a repository before the one called `before` in the list, or
    /// after all of them when it is empty.
    pub(crate) fn reorder(&self, name: &str, before: &str) -> Result<(), ErrorReply> {
        self.change(|known| {
            let at = |known: &[Known], name: &str| {
                known
                    .iter()
                    .position(|known| known.name == name)
                    .ok_or_else(|| no_repository(name))
            };
            let from = at(known, name)?;
            if name == before {
                return Ok(());
            }
            // Nothing is taken out before it is known where it goes.
            if !before.is_empty() {
                at(known, before)?;
            }
            let moved = known.remove(from);
            let to = if before.is_empty() {
                known.len()
            } else {
                at(known, before)?
            };
            known.insert(to, moved);
            Ok(())
        })
    }

    /// Puts a worktree of a repository before the one called `before`, or
    /// after all of them when it is empty. The main working tree is always
    /// the first one.
    pub(crate) fn reorder_worktree(
        &self,
        repository: &str,
        name: &str,
        before: &str,
    ) -> Result<(), ErrorReply> {
        let known = self.resolve(repository, None)?;
        if name.is_empty() {
            return Err(invalid(
                "the main working tree of a repository stays above its worktrees",
            ));
        }
        let listed = self.listed(&known.path)?;
        called(&listed, &known.name, name)?;
        if !before.is_empty() {
            called(&listed, &known.name, before)?;
        }
        self.change_order(&known.name, |order| {
            add_unseen(order, &attached(&listed));
            if name == before {
                return;
            }
            order.retain(|other| other != name);
            let to = order.iter().position(|other| other == before);
            order.insert(to.unwrap_or(order.len()), name.to_owned());
        })
    }

    /// The names of the worktrees of a repository in their order: `listed`,
    /// which git gave, with those that have no place yet at the end. It is
    /// kept when it is not what was known, so that those stay where they are
    /// and one that is gone leaves nothing.
    fn order_of(&self, known: &Known, listed: &[Worktree]) -> Vec<String> {
        let settled = |mut order: Vec<String>, names: &[String]| {
            order.retain(|name| names.contains(name));
            add_unseen(&mut order, names);
            order
        };
        let order = settled(known.order.clone(), &attached(listed));
        if order == known.order {
            return order;
        }
        // Whoever makes or removes a worktree says so in the order, and git
        // may have been asked before that. Nobody waits here: what is not
        // kept now is when they are listed again.
        let _changing = match self.changing.try_lock() {
            Ok(changing) => changing,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return order,
        };
        let kept = self.listed(&known.path).and_then(|listed| {
            let names = attached(&listed);
            self.change_order(&known.name, |order| {
                *order = settled(std::mem::take(order), &names);
            })
        });
        if let Err(error) = kept {
            log::warn!(
                "the order of the worktrees of {} is not kept: {}",
                known.name,
                error.message
            );
        }
        order
    }

    /// Changes the order of the worktrees of the repository `name`.
    fn change_order(
        &self,
        name: &str,
        change: impl FnOnce(&mut Vec<String>),
    ) -> Result<(), ErrorReply> {
        self.change(|known| {
            let known = known.iter_mut().find(|known| known.name == name);
            change(&mut known.ok_or_else(|| no_repository(name))?.order);
            Ok(())
        })
    }

    pub(crate) fn list(&self) -> Result<Vec<RepositoryInfo>, ErrorReply> {
        let known = self.load()?;
        // Those that were added before the first commits were kept, or
        // while they had none, are asked once, and kept.
        let found: Vec<(String, Vec<String>)> = known
            .iter()
            .filter(|known| known.first_commits.is_empty())
            .map(|known| (known.name.clone(), self.first_commits_of(&known.path)))
            .filter(|(_, commits)| !commits.is_empty())
            .collect();
        if found.is_empty() {
            return Ok(known.iter().map(Known::info).collect());
        }
        let known = self.change(|known| {
            for known in known
                .iter_mut()
                .filter(|known| known.first_commits.is_empty())
            {
                if let Some((_, commits)) = found.iter().find(|(name, _)| *name == known.name) {
                    known.first_commits.clone_from(commits);
                }
            }
            Ok(known.clone())
        })?;
        Ok(known.iter().map(Known::info).collect())
    }

    /// The first commits of the repository whose main working tree is at
    /// `path`. None when git cannot tell: a repository whose directory is
    /// gone says so where its worktrees are listed.
    fn first_commits_of(&self, path: &Path) -> Vec<String> {
        self.git.first_commits(path).unwrap_or_else(|error| {
            log::debug!(
                "the first commits of {} are not known: {}",
                path.display(),
                Report(&error)
            );
            Vec::new()
        })
    }

    /// Finds a repository by its name, or by an absolute path inside it.
    /// With neither, it is the one `directory` is in.
    pub(crate) fn resolve(
        &self,
        reference: &str,
        directory: Option<&Path>,
    ) -> Result<Known, ErrorReply> {
        let known = self.load()?;
        let directory = match (reference, directory) {
            ("", Some(directory)) => directory,
            ("", None) => return Err(invalid("a repository is expected")),
            (path, _) if path.starts_with('/') => Path::new(path),
            (name, _) => {
                return known
                    .into_iter()
                    .find(|known| known.name == name)
                    .ok_or_else(|| no_repository(name));
            }
        };
        let listed = self.listed(directory)?;
        let main = &listed[0].path;
        known
            .into_iter()
            .find(|known| same(&known.path, main))
            .ok_or_else(|| {
                ErrorReply::new(
                    ErrorCode::NotFound,
                    format!(
                        "the repository at {} is not one Gypaete knows: it has to be added first",
                        main.display()
                    ),
                )
            })
    }

    // ---------------------------------------------------------- Worktrees

    /// The worktrees of the repository `directory` is in, the main one
    /// first: there is always that one.
    pub(crate) fn listed(&self, directory: &Path) -> Result<Vec<Worktree>, ErrorReply> {
        let listed = self.git.worktrees(directory).map_err(git_error)?;
        if listed.is_empty() {
            return Err(failed(format!(
                "git lists no working tree for {}",
                directory.display()
            )));
        }
        Ok(listed)
    }

    /// The worktrees of one repository, or of all of them when `repository`
    /// is empty.
    pub(crate) fn worktrees(&self, repository: &str) -> Result<Vec<WorktreeInfo>, ErrorReply> {
        let repositories = if repository.is_empty() {
            self.load()?
        } else {
            vec![self.resolve(repository, None)?]
        };
        // Worktrees are listed whether this can be read or not.
        let marks = self.ready.load().unwrap_or_else(|error| {
            log::warn!("{}", error.message);
            Vec::new()
        });
        let started_on = self.started_on.load();
        let mut worktrees = Vec::new();
        for known in repositories {
            match self.git.worktrees(&known.path) {
                Ok(listed) => {
                    let published = self.published(&known);
                    let order = self.order_of(&known, &listed);
                    let described = listed.iter().enumerate().map(|(index, worktree)| {
                        // Nothing is merged into another than the main one.
                        let readiness = (index > 0)
                            .then(|| self.readiness(&known.name, &listed[0], worktree, &marks))
                            .flatten();
                        WorktreeInfo {
                            repository: known.name.clone(),
                            name: name_of(index, worktree),
                            path: worktree.path.to_string_lossy().into_owned(),
                            branch: worktree.branch.clone().unwrap_or_default(),
                            head: worktree.head.clone(),
                            locked: worktree.locked,
                            missing: worktree.prunable,
                            readiness,
                            update: None,
                            remote: self.remote_branch(&known, worktree, &published),
                            // Whoever knows how far it is says so.
                            together: worktree
                                .path
                                .starts_with(self.together_dir())
                                .then(Together::default),
                            reviewed: known.review,
                            proposals: Vec::new(),
                            pull_request: self.pull_requests.of(worktree),
                            by_pull_request: known.pull_requests,
                            mains: if index == 0 {
                                self.other_mains(&known, worktree)
                            } else {
                                Vec::new()
                            },
                            leaks: Some(known.leaks),
                            remains: None,
                            topic: started_on.get(&worktree.path).cloned().unwrap_or_default(),
                            // Said by whoever runs it.
                            auto: None,
                        }
                    });
                    let mut described: Vec<WorktreeInfo> = described.collect();
                    // The main one has no name, and is the first.
                    described.sort_by_key(|worktree| {
                        let place = order.iter().position(|name| *name == worktree.name);
                        (!worktree.name.is_empty(), place)
                    });
                    self.tell_remains(&listed, &mut described);
                    self.tell_in_the_way(&known.path, &mut described);
                    self.tell_pictures(&known.name, &mut described);
                    worktrees.extend(described);
                }
                // The repository is no longer where it was: that is said of
                // it, and the others are still listed.
                Err(GitError::NotARepository { .. }) => worktrees.push(WorktreeInfo {
                    repository: known.name.clone(),
                    path: known.path.to_string_lossy().into_owned(),
                    missing: true,
                    reviewed: known.review,
                    leaks: Some(known.leaks),
                    ..WorktreeInfo::default()
                }),
                Err(error) => return Err(git_error(error)),
            }
        }
        Ok(worktrees)
    }

    /// What is to be said of a worktree that was said to be ready to be
    /// merged into `main`, the main working tree. Nothing when it was not,
    /// or when it no longer is what was said to be ready.
    pub(crate) fn readiness(
        &self,
        repository: &str,
        main: &Worktree,
        worktree: &Worktree,
        marks: &[Mark],
    ) -> Option<Readiness> {
        let mark = marks
            .iter()
            .find(|mark| mark.path == worktree.path && mark.head == worktree.head)?;
        if worktree.prunable || worktree.branch.is_none() || main.head.is_empty() {
            return None;
        }
        let asked = || -> Result<Option<Readiness>, GitError> {
            if self.git.has_changes(&worktree.path)? {
                return Ok(None);
            }
            let (ahead, behind) = self.apart(main, worktree)?;
            // Main moved on since: what it got is not for the agent to take
            // in unless it conflicts, as the result is tested before it is
            // merged (ADR 0057).
            let goes_with_main = behind > 0
                && ahead > 0
                && combine::has_check(&self.file_of(repository, &main.path, CHECK_SCRIPT)).is_ok()
                && matches!(
                    self.tried(&main.path, &main.head, &worktree.head),
                    Ok(Ok(_))
                );
            Ok(Some(Readiness {
                summary: mark.summary.clone(),
                ahead,
                behind,
                session: mark.session.clone(),
                goes_with_main,
                in_the_way_of: None,
                review: mark.review.as_ref().map(|kept| kept.review.clone()),
                card: mark.card.clone(),
                pictures: None,
            }))
        };
        asked().unwrap_or_else(|error| {
            log::warn!(
                "cannot tell whether {} is still ready: {}",
                worktree.path.display(),
                Report(&error)
            );
            None
        })
    }

    /// How many commits a worktree has that `main` does not, and how many
    /// `main` has that the worktree does not.
    fn apart(&self, main: &Worktree, worktree: &Worktree) -> Result<(u64, u64), GitError> {
        let missing = |from: &str, of: &str| self.git.commits_missing_from(&main.path, from, of);
        Ok((
            missing(&main.head, &worktree.head)?,
            missing(&worktree.head, &main.head)?,
        ))
    }

    /// Where `directory` is, if it is in a repository the daemon knows.
    /// Whatever prevents telling is not an error: a session starts anyway.
    pub(crate) fn locate(&self, directory: &Path) -> Option<Place> {
        let known = self.load().ok()?;
        // Most sessions are started by people who added no repository:
        // they do not pay for a git that would find nothing.
        if known.is_empty() {
            return None;
        }
        let listed = self.git.worktrees(directory).ok()?;
        let main = listed.first()?;
        let known = known
            .into_iter()
            .find(|known| same(&known.path, &main.path))?;
        let (index, worktree) = around(&listed, directory)?;
        Some(Place {
            repository: known.name,
            root: known.path,
            worktree: name_of(index, worktree),
            path: worktree.path.clone(),
        })
    }

    /// The worktree of a branch, created if the branch has none. Without a
    /// branch, a new worktree on a new branch, which are given a name
    /// that nothing has. The repository is the one `wanted` names, or the
    /// one `directory` is in.
    pub(crate) fn enter(
        &self,
        wanted: &InWorktree,
        directory: &Path,
    ) -> Result<Entered, ErrorReply> {
        self.enter_from(wanted, directory, false, names::somewhere())
    }

    /// [`Self::enter`], always in a new worktree on a new branch: when
    /// something has the name that is wanted, it gets a number.
    pub(crate) fn enter_new(
        &self,
        wanted: &InWorktree,
        directory: &Path,
    ) -> Result<Entered, ErrorReply> {
        self.enter_from(wanted, directory, true, names::somewhere())
    }

    /// [`Self::enter`], with where the names of a worktree nobody named
    /// are taken from.
    fn enter_from(
        &self,
        wanted: &InWorktree,
        directory: &Path,
        fresh: bool,
        names_from: usize,
    ) -> Result<Entered, ErrorReply> {
        let _changing = self.changing();
        let known = self.resolve(&wanted.repository, Some(directory))?;
        if !wanted.branch.is_empty()
            && !self.git.is_branch_name(&wanted.branch).map_err(git_error)?
        {
            return Err(invalid(format!(
                "{:?} cannot be the name of a branch",
                wanted.branch
            )));
        }
        let listed = self.listed(&known.path)?;
        let named;
        let branch = if wanted.branch.is_empty() {
            named = self.new_name(&known, &listed, names::candidates(names_from))?;
            named.as_str()
        } else if fresh {
            let numbered = (2..=MOST_OF_A_NAME).map(|number| format!("{}-{number}", wanted.branch));
            let candidates = std::iter::once(wanted.branch.clone()).chain(numbered);
            named = self.new_name(&known, &listed, candidates)?;
            named.as_str()
        } else {
            wanted.branch.as_str()
        };
        let only_for_a_new_branch = || {
            invalid(format!(
                "the branch {branch} exists already: where a branch starts is only said of one \
                 that is created"
            ))
        };

        // The branch has a worktree: that is where the session goes.
        if let Some((index, worktree)) = listed
            .iter()
            .enumerate()
            .find(|(_, worktree)| worktree.branch.as_deref() == Some(branch))
        {
            if !wanted.base.is_empty() {
                return Err(only_for_a_new_branch());
            }
            if worktree.prunable {
                return Err(failed(format!(
                    "the worktree of {branch} is no longer at {}: `git worktree prune` makes \
                     git forget it",
                    worktree.path.display()
                )));
            }
            return Ok(Entered {
                place: Place {
                    repository: known.name,
                    root: known.path,
                    worktree: name_of(index, worktree),
                    path: worktree.path.clone(),
                },
                setup: None,
                created: false,
            });
        }

        let name = directory_name(branch);
        let path = self.worktrees_dir().join(&known.name).join(&name);
        // Two branches can lead to the same directory, and a worktree can
        // have been moved to another branch since it was created.
        if let Some(other) = listed.iter().find(|worktree| same(&worktree.path, &path)) {
            return Err(failed(format!(
                "{} is already a worktree of {}, {}",
                path.display(),
                known.name,
                match &other.branch {
                    Some(branch) => format!("on the branch {branch}"),
                    None => "on no branch".to_owned(),
                }
            )));
        }
        let checkout = if self
            .git
            .has_branch(&known.path, branch)
            .map_err(git_error)?
        {
            if !wanted.base.is_empty() {
                return Err(only_for_a_new_branch());
            }
            Checkout::Branch(branch)
        } else {
            Checkout::NewBranch {
                name: branch,
                base: (!wanted.base.is_empty()).then_some(wanted.base.as_str()),
            }
        };
        if let Some(parent) = path.parent() {
            files::create_dir(parent)?;
        }
        self.git
            .add_worktree(&known.path, &path, checkout)
            .map_err(git_error)?;
        // What was started in another one that was there says nothing of it.
        if let Err(error) = self.started_on.forget(&path) {
            log::warn!("{}", error.message);
        }
        // It goes last, also after those that nobody listed yet. It is there
        // whether this is written or not.
        let last = self.change_order(&known.name, |order| {
            add_unseen(order, &attached(&listed));
            order.retain(|other| *other != name);
            order.push(name.clone());
        });
        if let Err(error) = last {
            log::warn!("{}", error.message);
        }

        let setup = self.file_of(&known.name, &known.path, SETUP_SCRIPT);
        Ok(Entered {
            created: true,
            setup: setup.is_file().then_some(setup),
            place: Place {
                repository: known.name,
                root: known.path,
                worktree: name,
                path,
            },
        })
    }

    /// A name a new worktree of a repository could have. Nothing keeps it
    /// for whoever asked: it is one that nothing has at this moment.
    pub(crate) fn propose(&self, repository: &str) -> Result<String, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        self.new_name(&known, &listed, names::candidates(names::somewhere()))
    }

    /// A name for a new worktree: the first of `candidates` that no branch
    /// of the repository has and that nothing is called where its worktrees
    /// go.
    fn new_name(
        &self,
        known: &Known,
        listed: &[Worktree],
        candidates: impl Iterator<Item = String>,
    ) -> Result<String, ErrorReply> {
        let directory = self.worktrees_dir().join(&known.name);
        for name in candidates {
            let path = directory.join(&name);
            // What is left of a worktree that was not removed properly is
            // in the way too.
            if path.exists() || listed.iter().any(|worktree| same(&worktree.path, &path)) {
                continue;
            }
            if !self.git.has_branch(&known.path, &name).map_err(git_error)? {
                return Ok(name);
            }
        }
        Err(failed(format!(
            "no name is left for a new worktree of {}: ask for a branch by its name",
            known.name
        )))
    }

    /// What was committed in a worktree that the main working tree does not
    /// have. That is where a new worktree starts from, and so where its
    /// work goes back to.
    pub(crate) fn compare(&self, repository: &str, name: &str) -> Result<Comparison, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, name)?;
        let main = usable(&listed[0])?;
        // Without a commit on one side there is nothing to compare.
        if main.head.is_empty() || worktree.head.is_empty() {
            return Err(failed(format!(
                "{name} cannot be compared with the main working tree of {}: one of them has no \
                 commit",
                known.name
            )));
        }
        let ahead = self
            .git
            .commits_missing_from(&known.path, &main.head, &worktree.head)
            .map_err(git_error)?;
        Ok(Comparison {
            branch: worktree.branch.clone().unwrap_or_default(),
            base: main.branch.clone().unwrap_or_default(),
            ahead,
            ..Comparison::default()
        })
    }

    /// Takes note that the work of the worktree `directory` is in is ready
    /// to be merged, as it is committed now, with a few words on what was
    /// done. Refused when it could not be merged as it is: the reason says
    /// what to do, since it is an agent that most often reads it.
    ///
    /// Says too what becomes of its review (ADR 0058): one begins, or what
    /// was found holds, or there is none.
    pub(crate) fn mark_ready(
        &self,
        directory: &str,
        summary: &str,
        card: &Card,
        session: Option<SessionId>,
        reviewing: &Reviewing,
    ) -> Result<Readied, ErrorReply> {
        let _changing = self.changing();
        let (known, listed, index) = self.place_of(directory)?;
        let (main, worktree) = (usable(&listed[0])?, &listed[index]);
        if index == 0 {
            return Err(invalid(format!(
                "{} is the main working tree of {}: it is the work of the other worktrees that \
                 is merged, into this one",
                worktree.path.display(),
                known.name
            )));
        }
        let name = name_of(index, worktree);
        let Some(branch) = &worktree.branch else {
            return Err(failed(format!(
                "{name} is on no branch, as in the middle of a rebase: there is none to merge"
            )));
        };
        if self.git.has_changes(&worktree.path).map_err(git_error)? {
            return Err(failed(format!(
                "{name} holds changes that are not committed, or files that git does not track: \
                 commit what is part of the work, have git ignore the rest, and try again"
            )));
        }
        if main.head.is_empty() || worktree.head.is_empty() {
            return Err(failed(format!(
                "there is nothing to merge yet: {name} or the main working tree of {} has no \
                 commit",
                known.name
            )));
        }
        // What git can be given to merge, branch or not.
        let base = main.branch.as_deref().unwrap_or(&main.head);
        let (ahead, behind) = self.apart(main, worktree).map_err(git_error)?;
        if ahead == 0 {
            return Err(failed(format!(
                "{branch} has no commit that {base} does not have: there is nothing to merge"
            )));
        }
        if behind > 0 {
            let commits = match behind {
                1 => "1 commit".to_owned(),
                _ => format!("{behind} commits"),
            };
            return Err(failed(format!(
                "{base} has {commits} that {branch} does not have: merge {base} into {branch}, \
                 or rebase {branch} onto it, run the tests and try again"
            )));
        }
        let wants = known.review && reviewing.by_an_author && session.is_some();
        let said_before = self
            .ready
            .load()?
            .into_iter()
            .find(|mark| mark.path == worktree.path);
        // A card given before still says what the work is, when the agent
        // says that it is ready again without one (ADR 0059).
        let card = match (&said_before, card.is_empty()) {
            (Some(said), true) => said.card.clone(),
            _ => card.clone(),
        };
        let before = said_before.and_then(|mark| mark.review).filter(|_| wants);
        let next = wants.then(|| {
            let done = before
                .as_ref()
                .map(|before| self.done_since(worktree, before.read_last(), &main.head))
                .unwrap_or_default();
            let base = main.branch.as_deref().unwrap_or("the main branch");
            reviews::next(before.as_ref(), &reviewing.answers, done, base)
        });
        let (kept, plan) = match next {
            None => (None, None),
            Some(Next::Keep(mut kept)) => {
                // What the user agreed to ahead was that very commit.
                if kept.review.once_reviewed != worktree.head {
                    kept.review.once_reviewed.clear();
                    kept.agreed = None;
                }
                (Some(*kept), None)
            }
            Some(Next::Begin {
                round,
                since,
                earlier,
                resolution,
                unread,
            }) => {
                let kept = Kept {
                    review: Review {
                        step: ReviewStep::Running,
                        round,
                        head: worktree.head.clone(),
                        since_unix_ms: reviewing.now_unix_ms,
                        session: None,
                        verdict: None,
                        once_reviewed: String::new(),
                    },
                    author: session.clone(),
                    since,
                    earlier,
                    agreed: None,
                    resolution: resolution.map(|resolution| *resolution),
                    unread,
                };
                let plan = self.plan(&known, main, worktree, &name);
                (Some(kept), Some(plan))
            }
        };
        self.ready.set(Mark {
            path: worktree.path.clone(),
            head: worktree.head.clone(),
            summary: summary.to_owned(),
            session,
            review: kept.clone(),
            card,
        })?;
        Ok(Readied {
            comparison: Comparison {
                branch: branch.clone(),
                base: main.branch.clone().unwrap_or_default(),
                ahead,
                review: plan
                    .as_ref()
                    .map_or(0, |_| kept.as_ref().map_or(0, |kept| kept.review.round)),
                // Told by who knows of the questions.
                unanswered: Vec::new(),
            },
            path: worktree.path.clone(),
            head: worktree.head.clone(),
            kept,
            plan,
        })
    }

    /// What the author of a worktree did since the commit `read`: what it
    /// changed, and what it resolved by hand while it took the main working
    /// tree in (ADR 0058). What git cannot tell is taken for a change.
    fn done_since(&self, worktree: &Worktree, read: &str, main: &str) -> Since {
        if read == worktree.head {
            return Since::default();
        }
        let unknown = Since {
            changed: true,
            ..Since::default()
        };
        let path = &worktree.path;
        let Ok(made) = self.git.commits_after(path, &worktree.head, &[read, main]) else {
            return unknown;
        };
        let mut done = Since::default();
        for one in made {
            if one.parents.len() < 2 {
                done.changed = true;
                continue;
            }
            let Ok(files) = self.git.resolved_in(path, &one.commit) else {
                return unknown;
            };
            if !files.is_empty() {
                done.merges.push(one.commit);
                done.files.extend(files);
            }
        }
        done.files.sort_unstable();
        done.files.dedup();
        done
    }

    /// What a reviewer of the worktree `name` is to be told, besides what was
    /// asked and what is kept of earlier reviews.
    fn plan(&self, known: &Known, main: &Worktree, worktree: &Worktree, name: &str) -> Plan {
        let base = self
            .git
            .common_ancestor(&worktree.path, &main.head, &worktree.head)
            .ok()
            .flatten()
            .unwrap_or_else(|| main.head.clone());
        let commits = self
            .git
            .commit_messages(&worktree.path, &worktree.head, &[&main.head])
            .unwrap_or_default();
        // From the main working tree: a branch does not soften its own
        // review.
        let rules =
            std::fs::read_to_string(self.file_of(&known.name, &main.path, REVIEW_RULES)).ok();
        Plan {
            repository: known.name.clone(),
            worktree: name.to_owned(),
            branch: worktree.branch.clone().unwrap_or_default(),
            base_branch: main.branch.clone().unwrap_or_default(),
            head: worktree.head.clone(),
            base,
            main_head: main.head.clone(),
            commits,
            rules,
        }
    }

    /// What a reviewer is to be told of what an agent repaired in the folder
    /// of a merge, and what that agent did since the commit `read` of the
    /// last review. `None` when the repository has its work not reviewed.
    pub(crate) fn plan_of_repair(
        &self,
        merge: &Merge,
        read: Option<&str>,
    ) -> Option<(Plan, Since)> {
        let known = self.resolve(&merge.repository, None).ok()?;
        if !known.review {
            return None;
        }
        let commits = self
            .git
            .commit_messages(&merge.folder, &merge.tested, &[&merge.combined])
            .unwrap_or_default();
        let plan = Plan {
            repository: known.name.clone(),
            worktree: gypaete_proto::local::MERGING_FOLDER.to_owned(),
            branch: String::new(),
            base_branch: merge.branch.clone(),
            head: merge.tested.clone(),
            base: merge.combined.clone(),
            main_head: merge.combined.clone(),
            commits,
            rules: std::fs::read_to_string(merge.root.join(REVIEW_RULES)).ok(),
        };
        let done = Since {
            changed: read.is_none_or(|read| read != merge.tested),
            ..Since::default()
        };
        Some((plan, done))
    }

    /// Keeps where the review of the worktree at `path`, said to be ready at
    /// `head`, is. Returns whether it still was ready at that commit, and so
    /// whether it was kept.
    pub(crate) fn keep_review(
        &self,
        path: &Path,
        head: &str,
        kept: &Kept,
    ) -> Result<bool, ErrorReply> {
        self.ready.set_review(path, head, kept)
    }

    /// Why the review of the worktree at `path`, of the commit `head`, counts
    /// for nothing, if it does: git finds the worktree changed.
    pub(crate) fn changed_under_review(&self, path: &Path, head: &str) -> Option<String> {
        let listed = self.listed(path).ok()?;
        let worktree = listed.iter().find(|worktree| worktree.path == path);
        let Some(worktree) = worktree else {
            return Some("its worktree is gone".to_owned());
        };
        if worktree.head != head {
            return Some("the worktree is at another commit than the one it read".to_owned());
        }
        match self.git.has_changes(path) {
            Ok(false) => None,
            Ok(true) => Some("the worktree holds changes since it was read".to_owned()),
            Err(error) => Some(format!(
                "git cannot tell whether it changed: {}",
                Report(&error)
            )),
        }
    }

    /// Takes [`Self::mark_ready`] back.
    pub(crate) fn unmark_ready(&self, directory: &str) -> Result<(), ErrorReply> {
        let _changing = self.changing();
        let (_, listed, index) = self.place_of(directory)?;
        self.ready.forget(&listed[index].path)
    }

    /// The repository an absolute path is in, its worktrees, and which of
    /// them the path is in.
    fn place_of(&self, directory: &str) -> Result<(Known, Vec<Worktree>, usize), ErrorReply> {
        if !Path::new(directory).is_absolute() {
            return Err(invalid(format!("{directory:?} is not an absolute path")));
        }
        let known = self.resolve(directory, None)?;
        let listed = self.listed(&known.path)?;
        let (index, _) = around(&listed, Path::new(directory)).ok_or_else(|| {
            invalid(format!(
                "{directory} is in no working tree of {}",
                known.name
            ))
        })?;
        Ok((known, listed, index))
    }

    /// Gives the branch of a worktree another name. The worktree stays
    /// where it is, and what runs in it goes on: only the branch is
    /// renamed. Not for the main working tree, whose branch is the one the
    /// others start from.
    pub(crate) fn rename_branch(
        &self,
        repository: &str,
        name: &str,
        branch: &str,
    ) -> Result<(), ErrorReply> {
        let _changing = self.changing();
        let known = self.resolve(repository, None)?;
        if name.is_empty() {
            return Err(invalid(
                "the branch of the main working tree of a repository is not renamed from here",
            ));
        }
        if !self.git.is_branch_name(branch).map_err(git_error)? {
            return Err(invalid(format!(
                "{branch:?} cannot be the name of a branch"
            )));
        }
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, name)?;
        let Some(current) = &worktree.branch else {
            return Err(invalid(format!(
                "{name} is on no branch: there is none to rename"
            )));
        };
        if current == branch {
            return Ok(());
        }
        self.git
            .rename_branch(&known.path, current, branch)
            .map_err(git_error)
    }

    /// Brings what `main`, the main working tree, has checked out forward to
    /// the commit of a worktree that is ready, which must still be `head`.
    /// It is the state its tests ran on: no commit is made, and there is no
    /// conflict to resolve. When it is refused nothing changed.
    fn merge(
        &self,
        known: &Known,
        main: &Worktree,
        worktree: &Worktree,
        head: &str,
    ) -> Result<(), ErrorReply> {
        let name = name_of(1, worktree);
        if main.branch.is_none() {
            return Err(failed(format!(
                "{} is on no branch: there is none to merge into",
                main.path.display()
            )));
        }
        let ready = self.readiness(&known.name, main, worktree, &self.ready.load()?);
        if worktree.head != head || !ready.as_ref().is_some_and(Readiness::is_ready) {
            return Err(failed(format!(
                "{name} is not ready any more: it changed, or the main working tree did"
            )));
        }
        if !ready.as_ref().is_some_and(Readiness::is_up_to_date) {
            return Err(failed(format!(
                "the main working tree moved on since {name} was ready: it is merged once the two \
                 are put together and tested, as worktrees merged together are"
            )));
        }
        self.git.fast_forward(&main.path, head).map_err(|error| {
            let mut error = git_error(error);
            error.message.push_str(". Nothing was merged");
            error
        })
    }

    /// Notes that the user merged a worktree at `head` into the main branch,
    /// which was at `main`, and whether the rule that is tried would have let
    /// it go without them (ADR 0058), which is returned. Nothing depends on
    /// it: what goes wrong is only logged.
    pub(crate) fn note_merged(
        &self,
        repository: &str,
        worktree: &Worktree,
        main: &str,
        head: &str,
        how: How,
    ) -> bool {
        let noted = self.try_to_note_merged(repository, worktree, main, head, how);
        noted.unwrap_or_else(|error| {
            log::warn!("a merge was not noted for the dry run: {}", error.message);
            false
        })
    }

    fn try_to_note_merged(
        &self,
        repository: &str,
        worktree: &Worktree,
        main: &str,
        head: &str,
        how: How,
    ) -> Result<bool, ErrorReply> {
        let path = &worktree.path;
        let base = self.git.common_ancestor(path, main, head);
        let base = (base.map_err(git_error)?)
            .ok_or_else(|| failed("it has no commit in common with the main branch"))?;
        let changes = self
            .git
            .changes(path, &base, Against::Commit(head), usize::MAX)
            .map_err(git_error)?;
        let marks = self.marks()?;
        let mark = marks
            .iter()
            .find(|mark| mark.path == *path && mark.head == head);
        let review = mark
            .and_then(|mark| mark.review.as_ref())
            .map(|kept| &kept.review);
        // What only came from the main branch was read there.
        let unread = match review {
            Some(review) if review.head != head => {
                let since = self.git.commit_messages(path, head, &[&review.head, main]);
                !since.map_err(git_error)?.is_empty()
            }
            _ => false,
        };
        let kept_back = dry_run::needs_the_user(&changes, review, unread, how.asked);
        let would_go = kept_back.is_none();
        let merged = dry_run::Merged {
            at_unix_ms: crate::registry::now_ms(),
            repository,
            worktree: &name_of(1, worktree),
            base: &base,
            head,
            checked: how.checked,
            files: changes.files.len() as u64 + changes.left_out,
            reviews: review.map_or(0, |review| review.round),
            points_open: review.map_or(0, Review::points_open),
            kept_back,
        };
        dry_run::keep(&self.data_dir, &merged)?;
        Ok(would_go)
    }

    /// Deletes a worktree, unless there is a session in it that was not
    /// said to be one to close. When it is to be merged first, nothing is
    /// deleted unless it was.
    ///
    /// `running` tells what the daemon runs and what it is starting. It is
    /// asked once no other worktree can be created or removed: a session
    /// that is asked for the branch of this worktree meanwhile either waits
    /// for this removal to be over, and then creates the worktree anew, or
    /// is among those `running` tells of. It answers nothing when the
    /// daemon can no longer tell.
    ///
    /// `end` closes sessions, and returns once they are gone. It is only
    /// called when nothing is known to prevent the removal: nobody loses a
    /// session for a worktree that stays. It answers nothing either when
    /// the daemon can no longer do it.
    pub(crate) fn remove_worktree(
        &self,
        removal: Removal<'_>,
        running: impl FnOnce() -> Option<Running>,
        end: impl FnOnce(Vec<SessionId>) -> Option<()>,
    ) -> Result<(), ErrorReply> {
        let Removal {
            repository,
            name,
            merge,
            asked,
            was_merged,
            finished_at,
            force,
            close,
            delete_branch,
        } = removal;
        let _changing = self.changing();
        let known = self.resolve(repository, None)?;
        if name.is_empty() {
            return Err(invalid(
                "the main working tree of a repository is not removed",
            ));
        }
        let listed = self.listed(&known.path)?;
        let worktree = called(&listed, &known.name, name)?;

        let Some(Running { sessions, starting }) = running() else {
            return Err(failed(
                "the daemon is stopping: it can no longer tell what runs in the worktree",
            ));
        };
        let directory = real(&worktree.path);
        // A session that is being started is not among those that run yet.
        // It is on its way here if it was asked for the branch this
        // worktree has, whatever the repository it meant, or for a
        // directory of this worktree.
        let awaited = starting.iter().any(|pending| {
            (pending.branch.is_some() && pending.branch == worktree.branch)
                || real(Path::new(&pending.cwd)).starts_with(&directory)
        });
        if awaited {
            return Err(failed(format!(
                "a session is being started in {name}: ask again in a moment"
            )));
        }
        let (to_close, others): (Vec<&SessionInfo>, Vec<&SessionInfo>) = sessions
            .iter()
            .filter(|session| {
                (session.repository == known.name && session.worktree == name)
                    // One that was started there when the repository was
                    // not known yet says nothing of a worktree.
                    || real(Path::new(&session.cwd)).starts_with(&directory)
            })
            // Its reviewer goes with the merge: what it reads is merged or
            // left (ADR 0058).
            .partition(|session| {
                close.has(&session.id) || (merge.is_some() || was_merged) && session.is_reviewer()
            });
        let (stopped, running): (Vec<&SessionInfo>, Vec<&SessionInfo>) = others
            .into_iter()
            .filter(|session| session.exit.is_none())
            .partition(|session| session.stopped);
        let ids = |sessions: &[&SessionInfo]| -> Vec<String> {
            sessions
                .iter()
                .map(|session| session.id.to_string())
                .collect()
        };
        // A session that is stopped runs nothing, and is where its work
        // was: it would have nowhere to start again.
        match ids(&stopped).as_slice() {
            [] => {}
            [session] => {
                return Err(failed(format!(
                    "session {session} is stopped in {name}, and would start there again: close \
                     it first"
                )));
            }
            sessions => {
                return Err(failed(format!(
                    "sessions {} are stopped in {name}, and would start there again: close them \
                     first",
                    sessions.join(", ")
                )));
            }
        }
        let running = ids(&running);
        match running.as_slice() {
            [] => {}
            [session] => {
                return Err(failed(format!(
                    "session {session} still runs in {name}: close it first"
                )));
            }
            sessions => {
                return Err(failed(format!(
                    "sessions {} still run in {name}: close them first",
                    sessions.join(", ")
                )));
            }
        }

        let at_work = to_close.iter().any(|session| {
            session.exit.is_none()
                && !session.is_reviewer()
                && matches!(session.status, Status::Working | Status::Waiting)
        });
        if (merge.is_some() || was_merged || finished_at.is_some()) && at_work {
            return Err(failed(format!(
                "an agent is at work in {name}, or waits for you there: what it does would not \
                 be merged"
            )));
        }

        if let Some(head) = finished_at {
            let ours = to_close.iter().map(|session| &session.id).collect();
            self.refuse_unfinished(&known.name, &listed[0], worktree, head, &ours)?;
        }
        let closed = !to_close.is_empty();
        if closed || merge.is_some() {
            // What git would refuse is looked for first: its refusal would
            // come once the sessions are gone.
            if worktree.locked {
                return Err(failed(format!(
                    "{name} is locked: `git worktree unlock` allows it to be removed. Its \
                     sessions were left as they are"
                )));
            }
            if !force
                && !worktree.prunable
                && self.git.has_changes(&worktree.path).map_err(git_error)?
            {
                return Err(failed(format!(
                    "{name} holds changes that are not committed, or files that git does not \
                     track. Its sessions were left as they are"
                )));
            }
        }
        if let Some(head) = merge {
            let main = usable(&listed[0])?;
            if known.pull_requests {
                self.merge_pull_request(&known, main, worktree, head)?;
            } else {
                self.merge(&known, main, worktree, head)?;
            }
            let how = How {
                checked: false,
                asked,
            };
            self.note_merged(&known.name, worktree, &main.head, head, how);
        }
        // From here on it is merged, if it was to be: whoever asked is not
        // to think that nothing was done.
        let removed = self.delete(&known, worktree, force, to_close, end);
        removed.map_err(|mut error| {
            if merge.is_some() {
                error.message = format!("it is merged, but {}", error.message);
            }
            error
        })?;
        tear_down(
            &self.file_of(&known.name, &known.path, TEARDOWN_SCRIPT),
            &known.path,
            &worktree.path,
        );
        match &worktree.branch {
            Some(branch) if delete_branch => {
                self.git
                    .delete_branch(&known.path, branch)
                    .map_err(|error| {
                        let mut error = git_error(error);
                        error.message = format!(
                            "the rest is done, but the branch {branch} stays: {}",
                            error.message
                        );
                        error
                    })
            }
            _ => Ok(()),
        }
    }

    /// The end of [`Self::remove_worktree`], once nothing is known to
    /// prevent it.
    fn delete(
        &self,
        known: &Known,
        worktree: &Worktree,
        force: bool,
        to_close: Vec<&SessionInfo>,
        end: impl FnOnce(Vec<SessionId>) -> Option<()>,
    ) -> Result<(), ErrorReply> {
        let closed = !to_close.is_empty();
        if closed {
            let to_close = to_close.iter().map(|session| session.id.clone()).collect();
            if end(to_close).is_none() {
                return Err(failed(
                    "the daemon is stopping: it can no longer close the sessions of the worktree",
                ));
            }
        }

        self.git
            .remove_worktree(&known.path, &worktree.path, force)
            .map_err(|error| {
                let mut error = git_error(error);
                if closed {
                    error.message.push_str(". Its sessions were closed");
                }
                error
            })?;
        // It is gone whether this is written or not, and another worktree
        // in the same place would start from a commit of its own.
        self.pull_requests.forget(&worktree.path);
        if let Err(error) = self.ready.forget(&worktree.path) {
            log::warn!("{}", error.message);
        }
        if let Err(error) = self.started_on.forget(&worktree.path) {
            log::warn!("{}", error.message);
        }
        let gone = name_of(1, worktree);
        let forgotten = self.change_order(&known.name, |order| order.retain(|name| *name != gone));
        if let Err(error) = forgotten {
            log::warn!("{}", error.message);
        }
        // The directory of the repository's worktrees goes with the last of
        // them. It is only removed when empty, and only when it is ours.
        if let Some(parent) = worktree.path.parent()
            && (parent.starts_with(self.worktrees_dir()) || parent.starts_with(self.together_dir()))
        {
            let _ = std::fs::remove_dir(parent);
        }
        Ok(())
    }

    // ----------------------------------------------------------- The file

    /// Reads the list. A file that is not there is an empty list.
    pub(crate) fn load(&self) -> Result<Vec<Known>, ErrorReply> {
        let path = self.data_dir.join(FILE_NAME);
        let Some(text) = files::read(&path)? else {
            return Ok(Vec::new());
        };
        parse(&text).map_err(|reason| {
            failed(format!(
                "the list of repositories, {}, cannot be used: {reason}",
                path.display()
            ))
        })
    }

    /// Reads the list, changes it and writes it back, with nobody else
    /// doing the same in between: another daemon can share the directory.
    /// Nothing is written when `change` fails.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Vec<Known>) -> Result<T, ErrorReply>,
    ) -> Result<T, ErrorReply> {
        let _lock = files::lock(&self.data_dir, "repositories.lock")?;
        let mut known = self.load()?;
        let before = known.clone();
        let result = change(&mut known)?;
        if known != before {
            files::replace(&self.data_dir, FILE_NAME, &render(&known))?;
        }
        Ok(result)
    }
}

/// Runs the script of a repository, if it has one, that clears what is kept
/// for a worktree outside of it, as a directory of builds. The worktree is
/// gone already, and nobody waits for the script: it can have gigabytes to
/// delete. It is the script of the main working tree, as the one that sets
/// a worktree up is, or the one kept on this computer. That it failed is in the log.
fn tear_down(script: &Path, main: &Path, worktree: &Path) {
    let script = script.to_owned();
    if !script.is_file() {
        return;
    }
    let started = Command::new(&script)
        .current_dir(main)
        .env(REPOSITORY_VARIABLE, main)
        .env(WORKTREE_VARIABLE, worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // What it has to say goes where the daemon says things. It goes on
        // if the daemon ends meanwhile.
        .stderr(Stdio::inherit())
        .spawn();
    let worktree = worktree.display().to_string();
    match started {
        Ok(mut running) => {
            std::thread::spawn(move || match running.wait() {
                Ok(status) if status.success() => {}
                Ok(status) => log::warn!("{} for {worktree}: {status}", script.display()),
                Err(error) => log::warn!("{} for {worktree}: {error}", script.display()),
            });
        }
        Err(error) => log::warn!("cannot run {} for {worktree}: {error}", script.display()),
    }
}

fn parse(text: &str) -> Result<Vec<Known>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("it does not say which version it is")?;
    if version != FILE_VERSION {
        return Err(format!(
            "it is of version {version}, and this Gypaete reads version {FILE_VERSION}"
        ));
    }
    let entries = value
        .get("repositories")
        .and_then(Value::as_array)
        .ok_or("it holds no list of repositories")?;
    entries
        .iter()
        .map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| format!("a repository in it has no {key}"))
            };
            Ok(Known {
                name: text("name")?.to_owned(),
                path: PathBuf::from(text("path")?),
                // Not there in what was written before there was an order.
                // Without it they are listed all the same.
                order: entry
                    .get("worktrees")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect(),
                // On unless it was turned off.
                review: entry.get("review").and_then(Value::as_bool) != Some(false),
                pull_requests: entry.get("pull_requests").and_then(Value::as_bool) == Some(true),
                leaks: entry.get("leaks").and_then(Value::as_bool) != Some(false),
                // Not there in what was written before they were kept.
                first_commits: entry
                    .get("first_commits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|commit| commit.as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}

fn render(known: &[Known]) -> String {
    let repositories: Vec<Value> = known
        .iter()
        .map(|known| {
            json!({
                "name": known.name,
                "path": known.path.to_string_lossy(),
                "worktrees": known.order,
                "review": known.review,
                "pull_requests": known.pull_requests,
                "leaks": known.leaks,
                "first_commits": known.first_commits,
            })
        })
        .collect();
    let mut text = format!(
        "{:#}",
        json!({ "version": FILE_VERSION, "repositories": repositories })
    );
    text.push('\n');
    text
}

/// The main working tree of a repository, if it is one that can be known.
pub(crate) fn usable(main: &Worktree) -> Result<&Worktree, ErrorReply> {
    if main.bare {
        return Err(invalid(format!(
            "{} is a bare repository: it has no main working tree, and Gypaete needs one",
            main.path.display()
        )));
    }
    if main.path.to_str().is_none() {
        return Err(invalid(format!(
            "{} is not valid Unicode",
            main.path.display()
        )));
    }
    Ok(main)
}

/// What a worktree is called: the name of its directory, and nothing for
/// the main working tree, which git lists first.
pub(crate) fn name_of(index: usize, worktree: &Worktree) -> String {
    if index == 0 {
        return String::new();
    }
    worktree
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The names of the worktrees attached to a repository, in the order git
/// lists them.
fn attached(listed: &[Worktree]) -> Vec<String> {
    let named = listed.iter().enumerate().skip(1);
    named
        .map(|(index, worktree)| name_of(index, worktree))
        .collect()
}

/// Puts the names that `order` does not have at its end.
fn add_unseen(order: &mut Vec<String>, names: &[String]) {
    for name in names {
        if !order.contains(name) {
            order.push(name.clone());
        }
    }
}

/// The worktree `directory` is in, with its place among those git listed. A
/// worktree can be inside another: it is the innermost one.
fn around<'a>(listed: &'a [Worktree], directory: &Path) -> Option<(usize, &'a Worktree)> {
    let directory = real(directory);
    listed
        .iter()
        .enumerate()
        .filter(|(_, worktree)| directory.starts_with(real(&worktree.path)))
        .max_by_key(|(_, worktree)| worktree.path.components().count())
}

/// The worktree of `repository` that is called `name`, among those git
/// listed: the only one, since nothing else tells two of them apart.
pub(crate) fn called<'a>(
    listed: &'a [Worktree],
    repository: &str,
    name: &str,
) -> Result<&'a Worktree, ErrorReply> {
    let called: Vec<&Worktree> = listed
        .iter()
        .enumerate()
        .filter(|(index, worktree)| name_of(*index, worktree) == name)
        .map(|(_, worktree)| worktree)
        .collect();
    match called.as_slice() {
        [worktree] => Ok(*worktree),
        [] => Err(ErrorReply::new(
            ErrorCode::NotFound,
            format!("{repository} has no worktree called {name}"),
        )),
        several => {
            let paths: Vec<String> = several
                .iter()
                .map(|worktree| worktree.path.display().to_string())
                .collect();
            Err(invalid(format!(
                "{repository} has several worktrees called {name}: {}",
                paths.join(", ")
            )))
        }
    }
}

/// The directory of the worktree of a branch: the name of the branch, with
/// what a directory could not or should not be called replaced.
fn directory_name(branch: &str) -> String {
    branch
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

/// What a repository is called when no name is given: what a name can hold
/// of the name of its directory. `.nixos-config` gives `nixos-config`, and
/// `my site` gives `my-site`.
fn name_from(directory: &str) -> String {
    let name: String = directory_name(directory)
        .chars()
        .skip_while(|ch| !ch.is_alphanumeric())
        .take(NAME_CHARACTERS)
        .collect();
    if name.is_empty() {
        UNNAMED.to_owned()
    } else {
        name
    }
}

/// `wanted` if no repository is called that, else `wanted` with the first
/// number that makes a name none has: `app`, then `app-2`, `app-3`.
fn unused(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut name = wanted.to_owned();
    let mut number = 1_u32;
    while taken(&name) {
        number += 1;
        let suffix = format!("-{number}");
        let kept = NAME_CHARACTERS.saturating_sub(suffix.len());
        name = wanted.chars().take(kept).chain(suffix.chars()).collect();
    }
    name
}

/// Whether a repository can be called that: the name is typed on command
/// lines and is the name of a directory.
fn is_name(name: &str) -> bool {
    name.chars().count() <= NAME_CHARACTERS
        && name.chars().next().is_some_and(char::is_alphanumeric)
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// A path with its links followed, or as it is when it leads nowhere.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// Whether two paths lead to the same place.
fn same(left: &Path, right: &Path) -> bool {
    left == right || real(left) == real(right)
}

pub(crate) fn invalid(message: impl Into<String>) -> ErrorReply {
    ErrorReply::new(ErrorCode::Invalid, message)
}

pub(crate) fn failed(message: impl Into<String>) -> ErrorReply {
    ErrorReply::new(ErrorCode::Failed, message)
}

fn no_repository(name: &str) -> ErrorReply {
    ErrorReply::new(
        ErrorCode::NotFound,
        format!("no repository is called {name}"),
    )
}

pub(crate) fn git_error(error: GitError) -> ErrorReply {
    let code = match error {
        GitError::NotARepository { .. } => ErrorCode::Invalid,
        _ => ErrorCode::Failed,
    };
    ErrorReply::new(code, Report(&error).to_string())
}

#[cfg(test)]
mod tests {
    use gypaete_git::{
        Against, Change, Changes, Combined, Lines, Made, MergeCommit, Part, Published,
    };

    use super::*;

    /// Nothing here asks it anything.
    fn no_forge() -> Arc<dyn Forge> {
        Arc::new(gypaete_git::GhCli::new("/nowhere/gh"))
    }

    fn known(name: &str, path: &str) -> Known {
        Known {
            name: name.to_owned(),
            path: PathBuf::from(path),
            order: Vec::new(),
            review: true,
            pull_requests: false,
            leaks: true,
            first_commits: Vec::new(),
        }
    }

    #[test]
    fn the_list_survives_being_written_and_read() {
        let list = vec![
            Known {
                order: vec!["tarn".to_owned(), "fix".to_owned()],
                ..known("gypaete", "/home/someone/Code/gypaete")
            },
            known("site.v2", "/srv/the site/\"quoted\""),
        ];
        let text = render(&list);
        assert!(text.ends_with("}\n"));
        assert_eq!(parse(&text), Ok(list));
        assert_eq!(parse(&render(&[])), Ok(Vec::new()));
        // Written before the worktrees had an order.
        let before = r#"{"version": 1, "repositories": [{"name": "a", "path": "/a"}]}"#;
        assert_eq!(parse(before), Ok(vec![known("a", "/a")]));
    }

    #[test]
    fn a_file_this_version_cannot_read_is_refused_with_the_reason() {
        let refused = |text: &str| parse(text).expect_err("refused");
        assert_eq!(
            refused(r#"{"version": 2, "repositories": []}"#),
            "it is of version 2, and this Gypaete reads version 1"
        );
        assert_eq!(
            refused(r#"{"repositories": []}"#),
            "it does not say which version it is"
        );
        assert_eq!(
            refused(r#"{"version": 1}"#),
            "it holds no list of repositories"
        );
        assert_eq!(
            refused(r#"{"version": 1, "repositories": [{"name": "a"}]}"#),
            "a repository in it has no path"
        );
        assert_eq!(
            refused(r#"{"version": 1, "repositories": [{"name": "", "path": "/a"}]}"#),
            "a repository in it has no name"
        );
        assert!(refused("not json").contains("expected"));
    }

    #[test]
    fn a_branch_gives_its_name_to_a_directory() {
        assert_eq!(directory_name("fix-scroll"), "fix-scroll");
        assert_eq!(directory_name("feat/scroll"), "feat-scroll");
        assert_eq!(directory_name("v1.2_rc"), "v1.2_rc");
        assert_eq!(directory_name("été/d'avant"), "été-d-avant");
        assert_eq!(directory_name("a b@{c}"), "a-b--c-");
    }

    #[test]
    fn the_names_a_repository_can_have() {
        for name in ["gypaete", "site.v2", "my_repo-2", "été", "9lives"] {
            assert!(is_name(name), "{name:?}");
        }
        let long = "x".repeat(NAME_CHARACTERS + 1);
        for name in ["", ".git", "-x", "_x", "a b", "a/b", "/abs", "..", &long] {
            assert!(!is_name(name), "{name:?}");
        }
        assert!(is_name(&"x".repeat(NAME_CHARACTERS)));
    }

    #[test]
    fn a_directory_gives_its_name_to_a_repository() {
        for (directory, name) in [
            ("gypaete", "gypaete"),
            ("site.v2", "site.v2"),
            // What a name cannot start with is left out.
            (".nixos-config", "nixos-config"),
            ("..dot", "dot"),
            ("_private", "private"),
            ("-x", "x"),
            // What it cannot hold is replaced.
            ("my site", "my-site"),
            ("c++ (old)", "c----old-"),
            ("été", "été"),
            // Nothing is left of these.
            ("", UNNAMED),
            ("...", UNNAMED),
            ("@", UNNAMED),
        ] {
            assert_eq!(name_from(directory), name, "{directory:?}");
            assert!(is_name(&name_from(directory)), "{directory:?}");
        }
        let long = "é".repeat(NAME_CHARACTERS + 10);
        assert_eq!(name_from(&long), "é".repeat(NAME_CHARACTERS));
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let taken = |names: &'static [&'static str]| move |name: &str| names.contains(&name);
        assert_eq!(unused("app", taken(&[])), "app");
        assert_eq!(unused("app", taken(&["site"])), "app");
        assert_eq!(unused("app", taken(&["app"])), "app-2");
        assert_eq!(unused("app", taken(&["app", "app-2", "app-3"])), "app-4");
        // Still a name when the number does not fit after it.
        let long = "x".repeat(NAME_CHARACTERS);
        let numbered = unused(&long, |name| name == long);
        assert_eq!(numbered, format!("{}-2", "x".repeat(NAME_CHARACTERS - 2)));
        assert!(is_name(&numbered));
    }

    /// A git that knows one repository, `/code/app`, with one more worktree
    /// on the branch `fix`, and that notes what it is asked to remove.
    #[derive(Debug, Default)]
    struct FakeGit {
        removed: Mutex<Vec<PathBuf>>,
        /// The branch of each worktree that was added.
        added: Mutex<Vec<String>>,
        /// The branches there are. `None`: whatever is asked about is one.
        branches: Option<Vec<String>>,
        /// Whether every worktree holds work that is not committed.
        changed: bool,
    }

    impl Git for FakeGit {
        fn first_commits(&self, _: &Path) -> Result<Vec<String>, GitError> {
            Ok(vec!["first".to_owned()])
        }

        fn worktrees(&self, _: &Path) -> Result<Vec<Worktree>, GitError> {
            let worktree = |path: &str, branch: &str| Worktree {
                path: PathBuf::from(path),
                head: String::new(),
                branch: Some(branch.to_owned()),
                bare: false,
                locked: false,
                prunable: false,
            };
            Ok(vec![
                worktree("/code/app", "main"),
                worktree("/data/worktrees/app/fix", "fix"),
            ])
        }

        fn is_branch_name(&self, _: &str) -> Result<bool, GitError> {
            Ok(true)
        }

        fn has_branch(&self, _: &Path, name: &str) -> Result<bool, GitError> {
            Ok(self
                .branches
                .as_ref()
                .is_none_or(|branches| branches.iter().any(|branch| branch == name)))
        }

        fn add_worktree(&self, _: &Path, _: &Path, checkout: Checkout<'_>) -> Result<(), GitError> {
            let (Checkout::Branch(name)
            | Checkout::NewBranch { name, .. }
            | Checkout::Detached(name)) = checkout;
            self.added
                .lock()
                .expect("not poisoned")
                .push(name.to_owned());
            Ok(())
        }

        fn rename_branch(&self, _: &Path, _: &str, _: &str) -> Result<(), GitError> {
            Ok(())
        }

        fn delete_branch(&self, _: &Path, _: &str) -> Result<(), GitError> {
            Ok(())
        }

        fn remove_worktree(&self, _: &Path, path: &Path, _: bool) -> Result<(), GitError> {
            self.removed
                .lock()
                .expect("not poisoned")
                .push(path.to_owned());
            Ok(())
        }

        fn has_changes(&self, _: &Path) -> Result<bool, GitError> {
            Ok(self.changed)
        }

        fn commits_missing_from(&self, _: &Path, _: &str, _: &str) -> Result<u64, GitError> {
            Ok(0)
        }

        fn fast_forward(&self, _: &Path, _: &str) -> Result<(), GitError> {
            Ok(())
        }

        fn move_to(&self, _: &Path, _: &str) -> Result<(), GitError> {
            Ok(())
        }

        fn in_the_way(&self, _: &Path, _: &str) -> Result<(), GitError> {
            Ok(())
        }

        fn combine(&self, _: &Path, _: &str, _: &str) -> Result<Combined, GitError> {
            Ok(Combined::Conflict { files: Vec::new() })
        }

        fn commit_merge(&self, _: &Path, _: MergeCommit<'_>) -> Result<String, GitError> {
            Ok(String::new())
        }

        fn commits_after(&self, _: &Path, _: &str, _: &[&str]) -> Result<Vec<Made>, GitError> {
            Ok(Vec::new())
        }

        fn resolved_in(&self, _: &Path, _: &str) -> Result<Vec<String>, GitError> {
            Ok(Vec::new())
        }

        fn commit_messages(&self, _: &Path, _: &str, _: &[&str]) -> Result<Vec<String>, GitError> {
            Ok(Vec::new())
        }

        fn repair_worktrees(&self, _: &Path, _: &[PathBuf]) -> Result<(), GitError> {
            Ok(())
        }

        fn common_ancestor(&self, _: &Path, _: &str, _: &str) -> Result<Option<String>, GitError> {
            Ok(None)
        }

        fn changes(
            &self,
            _: &Path,
            _: &str,
            _: Against<'_>,
            _: usize,
        ) -> Result<Changes, GitError> {
            Ok(Changes::default())
        }

        fn changed_lines(
            &self,
            _: &Path,
            _: &str,
            _: Against<'_>,
            _: &Change,
            _: Part,
        ) -> Result<Lines, GitError> {
            Ok(Lines::default())
        }

        fn published(&self, _: &Path) -> Result<Vec<Published>, GitError> {
            Ok(Vec::new())
        }

        fn push(&self, _: &Path, _: &Published, _: Option<&str>) -> Result<(), GitError> {
            Ok(())
        }

        fn fetch(&self, _: &Path, _: bool) -> Result<bool, GitError> {
            Ok(false)
        }

        fn commit(&self, _: &Path, _: &[&Path], _: &str) -> Result<(), GitError> {
            Ok(())
        }
    }

    /// The worktree `name` of `app`, with the sessions to close for it.
    fn removal<'a>(name: &'a str, force: bool, close: &'a [SessionId]) -> Removal<'a> {
        Removal {
            repository: "app",
            name,
            merge: None,
            was_merged: false,
            finished_at: None,
            force,
            close: Closing::These(close),
            delete_branch: false,
            asked: false,
        }
    }

    #[test]
    fn a_worktree_nobody_named_takes_the_first_name_that_is_free() {
        let directory = std::env::temp_dir().join(format!("gyp-n-{}", std::process::id()));
        let names: Vec<String> = names::candidates(7).take(3).collect();
        // The first name is a branch already, and the second is what is
        // left of a worktree, where the worktrees go.
        let git = Arc::new(FakeGit {
            branches: Some(vec![names[0].clone()]),
            ..FakeGit::default()
        });
        let repositories = Repositories::new(
            Arc::clone(&git) as Arc<dyn Git>,
            no_forge(),
            directory.clone(),
            LeakTools::default(),
        );
        repositories
            .add("/code/app", "")
            .expect("the repository is added");
        std::fs::create_dir_all(repositories.worktrees_dir().join("app").join(&names[1]))
            .expect("create a directory");
        let unnamed = InWorktree {
            repository: "app".to_owned(),
            ..InWorktree::default()
        };

        let entered = repositories
            .enter_from(&unnamed, Path::new("/"), false, 7)
            .expect("a worktree is made");
        assert!(entered.created);
        assert_eq!(entered.place.worktree, names[2]);
        assert_eq!(
            entered.place.path,
            repositories.worktrees_dir().join("app").join(&names[2])
        );
        assert_eq!(*git.added.lock().expect("not poisoned"), [names[2].clone()]);

        // Every name is taken: it is said, and nothing is made.
        let all_taken = Arc::new(FakeGit::default());
        let full = Repositories::new(
            Arc::clone(&all_taken) as Arc<dyn Git>,
            no_forge(),
            directory.clone(),
            LeakTools::default(),
        );
        let refused = full
            .enter_from(&unnamed, Path::new("/"), false, 7)
            .expect_err("no name is left");
        assert_eq!(
            refused.message,
            "no name is left for a new worktree of app: ask for a branch by its name"
        );
        assert!(all_taken.added.lock().expect("not poisoned").is_empty());

        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A session that runs, and was told of no worktree.
    fn session(id: &str, cwd: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: String::new(),
            program: "sh".to_owned(),
            args: Vec::new(),
            cwd: cwd.to_owned(),
            created_unix_ms: 0,
            size: gypaete_term::GridSize::default(),
            title: String::new(),
            exit: None,
            pid: 0,
            agent: String::new(),
            status: gypaete_proto::Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    #[test]
    fn sessions_are_only_closed_for_a_worktree_that_can_be_removed() {
        let directory = std::env::temp_dir().join(format!("gyp-c-{}", std::process::id()));
        let removed = |git: &Arc<FakeGit>, close: &[SessionId], force: bool| {
            let repositories = Repositories::new(
                Arc::clone(git) as Arc<dyn Git>,
                no_forge(),
                directory.clone(),
                LeakTools::default(),
            );
            repositories
                .add("/code/app", "")
                .expect("the repository is known");
            let running = Running {
                sessions: vec![
                    session("7", "/data/worktrees/app/fix"),
                    SessionInfo {
                        stopped: true,
                        proposals: Vec::new(),
                        handovers: Vec::new(),
                        ..session("8", "/data/worktrees/app/fix/src")
                    },
                    session("9", "/code/app"),
                ],
                starting: Vec::new(),
            };
            let mut closed = Vec::new();
            let result = repositories.remove_worktree(
                removal("fix", force, close),
                || Some(running),
                |sessions| {
                    closed = sessions;
                    Some(())
                },
            );
            (result.map_err(|error| error.message), closed)
        };
        let [first, second, elsewhere] = ["7", "8", "9"].map(SessionId::new);

        // One of them was not agreed to: none is closed.
        let clean = Arc::new(FakeGit::default());
        assert_eq!(
            removed(&clean, std::slice::from_ref(&second), false),
            (
                Err("session 7 still runs in fix: close it first".to_owned()),
                Vec::new()
            )
        );
        // Git would refuse: none is closed either.
        let changed = Arc::new(FakeGit {
            changed: true,
            ..FakeGit::default()
        });
        let both = [first.clone(), second.clone()];
        assert_eq!(
            removed(&changed, &both, false),
            (
                Err(
                    "fix holds changes that are not committed, or files that git does not \
                     track. Its sessions were left as they are"
                        .to_owned()
                ),
                Vec::new()
            )
        );
        assert!(clean.removed.lock().expect("not poisoned").is_empty());
        assert!(changed.removed.lock().expect("not poisoned").is_empty());

        // Those of the worktree are closed, and no other, whatever is said.
        let named = [first.clone(), second.clone(), elsewhere];
        assert_eq!(
            removed(&clean, &named, false),
            (Ok(()), vec![first.clone(), second.clone()])
        );
        assert_eq!(clean.removed.lock().expect("not poisoned").len(), 1);
        assert_eq!(
            removed(&changed, &both, true),
            (Ok(()), vec![first, second])
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn what_was_in_a_directory_that_moved_is_in_the_new_one() {
        let moved = |path: &str| {
            moved(Path::new(path), Path::new("/code/app"), Path::new("/srv/x"))
                .map(|path| path.to_string_lossy().into_owned())
        };
        assert_eq!(moved("/code/app").as_deref(), Some("/srv/x"));
        assert_eq!(moved("/code/app/src/a").as_deref(), Some("/srv/x/src/a"));
        assert_eq!(moved("/code/apps"), None);
        assert_eq!(moved("/data/worktrees/app/fix"), None);
    }

    #[test]
    fn a_worktree_is_not_removed_under_a_session_that_runs_or_may_be_starting() {
        let directory = std::env::temp_dir().join(format!("gyp-r-{}", std::process::id()));
        let git = Arc::new(FakeGit::default());
        let repositories = Repositories::new(
            Arc::clone(&git) as Arc<dyn Git>,
            no_forge(),
            directory.clone(),
            LeakTools::default(),
        );
        repositories
            .add("/code/app", "")
            .expect("the repository is added");
        let refused = |running: Option<Running>| {
            repositories
                .remove_worktree(
                    removal("fix", true, &[]),
                    || running,
                    |_| panic!("nothing to close"),
                )
                .expect_err("the removal is refused")
                .message
        };

        // The daemon can no longer tell what runs.
        assert_eq!(
            refused(None),
            "the daemon is stopping: it can no longer tell what runs in the worktree"
        );
        // A session is being started for the branch of the worktree, or in
        // a directory of it: it is not there yet to say where it runs.
        let pending = |cwd: &str, branch: Option<&str>| Pending {
            cwd: cwd.to_owned(),
            branch: branch.map(str::to_owned),
            topic: String::new(),
        };
        for on_its_way in [
            pending("/code/app", Some("fix")),
            pending("/data/worktrees/app/fix/src", None),
        ] {
            assert_eq!(
                refused(Some(Running {
                    sessions: Vec::new(),
                    starting: vec![on_its_way],
                })),
                "a session is being started in fix: ask again in a moment"
            );
        }
        // A session runs there, though it was told of no worktree.
        let session = session("7", "/data/worktrees/app/fix/src");
        assert_eq!(
            refused(Some(Running {
                sessions: vec![session],
                starting: Vec::new(),
            })),
            "session 7 still runs in fix: close it first"
        );
        assert_eq!(
            *git.removed.lock().expect("not poisoned"),
            Vec::<PathBuf>::new()
        );

        // Nothing runs there, and what is being started goes elsewhere: git
        // is asked to remove it.
        let elsewhere = Running {
            sessions: Vec::new(),
            starting: vec![
                pending("/code/app", Some("main")),
                pending("/data/worktrees/app/fixes", None),
                pending("/code/app", None),
            ],
        };
        repositories
            .remove_worktree(
                removal("fix", false, &[]),
                || Some(elsewhere),
                |_| panic!("nothing to close"),
            )
            .expect("the worktree is removed");
        assert_eq!(
            *git.removed.lock().expect("not poisoned"),
            [PathBuf::from("/data/worktrees/app/fix")]
        );
        // What is not there is said before anybody is asked what runs.
        let missing = repositories
            .remove_worktree(
                removal("other", false, &[]),
                || panic!("nothing to ask"),
                |_| panic!("nothing to close"),
            )
            .expect_err("there is no such worktree");
        assert_eq!(missing.message, "app has no worktree called other");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_main_working_tree_has_no_name() {
        let worktree = Worktree {
            path: PathBuf::from("/data/worktrees/gypaete/fix-scroll"),
            head: String::new(),
            branch: None,
            bare: false,
            locked: false,
            prunable: false,
        };
        assert_eq!(name_of(0, &worktree), "");
        assert_eq!(name_of(1, &worktree), "fix-scroll");
    }
}
