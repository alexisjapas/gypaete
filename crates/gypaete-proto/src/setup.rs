//! What is set up in a project and what could be: a line for each thing, as
//! the page of the project shows it. Nothing of it has to be there.

use crate::wire;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupRequest {
    /// The name of the repository, or an absolute path anywhere inside it.
    pub repository: String,
    pub about: SetupAbout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupAbout {
    /// Answered with [`crate::ServerReply::Setup`].
    Read,
    /// The user says that a line is not for this project, or takes it back.
    /// Answered with [`crate::ServerReply::Ok`].
    Skip { key: String, skipped: bool },
    /// Do what [`SetupLine::direct`] says, as the user agreed to it: `seen`
    /// is that of what they were shown. Answered with
    /// [`crate::ServerReply::SetupDone`].
    Settle { key: String, seen: String },
    /// What marking a version with a tag would do; without a name, the
    /// likeliest one is taken. Nothing is written. Answered with
    /// [`crate::ServerReply::VersionPlan`].
    PlanVersion { name: String },
    /// Mark a version. Answered with [`crate::ServerReply::SetupDone`].
    MakeVersion(VersionMade),
}

/// A version the user agreed to mark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionMade {
    pub name: String,
    /// [`VersionPlan::seen`] of what they were shown: it is refused when what
    /// would be marked, where it would go or what that starts is another.
    pub seen: String,
    /// The text it holds.
    pub notes: String,
    /// Send it to the remote as well.
    pub push: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionPlan {
    pub name: String,
    /// The names that are proposed, the likeliest first.
    pub names: Vec<VersionName>,
    /// The last version; empty when there is none.
    pub last: String,
    /// The commit that would be marked, and the branch it is on.
    pub head: String,
    pub branch: String,
    /// The text it would hold, which the user can change before: what came
    /// since the last version.
    pub notes: String,
    /// What is good to know before, each in a sentence.
    pub remarks: Vec<String>,
    /// Why it cannot be made with this name; empty when it can.
    pub trouble: String,
    /// What leaves the computer if it is sent, and what that starts there;
    /// empty where there is nowhere to send it.
    pub leaves: String,
    pub starts: String,
    /// An agent can make the files of the project say the same.
    pub agent: Option<SetupAgent>,
    /// What tells this from what would be done once the project, or where its
    /// copy is, has changed.
    pub seen: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionName {
    pub name: String,
    /// What it is for, in a few words.
    pub what: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupDone {
    /// What was done, in a sentence.
    pub said: String,
    /// The worktree it was done in, which is ready to be merged; empty when
    /// it was done elsewhere.
    pub worktree: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    pub lines: Vec<SetupLine>,
}

/// One thing that can be set up. Its words are for a person who does not
/// program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupLine {
    /// What tells it from the others, whatever it is called.
    pub key: String,
    /// What it is shown under: the lines of a group follow each other.
    pub group: String,
    pub title: String,
    /// What those who program call it.
    pub technical: String,
    pub state: SetupState,
    /// What was found, in a sentence.
    pub found: String,
    /// What it is good for.
    pub brings: String,
    /// What comes with it: files, time, what leaves the computer.
    pub implies: Vec<String>,
    /// What only the user can do about it; empty when there is nothing.
    pub needs: String,
    /// The user said that it is not for this project.
    pub skipped: bool,
    /// An agent can settle it; `None` where none can, or has to.
    pub agent: Option<SetupAgent>,
    /// Gypaete can do it by itself; `None` where it cannot, or has not to.
    pub direct: Option<SetupDirect>,
    /// The worktree where it is being settled, as its name says; empty when
    /// there is none.
    pub under_way: String,
    /// Where something was found, each with what it is and where. Never
    /// told: a password, or anything else that is to stay secret.
    pub places: Vec<String>,
}

/// What Gypaete does once the user agreed to it, and nothing else.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupDirect {
    /// Where it is done, and what comes of it, in a sentence.
    pub what: String,
    pub writes: Vec<SetupWrite>,
    /// The commands that are run, as one would type them.
    pub runs: Vec<String>,
    /// What leaves this computer; empty when nothing does.
    pub leaves: String,
    /// The words of the button.
    pub label: String,
    /// What tells it from another plan.
    pub seen: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SetupWrite {
    /// What is done to which file.
    pub what: String,
    /// The text that is written; empty when none is.
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupAgent {
    /// A name for the worktree it would work in.
    pub branch: String,
    /// What it would be asked, which the user can change before.
    pub request: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SetupState {
    /// It cannot be known, or this program does not know what it is.
    #[default]
    Unknown,
    InPlace,
    Missing,
    /// It is there, and something is wrong with it.
    ToCorrect,
    /// The project has nothing it would be for.
    NothingToDo,
    /// This build of Gypaete cannot do it.
    NotAvailable,
}

fn state_to_wire(state: SetupState) -> wire::SetupState {
    match state {
        SetupState::Unknown => wire::SetupState::Unknown,
        SetupState::InPlace => wire::SetupState::InPlace,
        SetupState::Missing => wire::SetupState::Missing,
        SetupState::ToCorrect => wire::SetupState::ToCorrect,
        SetupState::NothingToDo => wire::SetupState::NothingToDo,
        SetupState::NotAvailable => wire::SetupState::NotAvailable,
    }
}

fn state_from_wire(state: wire::SetupState) -> SetupState {
    match state {
        wire::SetupState::Unknown => SetupState::Unknown,
        wire::SetupState::InPlace => SetupState::InPlace,
        wire::SetupState::Missing => SetupState::Missing,
        wire::SetupState::ToCorrect => SetupState::ToCorrect,
        wire::SetupState::NothingToDo => SetupState::NothingToDo,
        wire::SetupState::NotAvailable => SetupState::NotAvailable,
    }
}

fn agent_to_wire(agent: &SetupAgent) -> wire::SetupAgent {
    wire::SetupAgent {
        branch: agent.branch.clone(),
        request: agent.request.clone(),
    }
}

fn agent_from_wire(agent: wire::SetupAgent) -> SetupAgent {
    SetupAgent {
        branch: agent.branch,
        request: agent.request,
    }
}

pub(crate) fn plan_to_wire(plan: &VersionPlan) -> wire::VersionPlan {
    let names = plan.names.iter().map(|one| wire::VersionName {
        name: one.name.clone(),
        what: one.what.clone(),
    });
    wire::VersionPlan {
        name: plan.name.clone(),
        names: names.collect(),
        last: plan.last.clone(),
        head: plan.head.clone(),
        branch: plan.branch.clone(),
        notes: plan.notes.clone(),
        remarks: plan.remarks.clone(),
        trouble: plan.trouble.clone(),
        leaves: plan.leaves.clone(),
        starts: plan.starts.clone(),
        agent: plan.agent.as_ref().map(agent_to_wire),
        seen: plan.seen.clone(),
    }
}

pub(crate) fn plan_from_wire(plan: wire::VersionPlan) -> VersionPlan {
    let names = plan.names.into_iter().map(|one| VersionName {
        name: one.name,
        what: one.what,
    });
    VersionPlan {
        name: plan.name,
        names: names.collect(),
        last: plan.last,
        head: plan.head,
        branch: plan.branch,
        notes: plan.notes,
        remarks: plan.remarks,
        trouble: plan.trouble,
        leaves: plan.leaves,
        starts: plan.starts,
        agent: plan.agent.map(agent_from_wire),
        seen: plan.seen,
    }
}

fn line_to_wire(line: &SetupLine) -> wire::SetupLine {
    wire::SetupLine {
        key: line.key.clone(),
        group: line.group.clone(),
        title: line.title.clone(),
        technical: line.technical.clone(),
        state: state_to_wire(line.state).into(),
        found: line.found.clone(),
        brings: line.brings.clone(),
        implies: line.implies.clone(),
        needs: line.needs.clone(),
        skipped: line.skipped,
        agent: line.agent.as_ref().map(agent_to_wire),
        direct: line.direct.as_ref().map(direct_to_wire),
        under_way: line.under_way.clone(),
        places: line.places.clone(),
    }
}

fn direct_to_wire(direct: &SetupDirect) -> wire::SetupDirect {
    let writes = direct.writes.iter().map(|write| wire::SetupWrite {
        what: write.what.clone(),
        text: write.text.clone(),
    });
    wire::SetupDirect {
        what: direct.what.clone(),
        writes: writes.collect(),
        runs: direct.runs.clone(),
        leaves: direct.leaves.clone(),
        label: direct.label.clone(),
        seen: direct.seen.clone(),
    }
}

fn direct_from_wire(direct: wire::SetupDirect) -> SetupDirect {
    let writes = direct.writes.into_iter().map(|write| SetupWrite {
        what: write.what,
        text: write.text,
    });
    SetupDirect {
        what: direct.what,
        writes: writes.collect(),
        runs: direct.runs,
        leaves: direct.leaves,
        label: direct.label,
        seen: direct.seen,
    }
}

pub(crate) fn done_to_wire(done: &SetupDone) -> wire::SetupDone {
    wire::SetupDone {
        said: done.said.clone(),
        worktree: done.worktree.clone(),
    }
}

pub(crate) fn done_from_wire(done: wire::SetupDone) -> SetupDone {
    SetupDone {
        said: done.said,
        worktree: done.worktree,
    }
}

fn line_from_wire(line: wire::SetupLine) -> SetupLine {
    SetupLine {
        // One that this program does not know is not known.
        state: state_from_wire(line.state()),
        key: line.key,
        group: line.group,
        title: line.title,
        technical: line.technical,
        found: line.found,
        brings: line.brings,
        implies: line.implies,
        needs: line.needs,
        skipped: line.skipped,
        agent: line.agent.map(agent_from_wire),
        direct: line.direct.map(direct_from_wire),
        under_way: line.under_way,
        places: line.places,
    }
}

pub(crate) fn setup_to_wire(setup: &Setup) -> wire::Setup {
    wire::Setup {
        lines: setup.lines.iter().map(line_to_wire).collect(),
    }
}

pub(crate) fn setup_from_wire(setup: wire::Setup) -> Setup {
    Setup {
        lines: setup.lines.into_iter().map(line_from_wire).collect(),
    }
}

pub(crate) fn request_to_wire(request: &SetupRequest) -> wire::SetupRequest {
    use wire::setup_request::Body;
    let body = match &request.about {
        SetupAbout::Read => Body::Read(wire::ReadSetup {}),
        SetupAbout::Skip { key, skipped } => Body::Skip(wire::SkipSetup {
            key: key.clone(),
            skipped: *skipped,
        }),
        SetupAbout::Settle { key, seen } => Body::Settle(wire::SettleSetup {
            key: key.clone(),
            seen: seen.clone(),
        }),
        SetupAbout::PlanVersion { name } => {
            Body::PlanVersion(wire::PlanVersion { name: name.clone() })
        }
        SetupAbout::MakeVersion(made) => Body::MakeVersion(wire::MakeVersion {
            name: made.name.clone(),
            seen: made.seen.clone(),
            notes: made.notes.clone(),
            push: made.push,
        }),
    };
    wire::SetupRequest {
        repository: request.repository.clone(),
        body: Some(body),
    }
}

/// `None` for something that only a later client asks.
pub(crate) fn request_from_wire(request: wire::SetupRequest) -> Option<SetupRequest> {
    use wire::setup_request::Body;
    let about = match request.body? {
        Body::Read(_) => SetupAbout::Read,
        Body::Skip(skip) => SetupAbout::Skip {
            key: skip.key,
            skipped: skip.skipped,
        },
        Body::Settle(settle) => SetupAbout::Settle {
            key: settle.key,
            seen: settle.seen,
        },
        Body::PlanVersion(plan) => SetupAbout::PlanVersion { name: plan.name },
        Body::MakeVersion(made) => SetupAbout::MakeVersion(VersionMade {
            name: made.name,
            seen: made.seen,
            notes: made.notes,
            push: made.push,
        }),
    };
    Some(SetupRequest {
        repository: request.repository,
        about,
    })
}
