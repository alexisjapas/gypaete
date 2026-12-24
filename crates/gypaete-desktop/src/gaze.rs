//! What the eye next to the name of the window does: it looks harder while
//! the pointer is over it, and blinks when it is clicked on.
//!
//! This only says how far it is at a given time. Nothing here wakes
//! anything up: the window asks for its next frame while
//! [`Gaze::is_moving`], and for none once the eye is still.

use std::time::{Duration, Instant};

use crate::marks::{Pose, ease};

/// How long the eye takes to look harder, and to be at rest again.
const HARDER: Duration = Duration::from_millis(180);
const SOFTER: Duration = Duration::from_millis(340);

/// How long its lids take to close, stay closed, and take to open again.
const CLOSES: Duration = Duration::from_millis(150);
const STAYS: Duration = Duration::from_millis(70);
const OPENS: Duration = Duration::from_millis(260);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Gaze {
    /// The pointer is over it.
    watched: bool,
    /// How hard it looked when the pointer last came or went, and when that
    /// was. `None` until it does.
    turned: Option<(f32, Instant)>,
    /// When its lids began to close.
    blinked: Option<Instant>,
}

/// How far a move that lasts `lasts` is, from 0 to 1.
fn part(since: Instant, lasts: Duration, now: Instant) -> f32 {
    let gone = now.saturating_duration_since(since);
    (gone.as_secs_f32() / lasts.as_secs_f32()).min(1.)
}

impl Gaze {
    /// The pointer came over the eye, or left it. It goes on from how it is:
    /// a pointer that only passes makes it start, and no more.
    pub(crate) fn watch(&mut self, watched: bool, now: Instant) {
        if self.watched != watched {
            self.turned = Some((self.keen(now), now));
            self.watched = watched;
        }
    }

    /// It was clicked on. Lids that close already go on, and those that open
    /// close from where they are.
    pub(crate) fn blink(&mut self, now: Instant) {
        let Some(since) = self.blinked else {
            self.blinked = Some(now);
            return;
        };
        if now.saturating_duration_since(since) > CLOSES + STAYS {
            let open = part(since + CLOSES + STAYS, OPENS, now);
            self.blinked = Some(now.checked_sub(CLOSES.mul_f32(1. - open)).unwrap_or(now));
        }
    }

    fn keen(&self, now: Instant) -> f32 {
        let Some((from, since)) = self.turned else {
            return 0.;
        };
        let (to, lasts) = if self.watched {
            (1., HARDER)
        } else {
            (0., SOFTER)
        };
        // Fast, then slow: it answers at once, and settles.
        let left = (1. - part(since, lasts, now)).powi(3);
        to + (from - to) * left
    }

    fn closed(&self, now: Instant) -> f32 {
        let Some(since) = self.blinked else {
            return 0.;
        };
        let gone = now.saturating_duration_since(since);
        if gone < CLOSES + STAYS {
            ease(part(since, CLOSES, now))
        } else {
            1. - ease(part(since + CLOSES + STAYS, OPENS, now))
        }
    }

    /// How the eye is, or `None` when it is at rest.
    pub(crate) fn pose(&self, now: Instant) -> Option<Pose> {
        let pose = Pose {
            keen: self.keen(now),
            closed: self.closed(now),
        };
        (pose != Pose::default()).then_some(pose)
    }

    /// Whether it will be otherwise a moment later.
    pub(crate) fn is_moving(&self, now: Instant) -> bool {
        let lasts = if self.watched { HARDER } else { SOFTER };
        let turns = self
            .turned
            .is_some_and(|(_, since)| part(since, lasts, now) < 1.);
        let blinks = self
            .blinked
            .is_some_and(|since| part(since, CLOSES + STAYS + OPENS, now) < 1.);
        turns || blinks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(8);

    /// How the eye is, step by step, from `from` on and until it is still.
    fn poses(gaze: &Gaze, from: Instant) -> Vec<Pose> {
        let mut now = from;
        let mut poses = vec![gaze.pose(now).unwrap_or_default()];
        while gaze.is_moving(now) {
            now += STEP;
            poses.push(gaze.pose(now).unwrap_or_default());
            assert!(poses.len() < 200, "it never ends");
        }
        poses
    }

    fn assert_smooth(poses: &[Pose]) {
        for pair in poses.windows(2) {
            let (keen, closed) = (
                (pair[1].keen - pair[0].keen).abs(),
                (pair[1].closed - pair[0].closed).abs(),
            );
            assert!(keen < 0.2 && closed < 0.2, "{pair:?}");
        }
    }

    #[test]
    fn it_looks_harder_while_the_pointer_is_there_and_rests_after() {
        let start = Instant::now();
        let mut gaze = Gaze::default();
        assert_eq!(gaze.pose(start), None);
        assert!(!gaze.is_moving(start));

        gaze.watch(true, start);
        let coming = poses(&gaze, start);
        assert_smooth(&coming);
        assert_eq!(coming.last().map(|pose| pose.keen), Some(1.));
        // Still, it stays as it is and asks for nothing.
        let later = start + Duration::from_secs(5);
        assert!(!gaze.is_moving(later));
        assert_eq!(gaze.pose(later).map(|pose| pose.keen), Some(1.));

        gaze.watch(false, later);
        let going = poses(&gaze, later);
        assert_smooth(&going);
        assert!(going.len() > coming.len());
        assert_eq!(gaze.pose(later + SOFTER), None);
    }

    #[test]
    fn a_pointer_that_only_passes_makes_nothing_jump() {
        let start = Instant::now();
        let mut gaze = Gaze::default();
        gaze.watch(true, start);
        let left = start + Duration::from_millis(40);
        let before = gaze.pose(left).expect("it moves").keen;
        assert!(before > 0. && before < 1., "{before}");
        gaze.watch(false, left);
        assert_eq!(gaze.pose(left).map(|pose| pose.keen), Some(before));
        assert_smooth(&poses(&gaze, left));
    }

    #[test]
    fn it_closes_and_opens_again_when_it_is_clicked_on() {
        let start = Instant::now();
        let mut gaze = Gaze::default();
        gaze.blink(start);
        let blink = poses(&gaze, start);
        assert_smooth(&blink);
        assert!(blink.iter().any(|pose| pose.closed == 1.));
        assert_eq!(gaze.pose(start + CLOSES + STAYS + OPENS), None);

        // Clicked on again while it closes, it goes on, and while it opens,
        // it closes from there.
        let closing = start + CLOSES / 2;
        let as_before = gaze;
        gaze.blink(closing);
        assert_eq!(gaze, as_before);
        let opening = start + CLOSES + STAYS + OPENS / 2;
        let before = gaze.pose(opening).expect("it moves").closed;
        gaze.blink(opening);
        let after = gaze.pose(opening).expect("it moves").closed;
        assert!((after - before).abs() < 0.05, "{before} {after}");
        assert!(poses(&gaze, opening).iter().any(|pose| pose.closed == 1.));
        // At rest, it starts anew.
        let later = opening + Duration::from_secs(5);
        gaze.blink(later);
        assert_eq!(gaze.pose(later), None);
        assert!(gaze.is_moving(later));
    }
}
