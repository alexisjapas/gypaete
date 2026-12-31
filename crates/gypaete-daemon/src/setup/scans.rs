//! What looked for passwords and keys in what is committed.
//!
//! Nothing does in this build. What will joins the page here: it says for
//! each of the two lines the state it is in and what was found, in a
//! sentence, and the rest of the page does not change.

use gypaete_git::Worktree;
use gypaete_proto::SetupState;

/// What a scan says of itself; `None` when there is none in this build.
pub(super) type Scan = Option<(SetupState, String)>;

#[derive(Clone, Debug, Default)]
pub(super) struct Scans {
    /// What is about to be committed is looked at.
    pub(super) new_commits: Scan,
    /// All that was committed before was looked at.
    pub(super) history: Scan,
}

pub(super) fn of(_main: &Worktree) -> Scans {
    Scans::default()
}
