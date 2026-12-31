//! The words a topic file is written with: its kinds and its stages.

use std::fmt;
use std::str::FromStr;

/// What a topic is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Feature,
    /// How something looks.
    Look,
    Fix,
    /// To find something out.
    Study,
    Maintenance,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Feature,
        Self::Look,
        Self::Fix,
        Self::Study,
        Self::Maintenance,
    ];

    /// The word for it in a file.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Feature => "feature",
            Self::Look => "look",
            Self::Fix => "fix",
            Self::Study => "study",
            Self::Maintenance => "maintenance",
        }
    }
}

/// Where a topic stands. In the order it goes through them, then the two
/// ways of leaving that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Wanted; nothing is decided.
    Idea,
    /// Being thought through.
    Design,
    /// Something rough is being made, to learn from.
    Prototype,
    /// Being built for good.
    Development,
    /// In the project, and being tried in real use.
    Trial,
    Shipped,
    /// Put aside, to be taken up again.
    Paused,
    /// It will not be done.
    Dropped,
}

impl Stage {
    pub const ALL: [Self; 8] = [
        Self::Idea,
        Self::Design,
        Self::Prototype,
        Self::Development,
        Self::Trial,
        Self::Shipped,
        Self::Paused,
        Self::Dropped,
    ];

    /// The word for it in a file.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Idea => "idea",
            Self::Design => "design",
            Self::Prototype => "prototype",
            Self::Development => "development",
            Self::Trial => "trial",
            Self::Shipped => "shipped",
            Self::Paused => "paused",
            Self::Dropped => "dropped",
        }
    }

    /// It is in the project: what needs it does not wait for it any more.
    #[must_use]
    pub fn is_met(self) -> bool {
        matches!(self, Self::Trial | Self::Shipped)
    }

    /// Nothing is left to do on the topic: lists show it folded.
    #[must_use]
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Shipped | Self::Dropped)
    }
}

/// A word that is none of those that are expected.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{word:?} is not a {what}: it is one of {}", known.join(", "))]
pub struct Unknown {
    pub word: String,
    /// What was expected, such as "stage".
    pub what: &'static str,
    /// What it can be.
    pub known: Vec<&'static str>,
}

impl FromStr for Kind {
    type Err = Unknown;

    fn from_str(word: &str) -> Result<Self, Unknown> {
        let found = Self::ALL.into_iter().find(|kind| is(word, kind.word()));
        found.ok_or_else(|| Unknown {
            word: word.trim().to_owned(),
            what: "kind",
            known: Self::ALL.map(Self::word).to_vec(),
        })
    }
}

impl FromStr for Stage {
    type Err = Unknown;

    fn from_str(word: &str) -> Result<Self, Unknown> {
        let found = Self::ALL.into_iter().find(|stage| is(word, stage.word()));
        found.ok_or_else(|| Unknown {
            word: word.trim().to_owned(),
            what: "stage",
            known: Self::ALL.map(Self::word).to_vec(),
        })
    }
}

/// Whether what somebody wrote is this word, capitals and the marks of
/// `code` aside.
pub(crate) fn is(written: &str, word: &str) -> bool {
    written.trim().trim_matches('`').eq_ignore_ascii_case(word)
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.word())
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.word())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_read_as_people_write_it() {
        for stage in Stage::ALL {
            assert_eq!(stage.word().parse(), Ok(stage));
        }
        for kind in Kind::ALL {
            assert_eq!(kind.word().parse(), Ok(kind));
        }
        assert_eq!(" Development ".parse(), Ok(Stage::Development));
        assert_eq!("`TRIAL`".parse(), Ok(Stage::Trial));
        assert_eq!(
            "done".parse::<Stage>().map_err(|error| error.to_string()),
            Err(
                "\"done\" is not a stage: it is one of idea, design, prototype, development, \
                 trial, shipped, paused, dropped"
                    .to_owned()
            )
        );
        // What is agreed on or shown elsewhere is no stage of a file.
        assert!("review".parse::<Stage>().is_err());
        assert!("design".parse::<Kind>().is_err());
        assert!("".parse::<Kind>().is_err());
    }
}
