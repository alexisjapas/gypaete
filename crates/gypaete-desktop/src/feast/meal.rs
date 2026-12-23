//! How the bird eats a bone, as the real one does: it looks at it, takes it
//! in its beak, stands up with it, throws it to have it lengthwise, throws
//! its head back and lets it go down little by little.

use super::bird::{Held, Pose, REST};
use super::cells::{Spot, between, lerp};
use super::{ease, soon};

/// How a pose is reached: a part of the way for a part of the time.
type Pace = fn(f64) -> f64;

/// A pose, and when it is reached.
#[derive(Clone, Debug)]
pub(super) struct Key {
    pub(super) at: f64,
    pub(super) pose: Pose,
    pace: Pace,
}

/// Its head goes down while it still walks: this is how it gets to a bone.
pub(super) fn bent() -> Pose {
    Pose {
        pitch: -0.4,
        hip: 14.,
        head: [-17.9, -24.3],
        look: -0.5,
        tail: 0.2,
        sway: 0.,
        arch: 1.4,
        keen: true,
        ..Pose::default()
    }
}

/// A bone in the beak. How long it is is said when it is drawn.
fn held(x: f64, y: f64, angle: f64, behind: bool) -> Option<Held> {
    Some(Held {
        at: [x, y],
        angle,
        behind,
        long: 0.,
    })
}

/// The poses of a meal, as they are added.
struct Keys {
    at: f64,
    pose: Pose,
    all: Vec<Key>,
}

impl Keys {
    fn add(&mut self, after: f64, pace: Pace, change: impl FnOnce(&mut Pose)) {
        // What is long is less so than it was first drawn.
        self.at += if after > 0.15 { after * 0.78 } else { after };
        change(&mut self.pose);
        self.all.push(Key {
            at: self.at,
            pose: self.pose.clone(),
            pace,
        });
    }

    /// Goes to a pose. What is not said does not change.
    fn to(&mut self, after: f64, change: impl FnOnce(&mut Pose)) {
        self.add(after, ease, change);
    }

    /// Goes to a pose at once, and slows down.
    fn jerk(&mut self, after: f64, change: impl FnOnce(&mut Pose)) {
        self.add(after, soon, change);
    }

    fn hold(&mut self, long: f64) {
        self.to(long, |_| {});
    }
}

/// The three ways it has to eat. `is_bent` when it got there with its head
/// down.
pub(super) fn meal(variant: usize, is_bent: bool) -> Vec<Key> {
    let mut keys = Keys {
        at: 0.,
        pose: if is_bent { bent() } else { Pose::default() },
        all: Vec::new(),
    };
    keys.hold(0.);
    look_at_it(&mut keys, variant, is_bent);
    take_it(&mut keys);
    if variant == 1 {
        // It has it the wrong way round: a first throw for nothing.
        keys.to(0.16, |to| (to.head, to.look) = ([-9.8, -33.2], -0.22));
        keys.jerk(0.14, |to| {
            (to.head, to.look, to.open) = ([-7., -37.], 0.5, 0.8);
            to.bone = held(-16., -1., 0.5, false);
        });
        keys.to(0.16, |to| {
            (to.head, to.look, to.open) = (REST, 0.1, 0.2);
            to.bone = held(-11.2, 1.8, -1.1, true);
        });
        keys.hold(0.4);
    }
    swallow_it(&mut keys, variant);
    keys.all
}

fn look_at_it(keys: &mut Keys, variant: usize, is_bent: bool) {
    if is_bent {
        keys.to(0.3, |to| (to.head, to.look) = ([-18.4, -23.3], -0.62));
        keys.hold(0.38);
        return;
    }
    keys.to(0.22, |to| {
        (to.pitch, to.tail, to.keen) = (-0.14, 0.1, true);
        (to.head, to.look) = ([-11.4, -32.6], -0.42);
    });
    keys.hold(0.38);
    // One more look, from the side.
    if variant != 2 {
        keys.to(0.12, |to| {
            (to.pitch, to.head, to.look) = (-0.18, [-12.4, -31.2], -0.62);
        });
        keys.hold(0.28);
    }
}

fn take_it(keys: &mut Keys) {
    keys.to(0.4, |to| {
        (to.pitch, to.hip, to.tail) = (-0.62, 13., 0.18);
        (to.head, to.look, to.open) = ([-21.6, -12.4], -0.85, 0.55);
        (to.sway, to.arch) = (-0.5, 2.4);
    });
    keys.hold(0.1);
    keys.jerk(0.12, |to| (to.head, to.open) = ([-22.2, -8.2], 0.6));
    keys.to(0.08, |to| {
        to.open = 0.15;
        to.bone = held(-11.2, 1.8, 0.85, true);
    });
    keys.hold(0.22);
    keys.to(0.12, |to| to.head = [-21.8, -9.6]);
    // It stands up with it.
    keys.to(0.5, |to| {
        (to.pitch, to.hip, to.tail) = (0., 14.8, 0.);
        (to.head, to.look, to.open) = (REST, 0.02, 0.18);
        (to.sway, to.arch) = (0.8, 0.);
        to.bone = held(-11.2, 1.8, 1.2, true);
    });
    keys.to(0.18, |to| to.keen = false);
    keys.to(0.1, |to| to.blink = 1.);
    keys.to(0.1, |to| to.blink = 0.);
    keys.hold(0.2);
}

fn swallow_it(keys: &mut Keys, variant: usize) {
    const BACK: Spot = [-6., -38.2];
    keys.to(0.18, |to| (to.head, to.look) = ([-10., -33.], -0.25));
    keys.jerk(0.16, |to| {
        (to.pitch, to.hip) = (0.06, 14.8);
        (to.head, to.look, to.open) = (BACK, 0.8, 0.95);
        to.bone = held(-19., -1.5, 0.55, false);
    });
    keys.to(0.18, |to| {
        (to.look, to.open) = (1.15, 0.7);
        to.bone = held(-17.5, 1.3, 0., true);
    });
    keys.hold(0.34);
    // Three times, its throat pulls.
    let pulls: &[f64] = if variant == 1 {
        &[-15.2, -12.4, -9., -3.5]
    } else {
        &[-14.4, -10., -3.5]
    };
    for (index, x) in pulls.iter().enumerate() {
        keys.to(0.09, |to| (to.head, to.open) = ([-6.6, -37.], 0.85));
        keys.jerk(0.15, |to| {
            (to.head, to.look, to.open) = ([-5.6, -39.], 1.2, 0.45);
            to.bone = held(*x, 1.3, 0., true);
        });
        let is_last = index + 1 == pulls.len();
        keys.to(if is_last { 0.06 } else { 0.3 }, |to| to.head = BACK);
    }
    keys.to(0.001, |to| (to.bone, to.gulp) = (None, 0.02));
    keys.to(0.12, |to| {
        (to.look, to.open, to.blink) = (1.1, 0., 1.);
    });
    keys.to(0.45, |to| {
        (to.head, to.look, to.gulp) = ([-6.2, -38.6], 1., 0.42);
    });
    keys.to(0.1, |to| to.blink = 0.);
    keys.to(0.5, |to| {
        (to.pitch, to.head, to.look, to.gulp) = (0., REST, 0., 1.05);
    });
    keys.to(0.001, |to| to.gulp = -1.);
    // It clacks its beak, content.
    for (after, open) in [(0.12, 0.35), (0.1, 0.), (0.1, 0.3), (0.1, 0.)] {
        keys.to(after, |to| to.open = open);
    }
    keys.hold(if variant == 2 { 0.1 } else { 0.3 });
}

/// A pose on the way from one to the next.
fn on_the_way(from: &Pose, to: &Pose, part: f64) -> Pose {
    let mix = |of: fn(&Pose) -> f64| lerp(of(from), of(to), part);
    let bone = match (from.bone, to.bone) {
        (Some(from), Some(to)) => Some(Held {
            at: between(from.at, to.at, part),
            angle: lerp(from.angle, to.angle, part),
            ..from
        }),
        (from, to) => {
            if part >= 0.999 {
                to
            } else {
                from
            }
        }
    };
    Pose {
        pitch: mix(|pose| pose.pitch),
        hip: mix(|pose| pose.hip),
        head: between(from.head, to.head, part),
        look: mix(|pose| pose.look),
        open: mix(|pose| pose.open),
        blink: mix(|pose| pose.blink),
        // There is something in its neck, or there is not.
        gulp: if from.gulp < 0. || to.gulp < 0. {
            from.gulp
        } else {
            mix(|pose| pose.gulp)
        },
        tail: mix(|pose| pose.tail),
        sway: mix(|pose| pose.sway),
        arch: mix(|pose| pose.arch),
        bone,
        ..from.clone()
    }
}

/// How it is held at a point of a meal.
pub(super) fn pose_at(keys: &[Key], at: f64) -> Pose {
    let next = keys.iter().skip(1).position(|key| key.at > at);
    let Some(index) = next else {
        return keys.last().map(|key| key.pose.clone()).unwrap_or_default();
    };
    let (from, to) = (&keys[index], &keys[index + 1]);
    let part = (to.pace)((at - from.at) / (to.at - from.at));
    on_the_way(&from.pose, &to.pose, part)
}
