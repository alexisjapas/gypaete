//! The menus of the window: what can be started from a line of the list
//! or from the tabs, and what can be ended there.
//!
//! What ends or removes something is only in the menu of a right click,
//! never on the line itself, and asks before it does anything that cannot
//! be taken back. This is what the menus hold, with nothing of the window in
//! it.

use gypaete_client::{AgentInfo, SessionId, UpdateStep, WorktreeInfo};

use crate::computers;
use crate::places::Place;
use crate::status::commits_in_words;
use crate::voices::Voices;

/// What a new tab runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Runs {
    /// The shell of the user.
    Terminal,
    /// An agent, started by its program.
    Agent {
        /// What the agent is called for a person to read.
        label: String,
        program: String,
    },
}

impl Runs {
    pub(crate) fn agent(agent: &AgentInfo) -> Self {
        Self::Agent {
            label: agent.label.clone(),
            program: agent.program.clone(),
        }
    }

    /// The program and its arguments; nothing for the shell.
    pub(crate) fn program(&self) -> Vec<String> {
        match self {
            Self::Terminal => Vec::new(),
            Self::Agent { program, .. } => vec![program.clone()],
        }
    }

    /// The same, for an agent that is asked something as it starts. Nothing in
    /// what it is asked is read as an option.
    pub(crate) fn asking(&self, request: &str) -> Vec<String> {
        let mut program = self.program();
        if !program.is_empty() && !request.is_empty() {
            program.extend(["--".to_owned(), request.to_owned()]);
        }
        program
    }
}

/// Something a menu offers. Places are named rather than numbered: the list
/// can change while a menu is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Opens a tab in a place.
    NewTab {
        place: Place,
        runs: Runs,
    },
    /// Asks what to call a new worktree of a repository, and opens a tab
    /// there.
    NewWorktree {
        repository: String,
        runs: Runs,
    },
    /// Shows what changed in a place.
    ShowChanges(Place),
    /// Sends the branch of a place to its remote.
    Push {
        place: Place,
        /// What the remote is called, and how many commits it lacks: none
        /// when it does not have the branch.
        remote: String,
        commits: u64,
    },
    /// Brings a place forward to what its remote has.
    Pull {
        place: Place,
        remote: String,
        commits: u64,
    },
    /// Joins the main branch a paired computer has into the one of a main
    /// working tree, or brings that one forward to it.
    JoinMain {
        place: Place,
        /// The name its computer gives the other one.
        computer: String,
        /// Each has commits the other lacks.
        parted: bool,
    },
    /// Asks the remotes of the repository of a place what they have.
    Fetch(Place),
    /// Asks for a branch of a repository, and for what to start in its
    /// worktree.
    NewTask {
        repository: String,
    },
    /// Says that the work of a worktree is ready to be merged, or that it is
    /// not any more. Nothing is merged.
    MarkReady {
        /// What the line of the worktree is called.
        name: String,
        /// Its repository, whose computer it is on.
        repository: String,
        /// The worktree itself.
        path: String,
        ready: bool,
    },
    /// Has the agent of a worktree that was ready, and that is late, asked
    /// to take in what was merged.
    AskToUpdate {
        repository: String,
        worktree: String,
    },
    /// Leaves a worktree out of those whose agents are asked that one after
    /// the other, or stops it for all those of the repository when
    /// `worktree` is empty.
    LeaveOut {
        repository: String,
        worktree: String,
    },
    /// Asks what to call the branch of a worktree.
    RenameBranch {
        repository: String,
        worktree: String,
        /// What it is called now.
        branch: String,
    },
    /// Takes a terminal off the page it shares, to a page of its own just
    /// after it.
    OwnPage(SessionId),
    /// Closes a tab, after a question if its program still runs.
    CloseSession(SessionId),
    /// Closes a page with all of its terminals, after a question if a
    /// program still runs there.
    ClosePage(SessionId),
    /// Asks to merge a worktree while a second agent still reads it, which
    /// stops that agent (ADR 0064).
    MergeWithoutWaiting(Place),
    /// Agrees to merge a worktree by itself once its review ends well, or
    /// takes that back (ADR 0064).
    MergeOnceReviewed {
        place: Place,
        on: bool,
    },
    /// Removes a worktree, after a question.
    RemoveWorktree {
        repository: String,
        worktree: String,
    },
    /// Gives the answer to a question to the agent of a session.
    GiveAnswer {
        question: u64,
        session: SessionId,
        label: String,
    },
    /// Puts a question away without an answer. It can be brought back.
    PutAway(u64),
    BringBack(u64),
    /// Asks for the folder a repository is in, now that it is no longer
    /// where it was.
    FindRepository {
        repository: String,
    },
    /// Forgets a repository, after a question.
    ForgetRepository {
        repository: String,
    },
    /// Refuses a paired computer, both ways, until it is connected again
    /// (ADR 0062); or connects it again.
    DisconnectComputer {
        name: String,
        disconnected: bool,
    },
    /// Forgets a paired computer, after a question (ADR 0051).
    ForgetComputer(String),
    /// Takes a model that writes what is said away from this computer, after
    /// a question (ADR 0069).
    RemoveVoice {
        name: String,
        title: String,
    },
    /// Forgets what is put right when it was heard wrong (ADR 0069): one by
    /// what was heard, or all of them after a question.
    ForgetCorrection(Option<String>),
    /// Shows the pull request of a worktree, or what opening one would send
    /// (ADR 0065).
    ShowPullRequest(Place),
    /// Has the work of the worktrees of a repository merged by pull request
    /// (ADR 0065), or on this computer.
    SetPullRequests {
        repository: String,
        on: bool,
    },
    /// Has the work of the worktrees of a repository reviewed when it is
    /// ready, by an agent that did not write it (ADR 0058), or not.
    SetReview {
        repository: String,
        on: bool,
    },
    /// Shows what marking a version of a repository would do. Nothing is
    /// marked before the user agrees to it.
    NewVersion {
        repository: String,
    },
    /// Has the agent of a session go on in its terminal, or without it, as
    /// a conversation that the window draws.
    Switch {
        session: SessionId,
        conversation: bool,
    },
    /// Has what a merge or a push of a repository would add looked at for
    /// what should not leave the computer, or not.
    SetLeaks {
        repository: String,
        on: bool,
    },
}

impl Action {
    /// What the menu calls it.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::NewTab { place, runs } => {
                let what = match runs {
                    Runs::Terminal => "Terminal",
                    Runs::Agent { label, .. } => label,
                };
                match computers::computer_of(&place.repository) {
                    Some(computer) => format!("{what} on {computer}"),
                    None => what.to_owned(),
                }
            }
            Self::NewWorktree { repository, runs } => {
                let with = match runs {
                    Runs::Terminal => "New worktree with a terminal".to_owned(),
                    Runs::Agent { label, .. } => format!("New worktree with {label}"),
                };
                match computers::computer_of(repository) {
                    Some(computer) => format!("{with} on {computer}"),
                    None => with,
                }
            }
            Self::GiveAnswer { label, .. } => label.clone(),
            Self::PutAway(_) => "Put away without an answer".to_owned(),
            Self::BringBack(_) => "Bring it back".to_owned(),
            Self::ShowChanges(_) => "Show changes".to_owned(),
            Self::Push {
                remote, commits: 0, ..
            } => format!("Push the branch to {remote}"),
            Self::Push {
                remote, commits, ..
            } => format!("Push {} to {remote}", commits_in_words(*commits)),
            Self::Pull {
                remote, commits, ..
            } => format!("Pull {} from {remote}", commits_in_words(*commits)),
            Self::JoinMain {
                computer,
                parted: true,
                ..
            } => format!("Join with {computer}"),
            Self::JoinMain { computer, .. } => format!("Bring forward to {computer}"),
            Self::Fetch(_) => "Fetch".to_owned(),
            Self::NewTask { .. } => "New task in a worktree".to_owned(),
            Self::MarkReady { ready: true, .. } => "Mark as ready to merge".to_owned(),
            Self::MarkReady { ready: false, .. } => "Mark as not ready".to_owned(),
            Self::AskToUpdate { .. } => "Ask its agent to update it".to_owned(),
            Self::LeaveOut { worktree, .. } if worktree.is_empty() => "Stop all updates".to_owned(),
            Self::LeaveOut { .. } => "Leave out of the updates".to_owned(),
            Self::RenameBranch { .. } => "Rename branch".to_owned(),
            Self::OwnPage(_) => "Move to a page of its own".to_owned(),
            Self::CloseSession(_) => "Close tab".to_owned(),
            Self::ClosePage(_) => "Close page".to_owned(),
            Self::MergeWithoutWaiting(_) => "Merge without waiting for the review".to_owned(),
            Self::MergeOnceReviewed { on: true, .. } => "Merge once reviewed".to_owned(),
            Self::MergeOnceReviewed { on: false, .. } => "Do not merge once reviewed".to_owned(),
            Self::RemoveWorktree { .. } => "Remove worktree".to_owned(),
            Self::FindRepository { .. } => "Find its new location".to_owned(),
            Self::ForgetRepository { .. } => "Forget repository".to_owned(),
            Self::DisconnectComputer {
                disconnected: true, ..
            } => "Disconnect".to_owned(),
            Self::DisconnectComputer {
                disconnected: false,
                ..
            } => "Connect".to_owned(),
            Self::ForgetComputer(_) => "Forget".to_owned(),
            Self::RemoveVoice { .. } => "Remove from this computer".to_owned(),
            Self::ForgetCorrection(Some(_)) => "Forget this correction".to_owned(),
            Self::ForgetCorrection(None) => "Forget all corrections".to_owned(),
            Self::ShowPullRequest(_) => "Show pull request".to_owned(),
            Self::SetPullRequests { on: true, .. } => "Merge by pull request".to_owned(),
            Self::SetPullRequests { on: false, .. } => "Merge without a pull request".to_owned(),
            Self::NewVersion { .. } => "New version".to_owned(),
            Self::SetReview { on: true, .. } => "Review the work that is ready".to_owned(),
            Self::SetReview { on: false, .. } => "Stop reviewing the work that is ready".to_owned(),
            Self::SetLeaks { on: true, .. } => "Look for leaks before a merge or a push".to_owned(),
            Self::SetLeaks { on: false, .. } => "Stop looking for leaks".to_owned(),
            Self::Switch {
                conversation: true, ..
            } => "Draw the conversation".to_owned(),
            Self::Switch { .. } => "Show its terminal".to_owned(),
        }
    }

    /// The same, where the names git and the tabs have are told from the
    /// words of the application.
    pub(crate) fn said(&self) -> Voices {
        match self {
            Self::NewTab {
                place: Place { repository, .. },
                ..
            }
            | Self::NewWorktree { repository, .. }
                if let Some(computer) = computers::computer_of(repository) =>
            {
                let label = self.label();
                let what = label.strip_suffix(computer).unwrap_or(&label);
                Voices::ours(what).and_theirs(computer)
            }
            Self::GiveAnswer { label, .. } => Voices::theirs(label),
            Self::Push {
                remote, commits: 0, ..
            } => Voices::ours("Push the branch to ").and_theirs(remote),
            Self::Push {
                remote, commits, ..
            } => {
                Voices::ours(format!("Push {} to ", commits_in_words(*commits))).and_theirs(remote)
            }
            Self::Pull {
                remote, commits, ..
            } => Voices::ours(format!("Pull {} from ", commits_in_words(*commits)))
                .and_theirs(remote),
            Self::JoinMain {
                computer, parted, ..
            } => Voices::ours(if *parted {
                "Join with "
            } else {
                "Bring forward to "
            })
            .and_theirs(computer),
            _ => Voices::ours(self.label()),
        }
    }

    /// Whether the menu draws a line between `previous`, just above, and
    /// this: around the agents a tab can run, and above what takes
    /// something away.
    pub(crate) fn is_apart_from(&self, previous: &Self) -> bool {
        self.takes_away() || self.opens_an_agent() != previous.opens_an_agent()
    }

    /// Whether it opens a tab that runs an agent.
    fn opens_an_agent(&self) -> bool {
        matches!(
            self,
            Self::NewTab {
                runs: Runs::Agent { .. },
                ..
            }
        )
    }

    /// Whether it ends or removes something: set apart from the rest.
    pub(crate) fn takes_away(&self) -> bool {
        match self {
            Self::NewTab { .. }
            | Self::NewWorktree { .. }
            | Self::NewTask { .. }
            | Self::Switch { .. }
            | Self::ShowChanges(_)
            | Self::Push { .. }
            | Self::Pull { .. }
            | Self::JoinMain { .. }
            | Self::Fetch(_)
            | Self::MarkReady { .. }
            | Self::MergeWithoutWaiting(_)
            | Self::MergeOnceReviewed { .. }
            | Self::AskToUpdate { .. }
            | Self::LeaveOut { .. }
            | Self::RenameBranch { .. }
            | Self::OwnPage(_)
            | Self::GiveAnswer { .. }
            | Self::PutAway(_)
            | Self::BringBack(_)
            | Self::FindRepository { .. }
            | Self::DisconnectComputer { .. }
            | Self::ShowPullRequest(_)
            | Self::SetPullRequests { .. }
            | Self::SetReview { .. }
            | Self::NewVersion { .. }
            | Self::SetLeaks { .. } => false,
            Self::CloseSession(_)
            | Self::ClosePage(_)
            | Self::RemoveWorktree { .. }
            | Self::ForgetRepository { .. }
            | Self::ForgetComputer(_)
            | Self::RemoveVoice { .. }
            | Self::ForgetCorrection(_) => true,
        }
    }
}

/// The agents that can be started: those the user wants offered, among
/// those that are installed.
fn offered(agents: &[AgentInfo]) -> impl Iterator<Item = &AgentInfo> {
    agents
        .iter()
        .filter(|agent| agent.offered && agent.installed)
}

/// What a new tab can run in a place: a terminal, then each agent that is
/// offered. It is what the `+` of the tabs opens.
pub(crate) fn to_start(place: &Place, agents: &[AgentInfo]) -> Vec<Action> {
    [Runs::Terminal]
        .into_iter()
        .chain(offered(agents).map(Runs::agent))
        .map(|runs| Action::NewTab {
            place: place.clone(),
            runs,
        })
        .collect()
}

/// What a place without a tab offers in the middle of the window, line by
/// line: in the main working tree of a repository, a new worktree first, as
/// that is where work is best done; then a terminal, then the agents that
/// are offered beside one another. What is opened by the last two works in
/// the place itself.
pub(crate) fn of_empty_place(place: &Place, agents: &[AgentInfo]) -> Vec<Vec<Action>> {
    let mut terminal = to_start(place, agents);
    let agents_here = terminal.split_off(1);
    let mut lines = Vec::new();
    if !place.is_loose() && !place.is_attached() {
        lines.push(vec![new_worktree(&place.repository, agents)]);
    }
    lines.push(terminal);
    if !agents_here.is_empty() {
        lines.push(agents_here);
    }
    lines
}

/// What the `+` of a repository does: a new worktree, with the agent that
/// is preferred, or a terminal when none is.
pub(crate) fn new_worktree(repository: &str, agents: &[AgentInfo]) -> Action {
    let preferred = offered(agents).find(|agent| agent.preferred);
    Action::NewWorktree {
        repository: repository.to_owned(),
        runs: preferred.map_or(Runs::Terminal, Runs::agent),
    }
}

/// Everything that can be done from the line of a repository: a new
/// worktree with each agent that is offered or with a terminal, a task on
/// a branch that is asked for, and forgetting the repository. Nothing is
/// started in one that is `missing` from where it was: it is found again,
/// or forgotten. Whether it is merged `by_pull_request` is offered where it
/// can be told.
pub(crate) fn of_repository(
    repository: &str,
    missing: bool,
    reviewed: bool,
    by_pull_request: Option<bool>,
    // `None` where the daemon does not know of it.
    looks_for_leaks: Option<bool>,
    agents: &[AgentInfo],
) -> Vec<Action> {
    let repository = repository.to_owned();
    if missing {
        return vec![
            Action::FindRepository {
                repository: repository.clone(),
            },
            Action::ForgetRepository { repository },
        ];
    }
    let mut actions: Vec<Action> = offered(agents)
        .map(Runs::agent)
        .chain([Runs::Terminal])
        .map(|runs| Action::NewWorktree {
            repository: repository.clone(),
            runs,
        })
        .collect();
    // A task is asked for from the repository of this computer: another one
    // is chosen where it is typed.
    if computers::computer_of(&repository).is_none() {
        actions.push(Action::NewTask {
            repository: repository.clone(),
        });
    }
    actions.push(Action::NewVersion {
        repository: repository.clone(),
    });
    actions.push(Action::SetReview {
        repository: repository.clone(),
        on: !reviewed,
    });
    if let Some(on) = by_pull_request {
        actions.push(Action::SetPullRequests {
            repository: repository.clone(),
            on: !on,
        });
    }
    actions.extend(looks_for_leaks.map(|on| Action::SetLeaks {
        repository: repository.clone(),
        on: !on,
    }));
    actions.push(Action::ForgetRepository { repository });
    actions
}

/// Everything that can be done from a tab: where several share the screen,
/// it is shown alone; any is closed. It is dragged onto a terminal to share
/// the screen with it.
pub(crate) fn of_tab(tab: &SessionId, several: bool) -> Vec<Action> {
    if several {
        vec![Action::ClosePage(tab.clone())]
    } else {
        vec![Action::CloseSession(tab.clone())]
    }
}

/// What can be done from the bar of a terminal that shares its page.
pub(crate) fn of_bar(tab: &SessionId) -> Vec<Action> {
    vec![
        Action::OwnPage(tab.clone()),
        Action::CloseSession(tab.clone()),
    ]
}

/// What can be done about the update of a worktree: asking for it where it
/// is late or where it went no further, and leaving it out, alone or with
/// the others, where it is to have one.
fn to_update(worktree: &WorktreeInfo) -> Vec<Action> {
    let leave_out = |name: &str| Action::LeaveOut {
        repository: worktree.repository.clone(),
        worktree: name.to_owned(),
    };
    let can_be_asked = match &worktree.update {
        Some(update) => matches!(update.step, UpdateStep::Blocked(_)) && update.session.is_some(),
        None => worktree
            .readiness
            .as_ref()
            .is_some_and(|readiness| !readiness.is_ready() && !readiness.is_merged()),
    };
    let mut actions = Vec::new();
    if can_be_asked {
        actions.push(Action::AskToUpdate {
            repository: worktree.repository.clone(),
            worktree: worktree.name.clone(),
        });
    }
    if worktree.update.is_some() {
        actions.extend([leave_out(&worktree.name), leave_out("")]);
    }
    actions
}

/// What can be done between a worktree and the remote its branch goes to:
/// what would be refused is not offered. All the remotes of a repository are
/// asked from its main working tree.
fn with_the_remote(worktree: &WorktreeInfo) -> Vec<Action> {
    let Some(there) = &worktree.remote else {
        return Vec::new();
    };
    let place = Place::of_worktree(worktree);
    let remote = there.remote.clone();
    let mut actions = Vec::new();
    if there.can_be_pushed() {
        actions.push(Action::Push {
            place: place.clone(),
            remote,
            commits: there.ahead,
        });
    } else if there.can_be_pulled() {
        actions.push(Action::Pull {
            place: place.clone(),
            remote,
            commits: there.behind,
        });
    }
    if !place.is_attached() {
        actions.push(Action::Fetch(place));
    }
    actions
}

/// What brings a main branch and those of the paired computers together,
/// where they do not follow each other by themselves (ADR 0053).
fn with_the_other_mains(worktree: &WorktreeInfo) -> Vec<Action> {
    let apart = worktree.mains.iter().filter(|other| other.behind > 0);
    apart
        .map(|other| Action::JoinMain {
            place: Place::of_worktree(worktree),
            computer: other.computer.clone(),
            parted: other.has_parted(),
        })
        .collect()
}

/// Everything that can be done from the line of a worktree: a tab there,
/// what changed in it and, for one that is attached to its repository, whether its work is
/// ready to be merged, another name for its branch and its removal. The main working tree is not one that is
/// removed: there, it is the repository that is forgotten, from its own
/// line. Nothing is started in one that is missing.
pub(crate) fn of_worktree(worktree: &WorktreeInfo, agents: &[AgentInfo]) -> Vec<Action> {
    let place = Place::of_worktree(worktree);
    // Where worktrees are put together: Gypaete makes it and removes it.
    if worktree.together.is_some() {
        return to_start(&place, agents);
    }
    let mut actions = match (worktree.missing, place.is_attached()) {
        (false, _) => to_start(&place, agents),
        (true, true) => Vec::new(),
        (true, false) => vec![Action::FindRepository {
            repository: worktree.repository.clone(),
        }],
    };
    if !worktree.missing {
        actions.push(Action::ShowChanges(place.clone()));
        actions.extend(with_the_remote(worktree));
        actions.extend(with_the_other_mains(worktree));
    }
    if place.is_attached() {
        // On no branch, there is none to merge or to rename.
        if !worktree.branch.is_empty() && !worktree.missing {
            actions.push(Action::MarkReady {
                name: worktree.branch.clone(),
                repository: worktree.repository.clone(),
                path: worktree.path.clone(),
                ready: worktree.readiness.is_none(),
            });
            actions.extend(to_update(worktree));
            actions.push(Action::RenameBranch {
                repository: worktree.repository.clone(),
                worktree: worktree.name.clone(),
                branch: worktree.branch.clone(),
            });
        }
        actions.push(Action::RemoveWorktree {
            repository: worktree.repository.clone(),
            worktree: worktree.name.clone(),
        });
    }
    actions
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Readiness, RemoteBranch, Together, Update};

    use super::*;

    fn labels(actions: &[Action]) -> Vec<String> {
        actions.iter().map(Action::label).collect()
    }

    fn agent(name: &str, label: &str, installed: bool, offered: bool) -> AgentInfo {
        AgentInfo {
            name: name.to_owned(),
            label: label.to_owned(),
            program: name.to_owned(),
            installed,
            offered,
            ..AgentInfo::default()
        }
    }

    fn agents() -> Vec<AgentInfo> {
        vec![
            agent("claude", "Claude Code", true, true),
            // Installed, and not wanted.
            agent("codex", "Codex", true, false),
            // Wanted, and no longer installed.
            agent("opencode", "OpenCode", false, true),
            AgentInfo {
                preferred: true,
                ..agent("vibe", "Mistral Vibe", true, true)
            },
        ]
    }

    #[test]
    fn the_folder_of_a_merge_only_starts_tabs() {
        let folder = WorktreeInfo {
            repository: "app".to_owned(),
            name: "merging..together".to_owned(),
            together: Some(Together::default()),
            ..WorktreeInfo::default()
        };
        assert_eq!(
            labels(&of_worktree(&folder, &agents())),
            ["Terminal", "Claude Code", "Mistral Vibe"]
        );
    }

    #[test]
    fn a_tab_runs_a_terminal_or_an_agent_that_is_offered() {
        let place = Place::new("app", "fix");
        let offered = to_start(&place, &agents());
        assert_eq!(
            labels(&offered),
            ["Terminal", "Claude Code", "Mistral Vibe"]
        );
        assert_eq!(
            offered[1],
            Action::NewTab {
                place: place.clone(),
                runs: Runs::Agent {
                    label: "Claude Code".to_owned(),
                    program: "claude".to_owned(),
                },
            }
        );
        // Without an agent, there is one thing to start: no menu is needed.
        assert_eq!(labels(&to_start(&place, &[])), ["Terminal"]);
        assert!(!offered.iter().any(Action::takes_away));

        assert_eq!(Runs::Terminal.program(), Vec::<String>::new());
        let Action::NewTab { runs, .. } = &offered[2] else {
            panic!("a tab");
        };
        assert_eq!(runs.program(), ["vibe"]);
    }

    #[test]
    fn a_place_without_a_tab_offers_to_work_there_or_in_a_worktree() {
        let lines = |place: &Place, agents: &[AgentInfo]| -> Vec<Vec<String>> {
            of_empty_place(place, agents)
                .iter()
                .map(|line| labels(line))
                .collect()
        };
        let main = Place::new("app", "");
        assert_eq!(
            lines(&main, &agents()),
            [
                vec!["New worktree with Mistral Vibe"],
                vec!["Terminal"],
                vec!["Claude Code", "Mistral Vibe"],
            ]
        );
        // Without an agent, there is no line for them.
        assert_eq!(
            lines(&main, &[]),
            [vec!["New worktree with a terminal"], vec!["Terminal"]]
        );
        // A worktree is made from the main working tree of a repository.
        for place in [Place::new("app", "fix"), Place::default()] {
            assert_eq!(
                lines(&place, &agents()),
                [vec!["Terminal"], vec!["Claude Code", "Mistral Vibe"]]
            );
        }
    }

    #[test]
    fn a_line_sets_the_agents_and_what_takes_away_apart() {
        // Where a line is drawn: below which entries of the menu.
        let lines = |actions: &[Action]| -> Vec<String> {
            actions
                .windows(2)
                .filter(|pair| pair[1].is_apart_from(&pair[0]))
                .map(|pair| pair[0].label())
                .collect()
        };
        let fix = WorktreeInfo {
            repository: "app".to_owned(),
            name: "marmot".to_owned(),
            branch: "fix".to_owned(),
            ..WorktreeInfo::default()
        };
        assert_eq!(
            lines(&to_start(&Place::new("app", "marmot"), &agents())),
            ["Terminal"]
        );
        assert_eq!(
            lines(&of_worktree(&fix, &agents())),
            ["Terminal", "Mistral Vibe", "Rename branch"]
        );
        assert_eq!(lines(&of_worktree(&fix, &[])), ["Rename branch"]);
        assert_eq!(
            lines(&of_repository(
                "app",
                false,
                true,
                None,
                Some(true),
                &agents()
            )),
            ["Stop looking for leaks"]
        );
    }

    #[test]
    fn the_plus_of_a_repository_starts_the_agent_that_is_preferred() {
        let with = |runs: Runs| Action::NewWorktree {
            repository: "app".to_owned(),
            runs,
        };
        assert_eq!(
            new_worktree("app", &agents()),
            with(Runs::Agent {
                label: "Mistral Vibe".to_owned(),
                program: "vibe".to_owned(),
            })
        );
        // None is preferred, or the one that is cannot be started: a
        // terminal.
        assert_eq!(new_worktree("app", &[]), with(Runs::Terminal));
        let gone = vec![AgentInfo {
            preferred: true,
            ..agent("claude", "Claude Code", false, true)
        }];
        assert_eq!(new_worktree("app", &gone), with(Runs::Terminal));
        assert_eq!(with(Runs::Terminal).label(), "New worktree with a terminal");
    }

    #[test]
    fn a_worktree_is_made_from_its_repository_and_renamed_or_removed_from_its_line() {
        let main = WorktreeInfo {
            repository: "app".to_owned(),
            branch: "main".to_owned(),
            ..WorktreeInfo::default()
        };
        let fix = WorktreeInfo {
            name: "marmot".to_owned(),
            branch: "fix".to_owned(),
            ..main.clone()
        };
        let detached = WorktreeInfo {
            branch: String::new(),
            ..fix.clone()
        };
        let agents = agents();
        assert_eq!(
            labels(&of_repository(
                "app",
                false,
                true,
                Some(false),
                Some(true),
                &agents
            )),
            [
                "New worktree with Claude Code",
                "New worktree with Mistral Vibe",
                "New worktree with a terminal",
                "New task in a worktree",
                "New version",
                "Stop reviewing the work that is ready",
                "Merge by pull request",
                "Stop looking for leaks",
                "Forget repository"
            ]
        );
        assert_eq!(
            labels(&of_repository(
                "app",
                false,
                false,
                Some(true),
                Some(true),
                &[]
            )),
            [
                "New worktree with a terminal",
                "New task in a worktree",
                "New version",
                "Review the work that is ready",
                "Merge without a pull request",
                "Stop looking for leaks",
                "Forget repository"
            ]
        );
        // An older daemon, which would refuse it, is not asked for it.
        let older = of_repository("app", false, true, None, None, &[]);
        assert!(!labels(&older).iter().any(|label| label.contains("leaks")));
        // The main working tree is neither renamed nor removed.
        assert_eq!(
            labels(&of_worktree(&main, &agents)),
            ["Terminal", "Claude Code", "Mistral Vibe", "Show changes"]
        );
        assert_eq!(
            labels(&of_worktree(&fix, &[])),
            [
                "Terminal",
                "Show changes",
                "Mark as ready to merge",
                "Rename branch",
                "Remove worktree"
            ]
        );
        // What was said to be ready is taken back, behind or not. Behind, its
        // agent can be asked to take in what it lacks, until it is.
        let ready = WorktreeInfo {
            readiness: Some(Readiness {
                ahead: 1,
                ..Readiness::default()
            }),
            ..fix.clone()
        };
        let late = WorktreeInfo {
            readiness: Some(Readiness {
                ahead: 1,
                behind: 1,
                ..Readiness::default()
            }),
            ..fix.clone()
        };
        let updating = |step, session| {
            let worktree = WorktreeInfo {
                update: Some(Update { step, session }),
                ..late.clone()
            };
            labels(&to_update(&worktree))
        };
        assert!(to_update(&ready).is_empty());
        assert_eq!(labels(&to_update(&late)), ["Ask its agent to update it"]);
        let leave = ["Leave out of the updates", "Stop all updates"];
        assert_eq!(updating(UpdateStep::Asked, None), leave);
        let blocked = || UpdateStep::Blocked(String::new());
        assert_eq!(updating(blocked(), None), leave);
        assert_eq!(
            updating(blocked(), Some(SessionId::new("3"))),
            ["Ask its agent to update it", leave[0], leave[1]]
        );
        assert_eq!(
            labels(&of_worktree(&ready, &[])),
            [
                "Terminal",
                "Show changes",
                "Mark as not ready",
                "Rename branch",
                "Remove worktree"
            ]
        );
        assert_eq!(
            of_worktree(&fix, &[])[3],
            Action::RenameBranch {
                repository: "app".to_owned(),
                worktree: "marmot".to_owned(),
                branch: "fix".to_owned(),
            }
        );
        assert_eq!(
            labels(&of_worktree(&detached, &[])),
            ["Terminal", "Show changes", "Remove worktree"]
        );
        // Only what takes something away is set apart.
        let taking: Vec<bool> = of_worktree(&fix, &[])
            .iter()
            .map(Action::takes_away)
            .collect();
        assert_eq!(taking, [false, false, false, false, true]);
        assert!(Action::CloseSession(SessionId::new("1")).takes_away());
        assert_eq!(
            Action::CloseSession(SessionId::new("1")).label(),
            "Close tab"
        );
    }

    #[test]
    fn a_branch_is_pushed_or_pulled_where_neither_would_be_refused() {
        let offered = |name: &str, exists, ahead, behind| {
            let worktree = WorktreeInfo {
                repository: "app".to_owned(),
                name: name.to_owned(),
                branch: "fix".to_owned(),
                remote: Some(RemoteBranch {
                    remote: "origin".to_owned(),
                    exists,
                    ahead,
                    behind,
                    trouble: String::new(),
                }),
                ..WorktreeInfo::default()
            };
            labels(&with_the_remote(&worktree))
        };
        assert_eq!(offered("fix", false, 0, 0), ["Push the branch to origin"]);
        assert_eq!(offered("fix", true, 2, 0), ["Push 2 commits to origin"]);
        assert_eq!(offered("fix", true, 0, 1), ["Pull 1 commit from origin"]);
        let parted = WorktreeInfo {
            mains: vec![gypaete_client::OtherMain {
                computer: "desktop".to_owned(),
                ahead: 1,
                behind: 1,
                trouble: String::new(),
            }],
            ..WorktreeInfo::default()
        };
        assert_eq!(
            labels(&with_the_other_mains(&parted)),
            ["Join with desktop"]
        );
        // What was done on both sides is first brought together by hand.
        assert!(offered("fix", true, 1, 1).is_empty());
        assert_eq!(offered("", true, 0, 0), ["Fetch"]);
        assert_eq!(
            offered("", true, 1, 0),
            ["Push 1 commit to origin", "Fetch"]
        );
    }

    #[test]
    fn nothing_is_started_where_nothing_is_any_more() {
        let main = WorktreeInfo {
            repository: "app".to_owned(),
            missing: true,
            ..WorktreeInfo::default()
        };
        let fix = WorktreeInfo {
            name: "marmot".to_owned(),
            branch: "fix".to_owned(),
            ..main.clone()
        };
        assert_eq!(
            labels(&of_repository(
                "app",
                true,
                true,
                Some(true),
                Some(true),
                &agents()
            )),
            ["Find its new location", "Forget repository"]
        );
        assert_eq!(
            of_worktree(&main, &agents()),
            [Action::FindRepository {
                repository: "app".to_owned()
            }]
        );
        assert!(!of_worktree(&main, &[])[0].takes_away());
        assert_eq!(labels(&of_worktree(&fix, &agents())), ["Remove worktree"]);
    }

    #[test]
    fn a_page_and_its_terminals_are_closed_and_taken_apart() {
        let tab = SessionId::new("3");
        // A page that holds one terminal is that terminal.
        assert_eq!(labels(&of_tab(&tab, false)), ["Close tab"]);
        // One that holds several is closed with all of them.
        assert_eq!(labels(&of_tab(&tab, true)), ["Close page"]);
        assert!(of_tab(&tab, true)[0].takes_away());
        // Each of them is taken off it from its bar, or closed.
        let actions = of_bar(&tab);
        assert_eq!(labels(&actions), ["Move to a page of its own", "Close tab"]);
        // Only closing takes something away.
        let taking: Vec<bool> = actions.iter().map(Action::takes_away).collect();
        assert_eq!(taking, [false, true]);
    }
}
