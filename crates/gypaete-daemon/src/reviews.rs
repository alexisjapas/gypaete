//! The review of the work of a worktree by an agent that did not write it
//! (ADR 0058): what is kept of it beside what is ready, and how one review
//! follows another.
//!
//! A task has three reviews at most. Each is about the commit that is
//! ready; from the second on, about what its author changed since the one
//! before, with what it answered to the points it did not correct. How it
//! resolved conflicts with the main branch is reviewed apart, and counts
//! apart: twice at most. Nothing here runs git or touches the disk.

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
    /// When the last review is only about how conflicts were resolved.
    pub(crate) resolution: Option<Resolution>,
    /// The author changed more than that once the task had all its reviews:
    /// no reviewer read it, whatever the last one found.
    pub(crate) unread: bool,
}

/// How an author resolved the conflicts of its change with the main branch,
/// once the change itself was reviewed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Resolution {
    /// The branch it took in, as its author is told of it.
    pub(crate) base_branch: String,
    /// The commit that the last review before it read.
    pub(crate) reviewed: String,
    /// The merge commits that resolved something by hand, and the files that
    /// are not as git merges them by itself.
    pub(crate) merges: Vec<String>,
    pub(crate) files: Vec<String>,
    /// It was read once, and went back to its author.
    pub(crate) again: bool,
    /// What was found before it, which it changes nothing of.
    pub(crate) before: Verdict,
    /// The blocking points that are about it.
    pub(crate) open: Vec<u32>,
}

/// What git tells of what an author did since the last review.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Since {
    /// It changed something, besides what came from the main working tree.
    pub(crate) changed: bool,
    /// What it resolved by hand while it took that in.
    pub(crate) merges: Vec<String>,
    pub(crate) files: Vec<String>,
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
        resolution: Option<Box<Resolution>>,
        /// See [`Kept::unread`].
        unread: bool,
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

    /// What was found, with what the author answers to it now.
    pub(crate) fn answered_verdict(&self, answers: &[PointAnswer]) -> Verdict {
        let mut verdict = self.review.verdict.clone().unwrap_or_default();
        verdict.points = (verdict.points.into_iter())
            .map(|point| with_answer(point, answers))
            .collect();
        verdict
    }

    /// The commit to ask git from, for what the author did since: the last
    /// that was read, but for a resolution that is still being read, which is
    /// looked at as a whole.
    pub(crate) fn read_last(&self) -> &str {
        match &self.resolution {
            Some(resolution) if self.review.step != ReviewStep::Over => &resolution.reviewed,
            _ => &self.review.head,
        }
    }

    /// The blocking points that its author is given: those of this review.
    pub(crate) fn to_give_back(&self) -> Vec<&Point> {
        let blocking = self.review.verdict.iter().flat_map(Verdict::blocking);
        blocking
            .filter(|point| {
                (self.resolution.as_ref())
                    .is_none_or(|resolution| resolution.open.contains(&point.number))
            })
            .collect()
    }

    /// Why a worktree that takes part in a set that goes by itself stops
    /// there, once the review of the commit it has now is over: what was
    /// found in what the user did not agree to yet.
    pub(crate) fn stops_the_set(&self) -> Option<String> {
        let verdict = self.review.verdict.as_ref();
        let unable = verdict.is_some_and(|verdict| verdict.outcome == Outcome::Unable);
        match (&self.review.step, &self.resolution) {
            (ReviewStep::Void(why), Some(_)) => {
                Some(format!("how its agent resolved it was not reviewed: {why}"))
            }
            (ReviewStep::Void(why), None) => Some(format!("it was not reviewed: {why}")),
            (_, Some(resolution)) if !resolution.open.is_empty() => {
                Some("its reviewer found what blocks in how its agent resolved it".to_owned())
            }
            (_, Some(resolution)) if unable && resolution.before.outcome != Outcome::Unable => {
                Some("its reviewer could not review how its agent resolved it".to_owned())
            }
            (_, None) if unable => Some("its reviewer could not review it".to_owned()),
            (_, None) if self.review.points_open() > 0 => {
                Some("its reviewer found what blocks".to_owned())
            }
            _ => None,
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

/// A point with what its author answers to it now, if it does.
fn with_answer(mut point: Point, answers: &[PointAnswer]) -> Point {
    if let Some(answer) = answers.iter().find(|answer| answer.number == point.number) {
        point.answer = in_one_piece(&answer.answer);
    }
    point
}

/// What follows `before`, the review the worktree had, once its author said
/// again that it is ready, with these `answers`. `done` is what the author
/// did since [`Kept::read_last`], with `base_branch` as what it took in.
pub(crate) fn next(
    before: Option<&Kept>,
    answers: &[PointAnswer],
    done: Since,
    base_branch: &str,
) -> Next {
    let Some(before) = before else {
        return Next::Begin {
            round: 1,
            since: String::new(),
            earlier: Vec::new(),
            resolution: None,
            unread: false,
        };
    };
    let Since {
        changed,
        merges,
        files,
    } = done;
    let round = before.review.round;
    let unread = before.unread;
    let resolved = !files.is_empty();
    let answered = |point: Point| with_answer(point, answers);
    // The review of a resolution that is not over is taken up where it was,
    // on what the resolution is now.
    if let Some(resolution) = &before.resolution
        && before.review.step != ReviewStep::Over
    {
        let returned = before.review.step == ReviewStep::Returned;
        if changed && !returned && round < MOST_ROUNDS {
            // More than a resolution now: it is read with the rest.
            return Next::Begin {
                round: round + 1,
                since: resolution.reviewed.clone(),
                earlier: before.earlier.clone(),
                resolution: None,
                unread,
            };
        }
        return Next::Begin {
            round,
            since: if returned {
                before.review.head.clone()
            } else {
                before.since.clone()
            },
            earlier: if returned {
                before.all_points().into_iter().map(answered).collect()
            } else {
                before.earlier.clone()
            },
            resolution: Some(Box::new(Resolution {
                merges: if resolved {
                    merges
                } else {
                    resolution.merges.clone()
                },
                files: if resolved {
                    files
                } else {
                    resolution.files.clone()
                },
                again: resolution.again || returned,
                open: Vec::new(),
                ..resolution.clone()
            })),
            // One that is read again is read with all that changed since.
            unread: unread || changed && !returned,
        };
    }
    match &before.review.step {
        // It gave nothing: it is done again, as it was to be.
        ReviewStep::Running | ReviewStep::Void(_) => Next::Begin {
            round: round.max(1),
            since: before.since.clone(),
            earlier: before.earlier.clone(),
            resolution: None,
            unread,
        },
        // Only the conflicts are new to a reviewer, or all that it still
        // reads: the task had its reviews.
        ReviewStep::Over if resolved && (!changed || round >= MOST_ROUNDS) => Next::Begin {
            round,
            since: before.review.head.clone(),
            earlier: before.all_points().into_iter().map(&answered).collect(),
            resolution: Some(Box::new(Resolution {
                base_branch: base_branch.to_owned(),
                reviewed: before.review.head.clone(),
                merges,
                files,
                again: false,
                before: before.answered_verdict(answers),
                open: Vec::new(),
            })),
            unread: unread || changed,
        },
        ReviewStep::Over if !changed || round >= MOST_ROUNDS => {
            let mut kept = before.clone();
            kept.unread |= changed;
            if kept.review.verdict.is_some() {
                kept.review.verdict = Some(before.answered_verdict(answers));
            }
            Next::Keep(Box::new(kept))
        }
        ReviewStep::Returned if round >= MOST_ROUNDS => {
            let mut kept = before.clone();
            kept.unread |= changed;
            kept.review.step = ReviewStep::Over;
            Next::Keep(Box::new(kept))
        }
        ReviewStep::Over | ReviewStep::Returned => Next::Begin {
            round: round + 1,
            since: before.review.head.clone(),
            earlier: before.all_points().into_iter().map(answered).collect(),
            resolution: None,
            unread,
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
/// What was found of a `resolution` is added to what was found before it.
pub(crate) fn settle(
    mut verdict: Verdict,
    earlier: &[Point],
    round: u32,
    can_go_back: bool,
    resolution: Option<&mut Resolution>,
) -> (Verdict, ReviewStep) {
    if let Some(resolution) = &resolution {
        // Those of the change are with the user already.
        let known = &resolution.before.points;
        (verdict.points).retain(|point| known.iter().all(|other| other.number != point.number));
    }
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
    let last = match &resolution {
        Some(resolution) => resolution.again,
        None => round >= MOST_ROUNDS,
    };
    let step = if verdict.outcome == Outcome::Unable
        || blocking.is_empty()
        || contested
        || last
        || !can_go_back
    {
        ReviewStep::Over
    } else {
        ReviewStep::Returned
    };
    let open: Vec<u32> = blocking.iter().map(|point| point.number).collect();
    let verdict = match resolution {
        Some(resolution) => {
            resolution.open = open;
            added_to(&resolution.before, verdict)
        }
        None => verdict,
    };
    (verdict, step)
}

/// What was found of a change, with what was found of how its conflicts were
/// resolved: the words on the change stay, and the worst of both holds.
fn added_to(before: &Verdict, found: Verdict) -> Verdict {
    let mut verdict = before.clone();
    verdict.points.extend(found.points);
    if found.outcome == Outcome::Unable {
        verdict.outcome = Outcome::Unable;
        verdict.unable = found.unable;
    } else if verdict.outcome != Outcome::Unable {
        verdict.outcome = if verdict.blocking().next().is_some() {
            Outcome::Blocking
        } else {
            Outcome::Clear
        };
    }
    let worse = |asked: Asked| match asked {
        Asked::Unknown | Asked::Yes => 0,
        Asked::Partly => 1,
        Asked::No => 2,
    };
    if worse(found.asked) > worse(verdict.asked) {
        verdict.asked = found.asked;
        verdict.missing = found.missing;
    }
    verdict.tests.added += found.tests.added;
    verdict.tests.changed += found.tests.changed;
    verdict.tests.removed += found.tests.removed;
    verdict.tests.turned_off += found.tests.turned_off;
    verdict.tests.named.extend(found.tests.named);
    verdict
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
        "resolution": kept.resolution.as_ref().map(|resolution| json!({
            "base_branch": resolution.base_branch,
            "reviewed": resolution.reviewed,
            "merges": resolution.merges,
            "files": resolution.files,
            "again": resolution.again,
            "before": verdict_to_json(&resolution.before),
            "open": resolution.open,
        })),
        "unread": kept.unread,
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
        resolution: value
            .get("resolution")
            .filter(|resolution| resolution.is_object())
            .map(resolution_from_json)
            .transpose()?,
        unread: value
            .get("unread")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn resolution_from_json(value: &Value) -> Result<Resolution, String> {
    let strings = |key: &str| -> Vec<String> {
        let all = array(value, key).filter_map(Value::as_str);
        all.map(str::to_owned).collect()
    };
    let numbers = array(value, "open").filter_map(Value::as_u64);
    Ok(Resolution {
        base_branch: string(value, "base_branch"),
        reviewed: string(value, "reviewed"),
        merges: strings("merges"),
        files: strings("files"),
        again: value.get("again").and_then(Value::as_bool).unwrap_or(false),
        before: verdict_from_json(value.get("before").unwrap_or(&Value::Null))?,
        open: numbers
            .filter_map(|number| u32::try_from(number).ok())
            .collect(),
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
            resolution: None,
            unread: false,
        }
    }

    fn changed() -> Since {
        Since {
            changed: true,
            ..Since::default()
        }
    }

    fn resolved() -> Since {
        Since {
            changed: false,
            merges: vec!["bbbb".to_owned()],
            files: vec!["notes".to_owned()],
        }
    }

    /// The review that begins of how conflicts were resolved after `before`.
    fn resolving(before: &Kept, answers: &[PointAnswer], done: Since) -> Kept {
        let Next::Begin {
            round,
            since,
            earlier,
            resolution,
            unread,
        } = next(Some(before), answers, done, "main")
        else {
            panic!("nothing is read");
        };
        assert!(resolution.is_some(), "the change is read again");
        Kept {
            review: Review {
                step: ReviewStep::Running,
                round,
                head: "cccc".to_owned(),
                verdict: None,
                ..before.review.clone()
            },
            since,
            earlier,
            resolution: resolution.map(|resolution| *resolution),
            unread,
            ..before.clone()
        }
    }

    /// Has it say what it found.
    fn found(kept: &mut Kept, points: Vec<Point>) {
        let (verdict, step) = settle(
            verdict(points),
            &kept.earlier,
            kept.review.round,
            true,
            kept.resolution.as_mut(),
        );
        kept.review.verdict = Some(verdict);
        kept.review.step = step;
    }

    #[test]
    fn a_resolution_is_read_apart_and_goes_back_once() {
        // The task had its three reviews, and left a point to the user.
        let before = kept(ReviewStep::Over, 3, vec![point(2, true, "On purpose.")]);
        assert_eq!(before.read_last(), "aaaa");
        let mut first = resolving(&before, &[], resolved());
        assert_eq!((first.review.round, first.since.as_str()), (3, "aaaa"));
        assert_eq!(first.read_last(), "aaaa");
        // It raises one of its own, and one of the change again.
        found(&mut first, vec![point(0, true, ""), point(2, true, "")]);
        assert_eq!(first.review.step, ReviewStep::Returned);
        let given: Vec<u32> = first
            .to_give_back()
            .iter()
            .map(|point| point.number)
            .collect();
        assert_eq!(given, [3]);

        // Corrected in the merge commit: it is read once more.
        let mut second = resolving(&first, &[], resolved());
        assert!(second.resolution.as_ref().is_some_and(|it| it.again));
        assert_eq!((second.review.round, second.since.as_str()), (3, "cccc"));
        let mut kept_point = second.clone();
        found(&mut second, Vec::new());
        assert_eq!(second.review.step, ReviewStep::Over);
        // What was open before it still is, and it stops nothing.
        assert_eq!(second.review.points_open(), 1);
        assert_eq!(second.stops_the_set(), None);
        // Nothing new: it holds.
        assert!(matches!(
            next(Some(&second), &[], Since::default(), "main"),
            Next::Keep(_)
        ));

        found(&mut kept_point, vec![point(3, true, "")]);
        assert_eq!(kept_point.review.step, ReviewStep::Over);
        assert_eq!(kept_point.review.points_open(), 2);
        assert_eq!(
            kept_point.stops_the_set().as_deref(),
            Some("its reviewer found what blocks in how its agent resolved it")
        );
    }

    #[test]
    fn a_resolution_with_other_changes_is_read_with_them_while_reviews_are_left() {
        let before = kept(ReviewStep::Over, 1, Vec::new());
        let both = Since {
            changed: true,
            ..resolved()
        };
        assert!(matches!(
            next(Some(&before), &[], both.clone(), "main"),
            Next::Begin {
                round: 2,
                resolution: None,
                ..
            }
        ));
        // The reviewer of a resolution ended without a verdict: again.
        let mut void = resolving(&before, &[], resolved());
        void.review.step = ReviewStep::Void("it ended".to_owned());
        assert_eq!(
            void.stops_the_set().as_deref(),
            Some("how its agent resolved it was not reviewed: it ended")
        );
        let again = resolving(&void, &[], resolved());
        assert!(again.resolution.as_ref().is_some_and(|it| !it.again));
        assert_eq!(again.since, "aaaa");
        assert!(matches!(
            next(Some(&void), &[], both, "main"),
            Next::Begin {
                round: 2,
                resolution: None,
                ..
            }
        ));
    }

    #[test]
    fn what_is_found_of_a_resolution_is_added_to_what_was_found_of_the_change() {
        let mut before = verdict(vec![point(1, false, "")]);
        before.tests.added = 2;
        let mut of_it = verdict(vec![point(2, true, "")]);
        of_it.does = "It keeps both.".to_owned();
        of_it.asked = Asked::Partly;
        of_it.missing = "the wheel".to_owned();
        of_it.tests.removed = 1;
        let both = added_to(&before, of_it);
        assert_eq!(both.does, "It does this.");
        assert_eq!(both.outcome, Outcome::Blocking);
        assert_eq!(
            (both.asked, both.missing.as_str()),
            (Asked::Partly, "the wheel")
        );
        assert_eq!((both.tests.added, both.tests.removed), (2, 1));
        let unable = Verdict {
            outcome: Outcome::Unable,
            unable: "no commit".to_owned(),
            ..Verdict::default()
        };
        let both = added_to(&before, unable);
        assert_eq!(both.outcome, Outcome::Unable);
        assert_eq!(
            (both.unable.as_str(), both.asked),
            ("no commit", Asked::Yes)
        );
    }

    #[test]
    fn what_was_changed_after_the_last_review_is_known_to_be_unread() {
        let last = kept(ReviewStep::Over, 3, Vec::new());
        let again = |before: &Kept, done: Since| match next(Some(before), &[], done, "main") {
            Next::Keep(kept) => *kept,
            other => panic!("it is read: {other:?}"),
        };
        // It took the main branch in, and no more.
        assert!(!again(&last, Since::default()).unread);
        let unread = again(&last, changed());
        assert!(unread.unread);
        // It stays so, whatever follows.
        assert!(again(&unread, Since::default()).unread);
        assert!(resolving(&unread, &[], resolved()).unread);
        // Only the resolution is read then.
        assert!(!resolving(&last, &[], resolved()).unread);
        let both = Since {
            changed: true,
            ..resolved()
        };
        assert!(resolving(&last, &[], both.clone()).unread);
        let running = resolving(&last, &[], resolved());
        assert!(resolving(&running, &[], both).unread);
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
            kept.resolution = Some(Resolution {
                base_branch: "main".to_owned(),
                reviewed: "0000".to_owned(),
                merges: vec!["bbbb".to_owned()],
                files: vec!["notes".to_owned()],
                again: true,
                before: verdict(vec![point(1, true, "")]),
                open: vec![2],
            });
            kept.review.once_reviewed = "aaaa".to_owned();
            kept.unread = true;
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
            next(None, &[], changed(), "main"),
            Next::Begin {
                round: 1,
                since: String::new(),
                earlier: Vec::new(),
                resolution: None,
                unread: false,
            }
        );
        let returned = kept(ReviewStep::Returned, 1, vec![point(2, true, "")]);
        let answers = [PointAnswer {
            number: 2,
            answer: "It is\n on purpose.".to_owned(),
        }];
        assert_eq!(
            next(Some(&returned), &answers, changed(), "main"),
            Next::Begin {
                round: 2,
                since: "aaaa".to_owned(),
                earlier: vec![point(1, true, ""), point(2, true, "It is on purpose.")],
                resolution: None,
                unread: false,
            }
        );
        // Only answers, and nothing changed: the reviewer reads them.
        assert!(matches!(
            next(Some(&returned), &answers, Since::default(), "main"),
            Next::Begin { round: 2, .. }
        ));
    }

    #[test]
    fn what_was_found_holds_when_nothing_changed_or_the_reviews_are_spent() {
        let over = kept(ReviewStep::Over, 1, Vec::new());
        assert_eq!(
            next(Some(&over), &[], Since::default(), "main"),
            Next::Keep(Box::new(over.clone()))
        );
        let spent = kept(ReviewStep::Over, 3, Vec::new());
        assert_eq!(
            next(Some(&spent), &[], changed(), "main"),
            Next::Keep(Box::new(Kept {
                unread: true,
                ..spent
            }))
        );
        let returned = kept(ReviewStep::Returned, 3, vec![point(2, true, "")]);
        let Next::Keep(kept_as_is) = next(Some(&returned), &[], changed(), "main") else {
            panic!("a fourth review began");
        };
        assert_eq!(kept_as_is.review.step, ReviewStep::Over);
        // A review that gave nothing is done again, as it was to be.
        let void = kept(ReviewStep::Void("it ended".to_owned()), 2, Vec::new());
        assert_eq!(
            next(Some(&void), &[], changed(), "main"),
            Next::Begin {
                round: 2,
                since: "0000".to_owned(),
                earlier: vec![point(1, true, "")],
                resolution: None,
                unread: false,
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
        let (verdict, step) = settle(found, &earlier, 2, true, None);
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
        assert_eq!(
            settle(blocking(), &[], 1, true, None).1,
            ReviewStep::Returned
        );
        assert_eq!(
            settle(blocking(), &[], 2, true, None).1,
            ReviewStep::Returned
        );
        assert_eq!(settle(blocking(), &[], 3, true, None).1, ReviewStep::Over);
        assert_eq!(settle(blocking(), &[], 1, false, None).1, ReviewStep::Over);
        let notes = verdict(vec![point(0, false, "")]);
        assert_eq!(settle(notes, &[], 1, true, None).1, ReviewStep::Over);
        let unable = Verdict {
            outcome: Outcome::Unable,
            unable: "no commit".to_owned(),
            ..Verdict::default()
        };
        assert_eq!(settle(unable, &[], 1, true, None).1, ReviewStep::Over);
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
