//! The review of a worktree that is ready, by an agent that did not write it
//! (ADR 0058).

use crate::message::{SessionId, name_of_session, session_named};
use crate::wire;

/// Where the review of the work of a worktree is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    pub step: ReviewStep,
    /// Which review of the task it is: 1 for the first, 3 at most.
    pub round: u32,
    /// The commit the reviewer read. It can be older than the one that is
    /// ready, when only what came from the main working tree came since.
    pub head: String,
    /// When this step began, in milliseconds since the Unix epoch.
    pub since_unix_ms: u64,
    /// The session of the reviewer, while it has one.
    pub session: Option<SessionId>,
    /// What it found last, once it said it.
    pub verdict: Option<Verdict>,
    /// The commit that the user agreed to merge once the review is over, if
    /// it ends well (ADR 0064); empty when they did not.
    pub once_reviewed: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReviewStep {
    /// A reviewer reads it.
    #[default]
    Running,
    /// Its blocking points went back to its author, who corrects them or
    /// says why not, then says that it is ready again.
    Returned,
    /// Nothing more is done: the verdict is what the user is to read.
    Over,
    /// It counts for nothing, for this reason, in words that follow
    /// "because".
    Void(String),
}

impl Review {
    /// Whether the user can merge on it: nothing more is to come of it.
    pub fn is_over(&self) -> bool {
        matches!(self.step, ReviewStep::Over | ReviewStep::Void(_))
    }

    /// The blocking points that the verdict leaves, once it is over.
    pub fn points_open(&self) -> usize {
        match (&self.step, &self.verdict) {
            (ReviewStep::Over, Some(verdict)) => verdict.blocking().count(),
            _ => 0,
        }
    }

    /// What the line of the worktree says of it, after "ready": "being
    /// reviewed", "reviewed · nothing blocks".
    pub fn in_words(&self) -> String {
        match &self.step {
            ReviewStep::Running | ReviewStep::Returned => "being reviewed".to_owned(),
            ReviewStep::Void(why) => format!("not reviewed: {why}"),
            ReviewStep::Over => match &self.verdict {
                Some(verdict) if verdict.outcome == Outcome::Unable => {
                    "not reviewed: its reviewer could not".to_owned()
                }
                Some(verdict) => match verdict.blocking().count() {
                    0 => "reviewed · nothing blocks".to_owned(),
                    1 => "reviewed · 1 point open".to_owned(),
                    count => format!("reviewed · {count} points open"),
                },
                None => "reviewed".to_owned(),
            },
        }
    }
}

/// What a reviewer says of a change, with `gypaete reviewed`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    pub outcome: Outcome,
    /// When it could not review: why.
    pub unable: String,
    /// What the change does, in two or three sentences for someone who does
    /// not read code, in the reviewer's words.
    pub does: String,
    /// Whether it does what was asked, and what is missing.
    pub asked: Asked,
    pub missing: String,
    pub points: Vec<Point>,
    pub tests: ReviewedTests,
    /// What it touches, each in a few words.
    pub touches: Vec<String>,
}

impl Verdict {
    pub fn blocking(&self) -> impl Iterator<Item = &Point> {
        self.points.iter().filter(|point| point.blocking)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing blocks.
    #[default]
    Clear,
    /// Points block.
    Blocking,
    /// It could not review.
    Unable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Asked {
    /// Not said.
    #[default]
    Unknown,
    Yes,
    Partly,
    No,
}

/// One thing a reviewer found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Point {
    /// Its number in the task, which a later review keeps for it.
    pub number: u32,
    /// Whether the user would refuse the merge for it; else it is a note.
    pub blocking: bool,
    /// What would go wrong, and for whom, in one sentence.
    pub what: String,
    /// For the author: where, and why.
    pub details: String,
    /// What its author answered, in its words: why it did not correct it.
    pub answer: String,
}

/// What a change does to the tests, as the reviewer counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewedTests {
    pub added: u32,
    pub changed: u32,
    pub removed: u32,
    pub turned_off: u32,
    /// Each that was removed or turned off.
    pub named: Vec<NamedTest>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NamedTest {
    /// Removed, or else turned off.
    pub removed: bool,
    pub name: String,
    pub why: String,
}

/// What the user is to hear of the review of the work of the agent of a
/// session, on that session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewNews {
    /// The review and what follows it are over: false while a reviewer
    /// reads, and while its points are with this agent.
    pub over: bool,
    /// When it was over, or when it began, in milliseconds since the Unix
    /// epoch.
    pub since_unix_ms: u64,
    /// What there is to tell, such as "nothing blocks".
    pub words: String,
}

/// What the author answers to a point it does not correct.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PointAnswer {
    pub number: u32,
    pub answer: String,
}

pub(crate) fn review_to_wire(review: &Review) -> wire::Review {
    use wire::review::Step;
    let (step, words) = match &review.step {
        ReviewStep::Running => (Step::Running, ""),
        ReviewStep::Returned => (Step::Returned, ""),
        ReviewStep::Over => (Step::Over, ""),
        ReviewStep::Void(why) => (Step::Void, why.as_str()),
    };
    wire::Review {
        step: step as i32,
        words: words.to_owned(),
        round: review.round,
        head: review.head.clone(),
        since_unix_ms: review.since_unix_ms,
        session: name_of_session(review.session.as_ref()),
        verdict: review.verdict.as_ref().map(verdict_to_wire),
        once_reviewed: review.once_reviewed.clone(),
    }
}

pub(crate) fn review_from_wire(review: wire::Review) -> Review {
    use wire::review::Step;
    let step = match Step::try_from(review.step) {
        Ok(Step::Returned) => ReviewStep::Returned,
        Ok(Step::Over) => ReviewStep::Over,
        Ok(Step::Void) => ReviewStep::Void(review.words),
        // What this version does not know is still under way.
        Ok(Step::Running | Step::Unspecified) | Err(_) => ReviewStep::Running,
    };
    Review {
        step,
        round: review.round,
        head: review.head,
        since_unix_ms: review.since_unix_ms,
        session: session_named(review.session),
        verdict: review.verdict.map(verdict_from_wire),
        once_reviewed: review.once_reviewed,
    }
}

pub(crate) fn verdict_to_wire(verdict: &Verdict) -> wire::Verdict {
    use wire::verdict::{Asked as WireAsked, Outcome as WireOutcome};
    wire::Verdict {
        outcome: match verdict.outcome {
            Outcome::Clear => WireOutcome::Clear,
            Outcome::Blocking => WireOutcome::Blocking,
            Outcome::Unable => WireOutcome::Unable,
        } as i32,
        unable: verdict.unable.clone(),
        does: verdict.does.clone(),
        asked: match verdict.asked {
            Asked::Unknown => WireAsked::Unspecified,
            Asked::Yes => WireAsked::Yes,
            Asked::Partly => WireAsked::Partly,
            Asked::No => WireAsked::No,
        } as i32,
        missing: verdict.missing.clone(),
        points: verdict
            .points
            .iter()
            .map(|point| wire::Point {
                number: point.number,
                blocking: point.blocking,
                what: point.what.clone(),
                details: point.details.clone(),
                answer: point.answer.clone(),
            })
            .collect(),
        tests: Some(wire::ReviewedTests {
            added: verdict.tests.added,
            changed: verdict.tests.changed,
            removed: verdict.tests.removed,
            turned_off: verdict.tests.turned_off,
            named: verdict
                .tests
                .named
                .iter()
                .map(|test| wire::NamedTest {
                    removed: test.removed,
                    name: test.name.clone(),
                    why: test.why.clone(),
                })
                .collect(),
        }),
        touches: verdict.touches.clone(),
    }
}

pub(crate) fn verdict_from_wire(verdict: wire::Verdict) -> Verdict {
    use wire::verdict::{Asked as WireAsked, Outcome as WireOutcome};
    let tests = verdict.tests.unwrap_or_default();
    Verdict {
        outcome: match WireOutcome::try_from(verdict.outcome) {
            Ok(WireOutcome::Blocking) => Outcome::Blocking,
            Ok(WireOutcome::Unable) => Outcome::Unable,
            // What it does not know, it does not take for a block.
            Ok(WireOutcome::Clear | WireOutcome::Unspecified) | Err(_) => Outcome::Clear,
        },
        unable: verdict.unable,
        does: verdict.does,
        asked: match WireAsked::try_from(verdict.asked) {
            Ok(WireAsked::Yes) => Asked::Yes,
            Ok(WireAsked::Partly) => Asked::Partly,
            Ok(WireAsked::No) => Asked::No,
            Ok(WireAsked::Unspecified) | Err(_) => Asked::Unknown,
        },
        missing: verdict.missing,
        points: verdict
            .points
            .into_iter()
            .map(|point| Point {
                number: point.number,
                blocking: point.blocking,
                what: point.what,
                details: point.details,
                answer: point.answer,
            })
            .collect(),
        tests: ReviewedTests {
            added: tests.added,
            changed: tests.changed,
            removed: tests.removed,
            turned_off: tests.turned_off,
            named: tests
                .named
                .into_iter()
                .map(|test| NamedTest {
                    removed: test.removed,
                    name: test.name,
                    why: test.why,
                })
                .collect(),
        },
        touches: verdict.touches,
    }
}

pub(crate) fn news_to_wire(news: &ReviewNews) -> wire::ReviewNews {
    wire::ReviewNews {
        over: news.over,
        since_unix_ms: news.since_unix_ms,
        words: news.words.clone(),
    }
}

pub(crate) fn news_from_wire(news: wire::ReviewNews) -> ReviewNews {
    ReviewNews {
        over: news.over,
        since_unix_ms: news.since_unix_ms,
        words: news.words,
    }
}

pub(crate) fn answers_to_wire(answers: &[PointAnswer]) -> Vec<wire::PointAnswer> {
    answers
        .iter()
        .map(|answer| wire::PointAnswer {
            number: answer.number,
            answer: answer.answer.clone(),
        })
        .collect()
}

pub(crate) fn answers_from_wire(answers: Vec<wire::PointAnswer>) -> Vec<PointAnswer> {
    answers
        .into_iter()
        .map(|answer| PointAnswer {
            number: answer.number,
            answer: answer.answer,
        })
        .collect()
}

/// What the author of a change says of it with `gypaete ready`, besides its
/// line, for the review in words (ADR 0059). It is its word only: the page
/// shows it in italics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    /// What changes for the user, in three sentences at most.
    pub for_you: String,
    /// How the user can see it.
    pub how_to_see: String,
    /// What could go wrong.
    pub could_go_wrong: String,
    /// What was not done.
    pub not_done: String,
}

impl Card {
    /// Whether it says nothing.
    pub fn is_empty(&self) -> bool {
        [
            &self.for_you,
            &self.how_to_see,
            &self.could_go_wrong,
            &self.not_done,
        ]
        .iter()
        .all(|part| part.trim().is_empty())
    }
}

pub(crate) fn card_to_wire(card: &Card) -> Option<wire::Card> {
    (!card.is_empty()).then(|| wire::Card {
        for_you: card.for_you.clone(),
        how_to_see: card.how_to_see.clone(),
        could_go_wrong: card.could_go_wrong.clone(),
        not_done: card.not_done.clone(),
    })
}

pub(crate) fn card_from_wire(card: Option<wire::Card>) -> Card {
    let card = card.unwrap_or_default();
    Card {
        for_you: card.for_you,
        how_to_see: card.how_to_see,
        could_go_wrong: card.could_go_wrong,
        not_done: card.not_done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict() -> Verdict {
        Verdict {
            outcome: Outcome::Blocking,
            unable: String::new(),
            does: "The wheel scrolls the history.".to_owned(),
            asked: Asked::Partly,
            missing: "the touchpad".to_owned(),
            points: vec![
                Point {
                    number: 1,
                    blocking: true,
                    what: "A user who scrolls fast loses their place.".to_owned(),
                    details: "view.rs:40, the lines are counted twice".to_owned(),
                    answer: "On purpose: it is what the terminal does.".to_owned(),
                },
                Point {
                    number: 2,
                    blocking: false,
                    what: "Nobody: the comment is out of date.".to_owned(),
                    ..Point::default()
                },
            ],
            tests: ReviewedTests {
                added: 2,
                changed: 1,
                removed: 1,
                turned_off: 0,
                named: vec![NamedTest {
                    removed: true,
                    name: "scrolls_by_three".to_owned(),
                    why: "it tested what was replaced".to_owned(),
                }],
            },
            touches: vec!["what the user sees".to_owned(), "tests".to_owned()],
        }
    }

    #[test]
    fn a_review_goes_and_comes_back_as_it_was() {
        for step in [
            ReviewStep::Running,
            ReviewStep::Returned,
            ReviewStep::Over,
            ReviewStep::Void("it changed the worktree".to_owned()),
        ] {
            let review = Review {
                step,
                round: 2,
                head: "16e6af1".to_owned(),
                since_unix_ms: 1_798_000_000_000,
                session: Some(SessionId::new("12")),
                verdict: Some(verdict()),
                once_reviewed: "16e6af1".to_owned(),
            };
            assert_eq!(review_from_wire(review_to_wire(&review)), review);
        }
        let news = ReviewNews {
            over: true,
            since_unix_ms: 4,
            words: "nothing blocks".to_owned(),
        };
        assert_eq!(news_from_wire(news_to_wire(&news)), news);
        let answers = vec![PointAnswer {
            number: 3,
            answer: "It is on purpose.".to_owned(),
        }];
        assert_eq!(answers_from_wire(answers_to_wire(&answers)), answers);
    }

    #[test]
    fn the_line_says_how_far_the_review_is() {
        let review = |step, outcome, blocking: &[bool]| Review {
            step,
            verdict: Some(Verdict {
                outcome,
                points: blocking
                    .iter()
                    .map(|&blocking| Point {
                        blocking,
                        ..Point::default()
                    })
                    .collect(),
                ..Verdict::default()
            }),
            ..Review::default()
        };
        let said = |step, outcome, blocking| review(step, outcome, blocking).in_words();
        assert_eq!(
            said(ReviewStep::Running, Outcome::Clear, &[]),
            "being reviewed"
        );
        assert_eq!(
            said(ReviewStep::Returned, Outcome::Blocking, &[true]),
            "being reviewed"
        );
        assert_eq!(
            said(ReviewStep::Over, Outcome::Clear, &[false]),
            "reviewed · nothing blocks"
        );
        assert_eq!(
            said(ReviewStep::Over, Outcome::Blocking, &[true, false, true]),
            "reviewed · 2 points open"
        );
        assert_eq!(
            said(ReviewStep::Over, Outcome::Unable, &[]),
            "not reviewed: its reviewer could not"
        );
        assert_eq!(
            said(
                ReviewStep::Void("it changed the worktree".to_owned()),
                Outcome::Clear,
                &[]
            ),
            "not reviewed: it changed the worktree"
        );
        assert_eq!(
            review(ReviewStep::Over, Outcome::Blocking, &[true]).points_open(),
            1
        );
        assert_eq!(
            review(ReviewStep::Returned, Outcome::Blocking, &[true]).points_open(),
            0
        );
    }
}
