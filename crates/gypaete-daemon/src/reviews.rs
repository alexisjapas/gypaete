//! The review of the work of a worktree by an agent that did not write it
//! (ADR 0058): what is kept of it beside what is ready, and how one review
//! follows another.
//!
//! A task has three reviews at most. Each is about the commit that is
//! ready; from the second on, about what its author changed since the one
//! before, with what it answered to the points it did not correct. Nothing
//! here runs git or touches the disk.

use gypaete_agents::review::MOST_ROUNDS;
use gypaete_proto::{
    Asked, NamedTest, Outcome, Point, PointAnswer, Review, ReviewNews, ReviewStep, ReviewedTests,
    SessionId, Verdict,
};
use serde_json::{Value, json};

/// The longest that what a reviewer writes is kept in, in characters, for
/// each thing it says, and how many points are kept: what is longer is
/// not for the user to read.
const LONGEST_TEXT: usize = 2000;
const MOST_POINTS: usize = 30;

/// What is kept of the review of a worktree, with what is ready there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) review: Review,
    /// The session of the author, which the blocking points go back to.
    pub(crate) author: Option<SessionId>,
    /// From the second review: the commit the one before read.
    pub(crate) since: String,
    /// Every point raised in the task before this review, with what the
    /// author answered.
    pub(crate) earlier: Vec<Point>,
    /// Where it is merged by itself once its review ends well, when the user
    /// agreed to it ahead (ADR 0064): the commit is `review.once_reviewed`.
    pub(crate) agreed: Option<Agreed>,
}

/// The worktree that the user agreed to merge once it is reviewed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Agreed {
    pub(crate) repository: String,
    pub(crate) worktree: String,
}

/// What comes of a worktree said to be ready again, for its review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// A review begins: the first, or one about what changed.
    Begin {
        round: u32,
        since: String,
        earlier: Vec<Point>,
    },
    /// What was found holds as it is: nothing of the author's changed, or
    /// the task had all its reviews.
    Keep(Box<Kept>),
}

impl Kept {
    /// What the user is to hear of it, on the session of its author.
    pub(crate) fn news(&self) -> ReviewNews {
        let over = self.review.is_over();
        ReviewNews {
            over,
            since_unix_ms: self.review.since_unix_ms,
            words: if over {
                self.review.in_words()
            } else {
                String::new()
            },
        }
    }

    /// Every point raised so far, the latest of each number, with the
    /// answers of the author.
    fn all_points(&self) -> Vec<Point> {
        let mut points = self.earlier.clone();
        let found = self
            .review
            .verdict
            .iter()
            .flat_map(|verdict| &verdict.points);
        for point in found {
            points.retain(|earlier| earlier.number != point.number);
            points.push(point.clone());
        }
        points.sort_by_key(|point| point.number);
        points
    }
}

/// What follows `before`, the review the worktree had, once its author said
/// again that it is ready, with these `answers`. `changed` is whether the
/// author changed anything since the commit that review read, besides
/// what came from the main working tree.
pub(crate) fn next(before: Option<&Kept>, answers: &[PointAnswer], changed: bool) -> Next {
    let Some(before) = before else {
        return Next::Begin {
            round: 1,
            since: String::new(),
            earlier: Vec::new(),
        };
    };
    let answered = |mut point: Point| {
        if let Some(answer) = answers.iter().find(|answer| answer.number == point.number) {
            point.answer = in_one_piece(&answer.answer);
        }
        point
    };
    match &before.review.step {
        // It gave nothing: it is done again, as it was to be.
        ReviewStep::Running | ReviewStep::Void(_) => Next::Begin {
            round: before.review.round.max(1),
            since: before.since.clone(),
            earlier: before.earlier.clone(),
        },
        ReviewStep::Over if !changed || before.review.round >= MOST_ROUNDS => {
            let mut kept = before.clone();
            if let Some(verdict) = &mut kept.review.verdict {
                verdict.points = std::mem::take(&mut verdict.points)
                    .into_iter()
                    .map(answered)
                    .collect();
            }
            Next::Keep(Box::new(kept))
        }
        ReviewStep::Returned if before.review.round >= MOST_ROUNDS => {
            let mut kept = before.clone();
            kept.review.step = ReviewStep::Over;
            Next::Keep(Box::new(kept))
        }
        ReviewStep::Over | ReviewStep::Returned => Next::Begin {
            round: before.review.round + 1,
            since: before.review.head.clone(),
            earlier: before.all_points().into_iter().map(answered).collect(),
        },
    }
}

/// Whether a worktree that the user agreed to merge once reviewed goes now,
/// by itself (ADR 0064): its review of the commit that is `ready` ended well.
/// The check is run on the merge, as on any other.
pub(crate) fn goes_once_reviewed(review: &Review, ready: &str) -> bool {
    !ready.is_empty() && review.once_reviewed == ready && ended_well(review)
}

/// Whether a review is over and leaves nothing for the user to decide:
/// nothing blocks, the work does all that was asked, and no test was removed
/// or turned off.
pub(crate) fn ended_well(review: &Review) -> bool {
    let Some(verdict) = &review.verdict else {
        return false;
    };
    let tests = &verdict.tests;
    review.step == ReviewStep::Over
        && verdict.outcome == Outcome::Clear
        && verdict.blocking().next().is_none()
        && verdict.asked == Asked::Yes
        && tests.removed == 0
        && tests.turned_off == 0
        && tests.named.is_empty()
}

/// What becomes of a review once its reviewer said what it found: its
/// points numbered for the task and given what the author answered, and
/// where it goes. `can_go_back` is whether its author can be written to.
pub(crate) fn settle(
    mut verdict: Verdict,
    earlier: &[Point],
    round: u32,
    can_go_back: bool,
) -> (Verdict, ReviewStep) {
    verdict.points.truncate(MOST_POINTS);
    let mut highest = earlier.iter().map(|point| point.number).max().unwrap_or(0);
    let mut used: Vec<u32> = Vec::new();
    for point in &mut verdict.points {
        let before = earlier
            .iter()
            .find(|earlier| earlier.number == point.number);
        match before {
            // A point is kept once, whatever the reviewer wrote.
            Some(before) if !used.contains(&point.number) => {
                point.answer.clone_from(&before.answer);
            }
            _ => {
                highest += 1;
                point.number = highest;
                point.answer.clear();
            }
        }
        used.push(point.number);
    }
    let verdict = cleaned(verdict);
    let blocking: Vec<&Point> = verdict.blocking().collect();
    // A point that its author contests and that the reviewer keeps goes to
    // the user at once.
    let contested = blocking.iter().any(|point| !point.answer.is_empty());
    let step = if verdict.outcome == Outcome::Unable
        || blocking.is_empty()
        || contested
        || round >= MOST_ROUNDS
        || !can_go_back
    {
        ReviewStep::Over
    } else {
        ReviewStep::Returned
    };
    (verdict, step)
}

/// A verdict as it is kept: what is said in it is cut where it is too long.
fn cleaned(verdict: Verdict) -> Verdict {
    let text = |text: String| cut(&text);
    Verdict {
        unable: text(verdict.unable),
        does: text(verdict.does),
        missing: text(verdict.missing),
        points: verdict
            .points
            .into_iter()
            .map(|point| Point {
                what: text(point.what),
                details: text(point.details),
                ..point
            })
            .collect(),
        touches: verdict.touches.into_iter().map(text).collect(),
        ..verdict
    }
}

fn cut(text: &str) -> String {
    if text.chars().count() <= LONGEST_TEXT {
        return text.to_owned();
    }
    let kept: String = text.chars().take(LONGEST_TEXT - 1).collect();
    format!("{}…", kept.trim_end())
}

/// An answer of the author as it is kept: on one line.
fn in_one_piece(text: &str) -> String {
    cut(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

// ------------------------------------------------------------- The file

pub(crate) fn to_json(kept: &Kept) -> Value {
    let review = &kept.review;
    let (step, words) = match &review.step {
        ReviewStep::Running => ("running", ""),
        ReviewStep::Returned => ("returned", ""),
        ReviewStep::Over => ("over", ""),
        ReviewStep::Void(why) => ("void", why.as_str()),
    };
    json!({
        "step": step,
        "words": words,
        "round": review.round,
        "head": review.head,
        "since_unix_ms": review.since_unix_ms,
        "session": review.session.as_ref().map(SessionId::as_str),
        "author": kept.author.as_ref().map(SessionId::as_str),
        "since": kept.since,
        "verdict": review.verdict.as_ref().map(verdict_to_json),
        "earlier": kept.earlier.iter().map(point_to_json).collect::<Vec<_>>(),
        "once_reviewed": kept.agreed.as_ref().map(|agreed| json!({
            "head": review.once_reviewed,
            "repository": agreed.repository,
            "worktree": agreed.worktree,
        })),
    })
}

pub(crate) fn from_json(value: &Value) -> Result<Kept, String> {
    let text = |key: &str| string(value, key);
    let step = match text("step").as_str() {
        "running" => ReviewStep::Running,
        "returned" => ReviewStep::Returned,
        "over" => ReviewStep::Over,
        "void" => ReviewStep::Void(text("words")),
        other => return Err(format!("a review in it is {other:?}, which is no step")),
    };
    let session = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(SessionId::new)
    };
    let once = value.get("once_reviewed").filter(|once| once.is_object());
    Ok(Kept {
        review: Review {
            step,
            round: number(value, "round"),
            head: text("head"),
            since_unix_ms: value
                .get("since_unix_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            session: session("session"),
            verdict: value
                .get("verdict")
                .filter(|verdict| !verdict.is_null())
                .map(verdict_from_json)
                .transpose()?,
            once_reviewed: once.map(|once| string(once, "head")).unwrap_or_default(),
        },
        author: session("author"),
        since: text("since"),
        earlier: array(value, "earlier").map(point_from_json).collect(),
        agreed: once.map(|once| Agreed {
            repository: string(once, "repository"),
            worktree: string(once, "worktree"),
        }),
    })
}

fn verdict_to_json(verdict: &Verdict) -> Value {
    let tests = &verdict.tests;
    json!({
        "outcome": match verdict.outcome {
            Outcome::Clear => "clear",
            Outcome::Blocking => "blocking",
            Outcome::Unable => "unable",
        },
        "unable": verdict.unable,
        "does": verdict.does,
        "asked": match verdict.asked {
            Asked::Unknown => "",
            Asked::Yes => "yes",
            Asked::Partly => "partly",
            Asked::No => "no",
        },
        "missing": verdict.missing,
        "points": verdict.points.iter().map(point_to_json).collect::<Vec<_>>(),
        "tests": {
            "added": tests.added,
            "changed": tests.changed,
            "removed": tests.removed,
            "turned_off": tests.turned_off,
            "named": tests.named.iter().map(|test| json!({
                "removed": test.removed,
                "name": test.name,
                "why": test.why,
            })).collect::<Vec<_>>(),
        },
        "touches": verdict.touches,
    })
}

fn verdict_from_json(value: &Value) -> Result<Verdict, String> {
    let text = |key: &str| string(value, key);
    let outcome = match text("outcome").as_str() {
        "clear" => Outcome::Clear,
        "blocking" => Outcome::Blocking,
        "unable" => Outcome::Unable,
        other => return Err(format!("a verdict in it is {other:?}, which is none")),
    };
    let asked = match text("asked").as_str() {
        "yes" => Asked::Yes,
        "partly" => Asked::Partly,
        "no" => Asked::No,
        _ => Asked::Unknown,
    };
    let tests = value.get("tests").unwrap_or(&Value::Null);
    Ok(Verdict {
        outcome,
        unable: text("unable"),
        does: text("does"),
        asked,
        missing: text("missing"),
        points: array(value, "points").map(point_from_json).collect(),
        tests: ReviewedTests {
            added: number(tests, "added"),
            changed: number(tests, "changed"),
            removed: number(tests, "removed"),
            turned_off: number(tests, "turned_off"),
            named: array(tests, "named")
                .map(|test| NamedTest {
                    removed: test.get("removed").and_then(Value::as_bool).unwrap_or(true),
                    name: string(test, "name"),
                    why: string(test, "why"),
                })
                .collect(),
        },
        touches: array(value, "touches")
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    })
}

fn point_to_json(point: &Point) -> Value {
    json!({
        "number": point.number,
        "blocking": point.blocking,
        "what": point.what,
        "details": point.details,
        "answer": point.answer,
    })
}

fn point_from_json(value: &Value) -> Point {
    Point {
        number: number(value, "number"),
        blocking: value
            .get("blocking")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        what: string(value, "what"),
        details: string(value, "details"),
        answer: string(value, "answer"),
    }
}

fn string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn number(value: &Value, key: &str) -> u32 {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(0)
}

fn array<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(number: u32, blocking: bool, answer: &str) -> Point {
        Point {
            number,
            blocking,
            what: format!("point {number}"),
            details: "here".to_owned(),
            answer: answer.to_owned(),
        }
    }

    fn verdict(points: Vec<Point>) -> Verdict {
        let blocks = points.iter().any(|point| point.blocking);
        Verdict {
            outcome: if blocks {
                Outcome::Blocking
            } else {
                Outcome::Clear
            },
            does: "It does this.".to_owned(),
            asked: Asked::Yes,
            points,
            touches: vec!["tests".to_owned()],
            ..Verdict::default()
        }
    }

    fn kept(step: ReviewStep, round: u32, points: Vec<Point>) -> Kept {
        Kept {
            review: Review {
                step,
                round,
                head: "aaaa".to_owned(),
                since_unix_ms: 5,
                session: Some(SessionId::new("9")),
                verdict: Some(verdict(points)),
                once_reviewed: String::new(),
            },
            author: Some(SessionId::new("7")),
            since: "0000".to_owned(),
            earlier: vec![point(1, true, "")],
            agreed: None,
        }
    }

    #[test]
    fn what_is_kept_is_read_again() {
        for step in [
            ReviewStep::Running,
            ReviewStep::Returned,
            ReviewStep::Over,
            ReviewStep::Void("it changed the worktree".to_owned()),
        ] {
            let mut kept = kept(step, 2, vec![point(2, true, "on purpose")]);
            kept.review.once_reviewed = "aaaa".to_owned();
            kept.agreed = Some(Agreed {
                repository: "app".to_owned(),
                worktree: "fix".to_owned(),
            });
            if let Some(verdict) = &mut kept.review.verdict {
                verdict.tests = ReviewedTests {
                    added: 1,
                    changed: 2,
                    removed: 1,
                    turned_off: 1,
                    named: vec![
                        NamedTest {
                            removed: true,
                            name: "a".to_owned(),
                            why: "gone".to_owned(),
                        },
                        NamedTest {
                            removed: false,
                            name: "b".to_owned(),
                            why: "slow".to_owned(),
                        },
                    ],
                };
            }
            assert_eq!(from_json(&to_json(&kept)), Ok(kept));
        }
        let running = Kept::default();
        assert_eq!(from_json(&to_json(&running)), Ok(running));
        assert!(from_json(&json!({"step": "lost"})).is_err());
    }

    #[test]
    fn the_first_review_begins_and_the_next_ones_read_what_changed() {
        assert_eq!(
            next(None, &[], true),
            Next::Begin {
                round: 1,
                since: String::new(),
                earlier: Vec::new(),
            }
        );
        let returned = kept(ReviewStep::Returned, 1, vec![point(2, true, "")]);
        let answers = [PointAnswer {
            number: 2,
            answer: "It is\n on purpose.".to_owned(),
        }];
        assert_eq!(
            next(Some(&returned), &answers, true),
            Next::Begin {
                round: 2,
                since: "aaaa".to_owned(),
                earlier: vec![point(1, true, ""), point(2, true, "It is on purpose.")],
            }
        );
        // Only answers, and nothing changed: the reviewer reads them.
        assert!(matches!(
            next(Some(&returned), &answers, false),
            Next::Begin { round: 2, .. }
        ));
    }

    #[test]
    fn what_was_found_holds_when_nothing_changed_or_the_reviews_are_spent() {
        let over = kept(ReviewStep::Over, 1, Vec::new());
        assert_eq!(
            next(Some(&over), &[], false),
            Next::Keep(Box::new(over.clone()))
        );
        let spent = kept(ReviewStep::Over, 3, Vec::new());
        assert_eq!(next(Some(&spent), &[], true), Next::Keep(Box::new(spent)));
        let returned = kept(ReviewStep::Returned, 3, vec![point(2, true, "")]);
        let Next::Keep(kept_as_is) = next(Some(&returned), &[], true) else {
            panic!("a fourth review began");
        };
        assert_eq!(kept_as_is.review.step, ReviewStep::Over);
        // A review that gave nothing is done again, as it was to be.
        let void = kept(ReviewStep::Void("it ended".to_owned()), 2, Vec::new());
        assert_eq!(
            next(Some(&void), &[], true),
            Next::Begin {
                round: 2,
                since: "0000".to_owned(),
                earlier: vec![point(1, true, "")],
            }
        );
    }

    #[test]
    fn points_are_numbered_for_the_task_and_keep_their_answers() {
        let earlier = [point(1, true, ""), point(2, true, "On purpose.")];
        let found = verdict(vec![
            point(2, true, ""),
            point(0, false, ""),
            point(9, true, ""),
            point(2, false, ""),
        ]);
        let (verdict, step) = settle(found, &earlier, 2, true);
        let numbers: Vec<(u32, &str)> = verdict
            .points
            .iter()
            .map(|point| (point.number, point.answer.as_str()))
            .collect();
        assert_eq!(numbers, [(2, "On purpose."), (3, ""), (4, ""), (5, "")]);
        // Point 2 is contested and kept: it goes to the user at once.
        assert_eq!(step, ReviewStep::Over);
    }

    #[test]
    fn blocking_points_go_back_to_the_author_while_reviews_are_left() {
        let blocking = || verdict(vec![point(0, true, "")]);
        assert_eq!(settle(blocking(), &[], 1, true).1, ReviewStep::Returned);
        assert_eq!(settle(blocking(), &[], 2, true).1, ReviewStep::Returned);
        assert_eq!(settle(blocking(), &[], 3, true).1, ReviewStep::Over);
        assert_eq!(settle(blocking(), &[], 1, false).1, ReviewStep::Over);
        let notes = verdict(vec![point(0, false, "")]);
        assert_eq!(settle(notes, &[], 1, true).1, ReviewStep::Over);
        let unable = Verdict {
            outcome: Outcome::Unable,
            unable: "no commit".to_owned(),
            ..Verdict::default()
        };
        assert_eq!(settle(unable, &[], 1, true).1, ReviewStep::Over);
    }

    #[test]
    fn the_user_hears_of_a_review_once_it_is_over() {
        let mut review = kept(ReviewStep::Running, 1, Vec::new());
        assert_eq!(
            review.news(),
            ReviewNews {
                over: false,
                since_unix_ms: 5,
                words: String::new(),
            }
        );
        review.review.step = ReviewStep::Over;
        assert_eq!(review.news().words, "reviewed · nothing blocks");
        assert!(review.news().over);
    }
    #[test]
    fn what_was_agreed_ahead_goes_only_when_the_review_ends_well() {
        let mut review = kept(ReviewStep::Over, 1, Vec::new()).review;
        if let Some(verdict) = &mut review.verdict {
            verdict.outcome = Outcome::Clear;
            verdict.asked = Asked::Yes;
        }
        // Not agreed to.
        assert!(!goes_once_reviewed(&review, "aaaa"));
        review.once_reviewed = "aaaa".to_owned();
        assert!(goes_once_reviewed(&review, "aaaa"));
        // Another commit is ready now.
        assert!(!goes_once_reviewed(&review, "bbbb"));
        let mut not_yet = review.clone();
        not_yet.step = ReviewStep::Running;
        assert!(!goes_once_reviewed(&not_yet, "aaaa"));
        let mut void = review.clone();
        void.step = ReviewStep::Void("it ended".to_owned());
        assert!(!goes_once_reviewed(&void, "aaaa"));
        let spoilt: [fn(&mut Verdict); 4] = [
            |verdict| verdict.points = vec![point(1, true, "")],
            |verdict| verdict.asked = Asked::Partly,
            |verdict| verdict.tests.turned_off = 1,
            |verdict| verdict.outcome = Outcome::Unable,
        ];
        for spoil in spoilt {
            let mut worse = review.clone();
            spoil(worse.verdict.as_mut().expect("a verdict"));
            assert!(!goes_once_reviewed(&worse, "aaaa"), "{worse:?}");
        }
        // A note is for the owner, and holds nothing back.
        let mut noted = review.clone();
        noted.verdict.as_mut().expect("a verdict").points = vec![point(1, false, "")];
        assert!(goes_once_reviewed(&noted, "aaaa"));
    }
}
