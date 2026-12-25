//! What the window says of the review of the work of a worktree, by an
//! agent that did not write it (ADR 0058): on the line of the worktree, and
//! in the question that merges it.

mod page;

pub(crate) use page::{Facts, GOOD_TO_KNOW, Page, ToLookAt, Who, page};

use gypaete_client::{Asked, Outcome, Review, ReviewStep, SessionInfo};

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

/// What the question that merges a worktree says of its review, on a row
/// under what its author said: what its reviewer found, or that it has not
/// finished.
pub(crate) fn in_the_question(review: &Review) -> String {
    let verdict = review.verdict.as_ref();
    match &review.step {
        ReviewStep::Running => "Its review is not over: another agent reads the change, and what \
                                it finds is not known yet."
            .to_owned(),
        ReviewStep::Returned => "Its review is not over: its author has blocking points of its \
                                 reviewer to correct."
            .to_owned(),
        ReviewStep::Void(why) => format!("It was not reviewed: {why}."),
        ReviewStep::Over => match verdict {
            Some(verdict) if verdict.outcome == Outcome::Unable => {
                format!("Its reviewer could not review it: {}", verdict.unable)
            }
            Some(verdict) => {
                let mut text = format!("Its reviewer: {}.", review.in_words());
                let missing = match verdict.asked {
                    Asked::Partly => Some("it does part of what was asked"),
                    Asked::No => Some("it does not do what was asked"),
                    Asked::Yes | Asked::Unknown => None,
                };
                if let Some(missing) = missing {
                    text.push_str(&format!(" It finds that {missing}: {}.", verdict.missing));
                }
                for point in verdict.blocking() {
                    text.push_str(&format!("\n{}. {}", point.number, point.what));
                    if !point.answer.is_empty() {
                        text.push_str(&format!(" Its author answered: {}", point.answer));
                    }
                }
                text
            }
            None => "Its reviewer found nothing to say.".to_owned(),
        },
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
    use gypaete_client::{Point, Verdict};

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
        assert!(in_the_question(&running).starts_with("Its review is not over"));

        let clear = over(Vec::new());
        assert_eq!(
            on_the_line(&clear),
            ("reviewed · nothing blocks".to_owned(), Tone::Finished)
        );
        assert_eq!(
            in_the_question(&clear),
            "Its reviewer: reviewed · nothing blocks."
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
        assert_eq!(
            in_the_question(&blocking),
            "Its reviewer: reviewed · 2 points open.\n1. The wheel scrolls the wrong way. Its \
             author answered: It is what terminals do.\n2. A test was turned off."
        );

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
        assert_eq!(
            in_the_question(&void),
            "It was not reviewed: its worktree changed."
        );
    }
}
