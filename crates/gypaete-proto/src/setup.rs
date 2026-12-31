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
        agent: line.agent.as_ref().map(|agent| wire::SetupAgent {
            branch: agent.branch.clone(),
            request: agent.request.clone(),
        }),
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
        agent: line.agent.map(|agent| SetupAgent {
            branch: agent.branch,
            request: agent.request,
        }),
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
    };
    Some(SetupRequest {
        repository: request.repository,
        about,
    })
}
