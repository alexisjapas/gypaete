//! What is left in the worktrees, whoever worked in them: whether one is
//! finished, or was left unfinished, and whether somebody may still be at
//! work there.
//!
//! An agent that Gypaete did not start tells it nothing. What can be seen is
//! looked at when the worktrees are listed and again when one is removed, and
//! never in between: the programs whose folder is the worktree, and when
//! something last changed there. An agent that works in a worktree from
//! another folder is only seen by what it runs and what it changes.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gypaete_git::{GitError, Worktree};
use gypaete_proto::local::SESSION_VARIABLE;
use gypaete_proto::{
    ErrorReply, ProgramThere, PullRequestState, Readiness, Remains, SessionId, WorktreeInfo,
};

use crate::launcher::Report;
use crate::repositories::{Repositories, failed, git_error};

/// How long nothing has to change in a worktree for it to be taken that
/// nobody is at work there: longer than an agent thinks between two steps.
const QUIET: Duration = Duration::from_mins(15);

/// How many worktrees are looked at at once.
const AT_ONCE: usize = 8;

/// The processes of this computer.
const PROCESSES: &str = "/proc";

impl Repositories {
    /// Fills in what is left in each of the worktrees of a repository.
    /// `listed` is what git told, the main working tree first.
    pub(crate) fn tell_remains(&self, listed: &[Worktree], described: &mut [WorktreeInfo]) {
        let Some((main, others)) = listed.split_first() else {
            return;
        };
        let mut to_look_at: Vec<(&Worktree, &mut WorktreeInfo)> = described
            .iter_mut()
            .filter(|info| !info.name.is_empty() && info.together.is_none())
            .filter_map(|info| {
                let mut others = others.iter();
                let worktree = others.find(|other| other.path == Path::new(&info.path))?;
                Some((worktree, info))
            })
            .collect();
        for some in to_look_at.chunks_mut(AT_ONCE) {
            thread::scope(|scope| {
                for (worktree, info) in some {
                    scope.spawn(|| {
                        info.remains = self
                            .remains(main, worktree, info.readiness.as_ref())
                            .unwrap_or_else(|error| {
                                log::warn!(
                                    "cannot tell what is left in {}: {}",
                                    worktree.path.display(),
                                    Report(&error)
                                );
                                None
                            });
                    });
                }
            });
        }
        to_look_at.retain(|(_, info)| info.remains.is_some());
        let paths: Vec<&Path> = to_look_at
            .iter()
            .map(|(worktree, _)| worktree.path.as_path())
            .collect();
        let there = programs_in(Path::new(PROCESSES), &paths);
        for (at, (_, info)) in to_look_at.into_iter().enumerate() {
            match &there {
                Some(there) => {
                    if let Some(remains) = &mut info.remains {
                        remains.programs.clone_from(&there[at]);
                    }
                }
                // Nothing is said of a worktree where somebody may be.
                None => info.remains = None,
            }
        }
    }

    /// What is left in a worktree, without what runs there. `None` where
    /// nothing was done yet, and where what was done is neither there nor in
    /// `main`.
    fn remains(
        &self,
        main: &Worktree,
        worktree: &Worktree,
        readiness: Option<&Readiness>,
    ) -> Result<Option<Remains>, GitError> {
        if worktree.locked
            || worktree.prunable
            || worktree.branch.is_none()
            || worktree.head.is_empty()
            || main.head.is_empty()
        {
            return Ok(None);
        }
        let missing = |commit: &str| {
            self.git
                .commits_missing_from(&main.path, &main.head, commit)
        };
        let traces = self.git.traces(&worktree.path)?;
        // A forge can merge with commits of its own.
        let merged_there = self.pull_requests.of(worktree).is_some_and(|pull_request| {
            pull_request.state == PullRequestState::Merged
                && pull_request.head == worktree.head
                && main.branch.as_deref() == Some(pull_request.base.as_str())
        });
        let commits = if merged_there {
            0
        } else {
            missing(&worktree.head)?
        };
        if commits == 0 && traces.changed == 0 && !merged_there {
            match &traces.made {
                None => return Ok(None),
                // Its branch went elsewhere, and only git's log has it.
                Some(made) if *made != worktree.head && missing(made)? > 0 => return Ok(None),
                Some(_) => {}
            }
        }
        // Whoever worked there said that it was done.
        let said = readiness.is_some_and(Readiness::is_merged);
        Ok(Some(Remains {
            commits,
            files: traces.changed,
            changed_unix_ms: traces.touched.map_or(0, unix_ms),
            lately: !said && traces.touched.is_none_or(is_lately),
            programs: Vec::new(),
        }))
    }

    /// Refuses a worktree that is not finished with the commit `head`, or
    /// where somebody is seen at work but for the sessions `ours`.
    pub(crate) fn refuse_unfinished(
        &self,
        repository: &str,
        main: &Worktree,
        worktree: &Worktree,
        head: &str,
        ours: &HashSet<&SessionId>,
    ) -> Result<(), ErrorReply> {
        let name = crate::repositories::name_of(1, worktree);
        let refused = |why: &str| Err(failed(format!("{name} is left as it is: {why}")));
        if worktree.head != head {
            return refused("it has another commit than the one that was finished");
        }
        let readiness = self.readiness(repository, main, worktree, &self.marks()?);
        let remains = self
            .remains(main, worktree, readiness.as_ref())
            .map_err(git_error)?;
        let Some(remains) = remains else {
            return refused("it cannot be told that what was done there is merged");
        };
        if remains.files > 0 {
            return refused("it holds work that is not committed");
        }
        if remains.commits > 0 {
            return refused("it holds commits that are not merged");
        }
        if remains.lately {
            return refused("something changed there a moment ago");
        }
        let Some(mut there) = programs_in(Path::new(PROCESSES), &[&worktree.path]) else {
            return refused("it cannot be told what runs there");
        };
        let mut others = there.remove(0).into_iter().filter(|program| {
            let session = program.session.as_ref();
            session.is_none_or(|session| !ours.contains(session))
        });
        match others.next() {
            Some(program) => refused(&format!("{} runs there", program.name)),
            None => Ok(()),
        }
    }
}

fn unix_ms(moment: SystemTime) -> u64 {
    moment
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// Whether it was too short a while ago. So is what a clock that was changed
/// puts later than now.
fn is_lately(moment: SystemTime) -> bool {
    moment.elapsed().is_ok_and(|ago| ago < QUIET) || moment > SystemTime::now()
}

/// The programs of the user that run in each of these folders. `None` when
/// this computer does not tell. What the daemon itself runs there is left
/// out, and so is what ends meanwhile.
fn programs_in(processes: &Path, folders: &[&Path]) -> Option<Vec<Vec<ProgramThere>>> {
    let mut there = vec![Vec::new(); folders.len()];
    if folders.is_empty() {
        return Some(there);
    }
    // Where a process is never goes through a link.
    let real: Vec<PathBuf> = folders
        .iter()
        .map(|folder| folder.canonicalize().unwrap_or_else(|_| folder.into()))
        .collect();
    let mut is_told = false;
    for process in std::fs::read_dir(processes).ok()?.flatten() {
        // Those of other users cannot be read.
        let Ok(at) = std::fs::read_link(process.path().join("cwd")) else {
            continue;
        };
        is_told = true;
        // A worktree can be inside another: it is in the innermost one.
        let inside = real.iter().enumerate();
        let inside = inside.filter(|(_, folder)| at.starts_with(folder));
        let Some((place, _)) = inside.max_by_key(|(_, folder)| folder.components().count()) else {
            continue;
        };
        let Some(program) = program(&process.path()) else {
            continue;
        };
        if !there[place].contains(&program) {
            there[place].push(program);
        }
    }
    // This very process has a folder, so that one is always read.
    is_told.then_some(there)
}

fn program(process: &Path) -> Option<ProgramThere> {
    let name = std::fs::read_to_string(process.join("comm")).ok()?;
    // What it was started with cannot always be read: it is then one that
    // nobody started from here.
    let environment = std::fs::read(process.join("environ")).unwrap_or_default();
    let session = environment.split(|byte| *byte == 0).find_map(|variable| {
        let variable = std::str::from_utf8(variable).ok()?;
        variable.strip_prefix(SESSION_VARIABLE)?.strip_prefix('=')
    });
    if session.is_none() && is_ours(process) {
        return None;
    }
    Some(ProgramThere {
        name: plain_name(name.trim()).to_owned(),
        session: session.filter(|id| !id.is_empty()).map(SessionId::new),
    })
}

/// Whether the daemon started it: git, which looks at the worktree.
fn is_ours(process: &Path) -> bool {
    let status = std::fs::read_to_string(process.join("status")).unwrap_or_default();
    let parent = status.lines().find_map(|line| line.strip_prefix("PPid:"));
    parent.and_then(|parent| parent.trim().parse().ok()) == Some(std::process::id())
}

/// The name of a program without what Nix adds to one that it wraps. The
/// system cuts it to fifteen characters.
fn plain_name(name: &str) -> &str {
    let Some(inner) = name.strip_prefix('.') else {
        return name;
    };
    let wrapped = inner.find("-wrap").unwrap_or(inner.len());
    if wrapped == 0 {
        name
    } else {
        &inner[..wrapped]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapped_program_has_its_plain_name() {
        assert_eq!(plain_name(".claude-wrapped"), "claude");
        assert_eq!(plain_name(".rust-analyzer-"), "rust-analyzer-");
        assert_eq!(plain_name("cargo"), "cargo");
        assert_eq!(plain_name("."), ".");
    }

    #[test]
    fn a_moment_is_late_enough_after_a_quarter_of_an_hour() {
        let now = SystemTime::now();
        assert!(is_lately(now));
        assert!(is_lately(now + Duration::from_hours(1)));
        assert!(!is_lately(now - QUIET - Duration::from_secs(1)));
    }

    #[test]
    fn where_processes_cannot_be_read_nothing_is_told() {
        let nowhere = Path::new("/nowhere/at/all");
        assert_eq!(programs_in(nowhere, &[Path::new("/")]), None);
        assert_eq!(programs_in(nowhere, &[]), Some(Vec::new()));
    }
}
