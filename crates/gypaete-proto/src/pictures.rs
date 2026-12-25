//! The pictures of the window drawn for the review in words of a worktree
//! that is ready, before and after its change (ADR 0059).

use crate::wire;

/// What was drawn of a worktree that is ready, and what comparing found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    pub step: PicturesStep,
    /// While they are drawn: since when, in milliseconds since the Unix
    /// epoch.
    pub since_unix_ms: u64,
    /// Once compared: how many scenes there are, before or after.
    pub scenes: u32,
    /// The scenes on both sides that differ.
    pub changed: Vec<ChangedScene>,
    /// Those only after, and those only before.
    pub added: Vec<String>,
    pub gone: Vec<String>,
    /// What the pictures of main, and those of the worktree, are kept by.
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PicturesStep {
    /// There are none, for this reason.
    None(String),
    /// They wait for others: one drawing at a time on a machine.
    Waiting,
    Drawing,
    /// They could not be drawn, for this reason.
    Failed(String),
    /// What the window is drawn from is as in main: nothing was drawn.
    SameCode,
    Compared,
}

impl Default for PicturesStep {
    fn default() -> Self {
        Self::None(String::new())
    }
}

/// A scene whose pictures differ, and the smallest rectangle that has every
/// pixel that changed, in pixels of the picture after.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedScene {
    pub name: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Asks for one picture that was drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadPicture {
    /// The repository: its name, or an absolute path anywhere inside it.
    pub repository: String,
    /// [`Pictures::before`] or [`Pictures::after`].
    pub kept: String,
    pub scene: String,
}

pub(crate) fn pictures_to_wire(pictures: &Pictures) -> wire::Pictures {
    use wire::pictures::Step;
    let (step, why) = match &pictures.step {
        PicturesStep::None(why) => (Step::None, why.as_str()),
        PicturesStep::Waiting => (Step::Waiting, ""),
        PicturesStep::Drawing => (Step::Drawing, ""),
        PicturesStep::Failed(why) => (Step::Failed, why.as_str()),
        PicturesStep::SameCode => (Step::SameCode, ""),
        PicturesStep::Compared => (Step::Compared, ""),
    };
    wire::Pictures {
        step: step as i32,
        why: why.to_owned(),
        since_unix_ms: pictures.since_unix_ms,
        scenes: pictures.scenes,
        changed: pictures
            .changed
            .iter()
            .map(|scene| wire::ChangedScene {
                name: scene.name.clone(),
                x: scene.x,
                y: scene.y,
                width: scene.width,
                height: scene.height,
            })
            .collect(),
        added: pictures.added.clone(),
        gone: pictures.gone.clone(),
        before: pictures.before.clone(),
        after: pictures.after.clone(),
    }
}

pub(crate) fn pictures_from_wire(pictures: wire::Pictures) -> Pictures {
    use wire::pictures::Step;
    let step = match Step::try_from(pictures.step) {
        Ok(Step::Waiting) => PicturesStep::Waiting,
        Ok(Step::Drawing) => PicturesStep::Drawing,
        Ok(Step::Failed) => PicturesStep::Failed(pictures.why),
        Ok(Step::SameCode) => PicturesStep::SameCode,
        Ok(Step::Compared) => PicturesStep::Compared,
        // What this version does not know has nothing to show.
        Ok(Step::None | Step::Unspecified) | Err(_) => PicturesStep::None(pictures.why),
    };
    Pictures {
        step,
        since_unix_ms: pictures.since_unix_ms,
        scenes: pictures.scenes,
        changed: pictures
            .changed
            .into_iter()
            .map(|scene| ChangedScene {
                name: scene.name,
                x: scene.x,
                y: scene.y,
                width: scene.width,
                height: scene.height,
            })
            .collect(),
        added: pictures.added,
        gone: pictures.gone,
        before: pictures.before,
        after: pictures.after,
    }
}

pub(crate) fn read_to_wire(read: &ReadPicture) -> wire::ReadPicture {
    wire::ReadPicture {
        repository: read.repository.clone(),
        kept: read.kept.clone(),
        scene: read.scene.clone(),
    }
}

pub(crate) fn read_from_wire(read: wire::ReadPicture) -> ReadPicture {
    ReadPicture {
        repository: read.repository,
        kept: read.kept,
        scene: read.scene,
    }
}
