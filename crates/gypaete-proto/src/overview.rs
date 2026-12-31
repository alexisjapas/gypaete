//! A repository at a glance, as the daemon tells it (ADR 0065): what its
//! page shows that is not told with the worktrees, the sessions and what
//! waits for the user.

use crate::wire;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    /// The name of the repository.
    pub repository: String,
    /// The branch the main working tree has checked out; empty when it is on
    /// none.
    pub branch: String,
    /// How many commits lead to what the main working tree has checked out.
    pub commits: u64,
    /// How many commits of the local branches were made each day, the last
    /// one being today where the daemon is.
    pub days: Vec<u32>,
    /// The local branches, the one committed to last first. That of the main
    /// working tree is one of them.
    pub branches: Vec<BranchOverview>,
    /// How many others there are.
    pub left_out: u64,
    /// `None` when there is none that can be read.
    pub readme: Option<Readme>,
    /// The files of its topics (ADR 0066); `None` from a daemon that does
    /// not read them.
    pub topics: Option<TopicFiles>,
}

/// The files of the topics of a repository, as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopicFiles {
    /// Those of one topic follow each other, that of main first.
    pub files: Vec<TopicFile>,
    /// How many others are not told: too many, too long, or not text.
    pub left_out: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopicFile {
    /// What the topic is called.
    pub name: String,
    /// The branch whose file it is; empty for the main working tree.
    pub branch: String,
    pub text: String,
}

/// A local branch, next to what the main working tree has checked out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchOverview {
    pub name: String,
    /// When its last commit was made, in seconds since the Unix epoch.
    pub committed_at: i64,
    /// The first line of the message of that commit.
    pub subject: String,
    /// How far it is from the main working tree; `None` when that is not
    /// known, as while that one has no commit.
    pub apart: Option<Apart>,
    /// The worktree that has it checked out, by its name: empty for the main
    /// working tree. `None` when none has.
    pub worktree: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Apart {
    /// How many commits the branch has that the main working tree does not.
    pub ahead: u64,
    /// How many the main working tree has that it does not.
    pub behind: u64,
}

impl BranchOverview {
    /// Whether the main working tree is known to have all of it.
    pub fn is_merged(&self) -> bool {
        self.apart.is_some_and(|apart| apart.ahead == 0)
    }
}

/// The README of a repository, as it is in its main working tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readme {
    /// The name of its file.
    pub name: String,
    pub text: String,
    /// There is more of it than what is told.
    pub cut: bool,
}

pub(crate) fn overview_to_wire(overview: &Overview) -> wire::Overview {
    let branch = |branch: &BranchOverview| wire::BranchOverview {
        name: branch.name.clone(),
        committed_at: branch.committed_at,
        subject: branch.subject.clone(),
        ahead: branch.apart.unwrap_or_default().ahead,
        behind: branch.apart.unwrap_or_default().behind,
        apart_unknown: branch.apart.is_none(),
        checked_out: branch.worktree.is_some(),
        worktree: branch.worktree.clone().unwrap_or_default(),
    };
    wire::Overview {
        repository: overview.repository.clone(),
        branch: overview.branch.clone(),
        commits: overview.commits,
        days: overview.days.clone(),
        branches: overview.branches.iter().map(branch).collect(),
        left_out: overview.left_out,
        readme: overview.readme.as_ref().map(|readme| wire::Readme {
            name: readme.name.clone(),
            text: readme.text.clone(),
            cut: readme.cut,
        }),
        topics: overview.topics.as_ref().map(|topics| wire::TopicFiles {
            files: topics
                .files
                .iter()
                .map(|file| wire::TopicFile {
                    name: file.name.clone(),
                    branch: file.branch.clone(),
                    text: file.text.clone(),
                })
                .collect(),
            left_out: topics.left_out,
        }),
    }
}

pub(crate) fn overview_from_wire(overview: wire::Overview) -> Overview {
    let branch = |branch: wire::BranchOverview| BranchOverview {
        name: branch.name,
        committed_at: branch.committed_at,
        subject: branch.subject,
        apart: (!branch.apart_unknown).then_some(Apart {
            ahead: branch.ahead,
            behind: branch.behind,
        }),
        worktree: branch.checked_out.then_some(branch.worktree),
    };
    Overview {
        repository: overview.repository,
        branch: overview.branch,
        commits: overview.commits,
        days: overview.days,
        branches: overview.branches.into_iter().map(branch).collect(),
        left_out: overview.left_out,
        readme: overview.readme.map(|readme| Readme {
            name: readme.name,
            text: readme.text,
            cut: readme.cut,
        }),
        topics: overview.topics.map(|topics| TopicFiles {
            files: topics
                .files
                .into_iter()
                .map(|file| TopicFile {
                    name: file.name,
                    branch: file.branch,
                    text: file.text,
                })
                .collect(),
            left_out: topics.left_out,
        }),
    }
}
