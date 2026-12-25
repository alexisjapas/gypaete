//! What the window says of the review of the work of a worktree, by an
//! agent that did not write it (ADR 0058): on the line of the worktree, and
//! in the question that merges it, and in words (ADR 0059).

mod page;

pub(crate) use page::{Drawn, Facts, GOOD_TO_KNOW, Page, ToLookAt, Who, page};

use gypaete_client::{Review, ReviewStep, SessionInfo};

use crate::status::Tone;

/// What the line of a worktree that is ready says, and how much it asks of
/// the user: "ready · being reviewed" while that goes on.
pub(crate) fn on_the_line(review: &Review) -> (String, Tone) {
    match review.step {
        ReviewStep::Running | ReviewStep::Returned => {
            ("ready · being reviewed".to_owned(), Tone::Busy)
        }
        // Why is in the question that merges it.
        ReviewStep::Void(_) => ("ready · not reviewed".to_owned(), Tone::Finished),
        ReviewStep::Over => (review.in_words(), Tone::Finished),
    }
}

/// Why a worktree that is ready is not ticked at first among those merged
/// together: its review is not over, or it found what blocks.
pub(crate) fn holds_back(review: &Review) -> Option<&'static str> {
    match review.step {
        ReviewStep::Running | ReviewStep::Returned => Some("its review is not over"),
        ReviewStep::Over if review.points_open() > 0 => Some("its reviewer found what blocks"),
        ReviewStep::Over | ReviewStep::Void(_) => None,
    }
}

/// Whether a tab is the reviewer of its worktree: not the agent of it, and
/// what it does holds nothing back.
pub(crate) fn is_reviewer(tab: &SessionInfo) -> bool {
    tab.is_reviewer()
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Asked, Outcome, Point, Verdict};

    use super::*;

    fn over(points: Vec<Point>) -> Review {
        Review {
            step: ReviewStep::Over,
            verdict: Some(Verdict {
                outcome: if points.iter().any(|point| point.blocking) {
                    Outcome::Blocking
                } else {
                    Outcome::Clear
                },
                points,
                asked: Asked::Yes,
                ..Verdict::default()
            }),
            ..Review::default()
        }
    }

    #[test]
    fn the_line_and_the_question_say_how_far_the_review_is() {
        let running = Review::default();
        assert_eq!(
            on_the_line(&running),
            ("ready · being reviewed".to_owned(), Tone::Busy)
        );

        let clear = over(Vec::new());
        assert_eq!(
            on_the_line(&clear),
            ("reviewed · nothing blocks".to_owned(), Tone::Finished)
        );

        let blocking = over(vec![
            Point {
                number: 1,
                blocking: true,
                what: "The wheel scrolls the wrong way.".to_owned(),
                answer: "It is what terminals do.".to_owned(),
                ..Point::default()
            },
            Point {
                number: 2,
                blocking: true,
                what: "A test was turned off.".to_owned(),
                ..Point::default()
            },
        ]);
        assert_eq!(on_the_line(&blocking).0, "reviewed · 2 points open");

        let void = Review {
            step: ReviewStep::Void("its worktree changed".to_owned()),
            ..Review::default()
        };
        assert_eq!(on_the_line(&void).0, "ready · not reviewed");
        assert_eq!(holds_back(&running), Some("its review is not over"));
        assert_eq!(
            holds_back(&blocking),
            Some("its reviewer found what blocks")
        );
        assert_eq!(holds_back(&clear), None);
        assert_eq!(holds_back(&void), None);
    }
}
