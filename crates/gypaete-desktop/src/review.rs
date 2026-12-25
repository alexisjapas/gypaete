//! What the window says of the review of the work of a worktree, by an
//! agent that did not write it (ADR 0058): on the line of the worktree, and
//! in the question that merges it, and in words (ADR 0059).

mod page;

pub(crate) use page::{Drawn, Facts, GOOD_TO_KNOW, Page, ToLookAt, Who, page};

use gypaete_client::{Review, ReviewStep, SessionInfo};

use crate::status::{self, Mark, Tone};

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

/// Whether something makes the review of a worktree go on, among its `tabs`,
/// so that "Merge" waits for it (ADR 0064): its reviewer reads, or its
/// points are with its author, whose program runs. A reviewer that waits for
/// the user, that ended or that is gone holds nothing back.
pub(crate) fn at_work(review: &Review, tabs: &[&SessionInfo]) -> bool {
    match review.step {
        ReviewStep::Running => {
            let reviewer =
                (review.session.as_ref()).and_then(|id| tabs.iter().find(|tab| tab.id == *id));
            reviewer.is_some_and(|reviewer| {
                matches!(
                    status::mark(reviewer),
                    Mark::Program | Mark::Idle | Mark::Working
                )
            })
        }
        ReviewStep::Returned => tabs.iter().any(|tab| {
            !tab.is_reviewer() && !tab.agent.is_empty() && !tab.stopped && tab.exit.is_none()
        }),
        ReviewStep::Over | ReviewStep::Void(_) => false,
    }
}

/// Why a worktree that is ready is not ticked at first among those merged
/// together: its review goes on, as [`at_work`] says, or it found what
/// blocks. The same as what keeps "Merge" from its line.
pub(crate) fn holds_back(review: &Review, at_work: bool) -> Option<&'static str> {
    if at_work {
        return Some("its review is not over");
    }
    (review.step == ReviewStep::Over && review.points_open() > 0)
        .then_some("its reviewer found what blocks")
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
        assert_eq!(holds_back(&running, true), Some("its review is not over"));
        // One that hangs is as one that is over.
        assert_eq!(holds_back(&running, false), None);
        assert_eq!(
            holds_back(&blocking, false),
            Some("its reviewer found what blocks")
        );
        assert_eq!(holds_back(&clear, false), None);
        assert_eq!(holds_back(&void, false), None);
    }

    #[test]
    fn merge_waits_only_for_a_review_that_goes_on() {
        use gypaete_client::{Exit, SessionId, SessionReview, Status};

        let tab = |id: &str, status: Status| SessionInfo {
            agent: "claude".to_owned(),
            status,
            ..crate::places::tests::session(id, 1, "app", "fix")
        };
        let reviewer = |status: Status| SessionInfo {
            review: Some(SessionReview::Reviewer),
            ..tab("9", status)
        };
        let author = tab("7", Status::Done);
        let running = Review {
            session: Some(SessionId::new("9")),
            ..Review::default()
        };
        for (status, waits) in [
            (Status::Idle, true),
            (Status::Working, true),
            // A permission, or the limits of the account.
            (Status::Waiting, false),
            // It ended its turn without a verdict.
            (Status::Done, false),
        ] {
            let reviewer = reviewer(status);
            assert_eq!(
                at_work(&running, &[&author, &reviewer]),
                waits,
                "{status:?}"
            );
        }
        let mut ended = reviewer(Status::Working);
        ended.exit = Some(Exit { code: Some(0) });
        assert!(!at_work(&running, &[&author, &ended]));
        let mut stopped = reviewer(Status::Working);
        stopped.stopped = true;
        assert!(!at_work(&running, &[&author, &stopped]));
        // Gone, as after the daemon was started again, or not there yet.
        assert!(!at_work(&running, &[&author]));
        assert!(!at_work(&Review::default(), &[&author]));

        let returned = Review {
            step: ReviewStep::Returned,
            ..running.clone()
        };
        assert!(at_work(&returned, &[&author]));
        let mut gone = author.clone();
        gone.exit = Some(Exit { code: Some(0) });
        assert!(!at_work(&returned, &[&gone]));
        assert!(!at_work(
            &over(Vec::new()),
            &[&author, &reviewer(Status::Working)]
        ));
    }
}
