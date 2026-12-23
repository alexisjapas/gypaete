//! The menus of the list: what can be started from a line of it, and what
//! can be ended there.
//!
//! What ends or removes something is only in the menu of a right click,
//! never on the line itself, and asks before it does anything that cannot
//! be taken back. This is what the menus hold, with nothing of the window in
//! it.

use gypaete_client::{SessionId, WorktreeInfo};

/// Something a menu offers. Places are named rather than numbered: the list
/// can change while a menu is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Starts a shell outside of the repositories.
    NewSession,
    /// Starts a shell in a worktree.
    NewSessionIn {
        repository: String,
        worktree: String,
    },
    /// Asks for a branch of a repository, and for what to start in its
    /// worktree.
    NewTask { repository: String },
    /// Closes a session, after a question if its program still runs.
    CloseSession(SessionId),
    /// Removes a worktree, after a question.
    RemoveWorktree {
        repository: String,
        worktree: String,
    },
    /// Forgets a repository, after a question.
    ForgetRepository { repository: String },
}

impl Action {
    /// What the menu calls it. An ellipsis says that something is asked
    /// next.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::NewSession | Self::NewSessionIn { .. } => "New session",
            Self::NewTask { .. } => "New task in a worktree…",
            Self::CloseSession(_) => "Close session",
            Self::RemoveWorktree { .. } => "Remove worktree…",
            Self::ForgetRepository { .. } => "Forget repository…",
        }
    }

    /// Whether it ends or removes something: set apart from the rest.
    pub(crate) fn takes_away(&self) -> bool {
        match self {
            Self::NewSession | Self::NewSessionIn { .. } | Self::NewTask { .. } => false,
            Self::CloseSession(_) | Self::RemoveWorktree { .. } | Self::ForgetRepository { .. } => {
                true
            }
        }
    }
}

/// What can be started from the line of a worktree: a session there and,
/// from the line of the repository itself, a task in another worktree.
pub(crate) fn to_start(worktree: &WorktreeInfo) -> Vec<Action> {
    let mut actions = vec![Action::NewSessionIn {
        repository: worktree.repository.clone(),
        worktree: worktree.name.clone(),
    }];
    if worktree.name.is_empty() {
        actions.push(Action::NewTask {
            repository: worktree.repository.clone(),
        });
    }
    actions
}

/// Everything that can be done from the line of a worktree. The main
/// working tree of a repository is not one that is removed: there, it is the
/// repository that is forgotten.
pub(crate) fn of_worktree(worktree: &WorktreeInfo) -> Vec<Action> {
    let mut actions = to_start(worktree);
    let repository = worktree.repository.clone();
    actions.push(if worktree.name.is_empty() {
        Action::ForgetRepository { repository }
    } else {
        Action::RemoveWorktree {
            repository,
            worktree: worktree.name.clone(),
        }
    });
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(actions: &[Action]) -> Vec<&'static str> {
        actions.iter().map(Action::label).collect()
    }

    #[test]
    fn a_task_is_started_from_a_repository_and_not_from_one_of_its_worktrees() {
        let main = WorktreeInfo {
            repository: "app".to_owned(),
            ..WorktreeInfo::default()
        };
        let fix = WorktreeInfo {
            name: "fix".to_owned(),
            ..main.clone()
        };
        assert_eq!(
            labels(&to_start(&main)),
            ["New session", "New task in a worktree…"]
        );
        assert_eq!(labels(&to_start(&fix)), ["New session"]);
        assert_eq!(
            labels(&of_worktree(&main)),
            [
                "New session",
                "New task in a worktree…",
                "Forget repository…"
            ]
        );
        assert_eq!(
            labels(&of_worktree(&fix)),
            ["New session", "Remove worktree…"]
        );
        // What a `+` opens takes nothing away.
        assert!(!to_start(&main).iter().any(Action::takes_away));
        assert!(!to_start(&fix).iter().any(Action::takes_away));
    }
}
