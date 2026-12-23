//! What happens to the line of a worktree that is merged or removed: it
//! falls to the bottom of the list, breaks into small bones, and a bearded
//! vulture, the bird Gypaete is named after, comes and eats those that stay.
//!
//! All of it is a function of the time: a [`Scene`] is told of the lines
//! that fall, and says what is seen at any moment. What is still to come
//! never changes what already happened, so that a line can fall while the
//! bird eats.
//!
//! Nothing here knows of the window: see `workspace/bones.rs` for where it
//! is played.

mod bird;
mod cells;
mod meal;

use std::f64::consts::PI;

pub(crate) use self::cells::Paint;

use self::bird::{FEET, Foot, Pose, REST, Wing};
use self::cells::{Cells, Edge, Spot, between, lerp, moved, whole};
use self::meal::{Key, bent, meal, pose_at};

/// How many pictures there are in a second.
const PICTURES: f64 = 20.;
/// How far from its feet the beak of the bird takes a bone.
const REACH: f64 = 26.;
/// A list that is less wide than this has room for a few bones only: a
/// folded one.
const NARROW: f64 = 140.;
/// How long it takes to fold its wings, to look at who is there, to turn
/// round, and to make one step.
const SETTLES: f64 = 1.2;
const LOOKS: f64 = 2.4;
const TURNS: f64 = 1.2;
const STEP: f64 = 0.4;
/// It looks at who is there once in this many visits.
const RARE: f64 = 8.;
/// It goes this far backwards rather than turning round.
const BACKWARDS: f64 = 10.;
/// How many beats its wings make in a second, as an angle.
const BEAT: f64 = PI * 2. * 2.5;
/// How long it takes to stand up in the air before it lands, and to get
/// ready to fly.
const LANDS: f64 = 0.85;
const CROUCHES: f64 = 0.85;

/// Slow, then fast, then slow again: from 0 to 1.
fn ease(part: f64) -> f64 {
    let part = part.clamp(0., 1.);
    part * part * (3. - 2. * part)
}

/// Fast, then slow: from 0 to 1.
fn soon(part: f64) -> f64 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

/// Something between 0 and 1 that is always the same for the same numbers.
fn chance(a: f64, b: f64, c: f64) -> f64 {
    let value = (a * 127.1 + b * 311.7 + c * 74.7 + 1.3).sin() * 43_758.545_3;
    value - value.floor()
}

/// What goes through some values at some points.
fn through(at: f64, points: &[(f64, f64)]) -> f64 {
    let Some(next) = points.iter().position(|(point, _)| *point >= at) else {
        return points.last().map_or(0., |(_, value)| *value);
    };
    let (point, value) = points[next];
    let Some((before, from)) = next.checked_sub(1).map(|index| points[index]) else {
        return value;
    };
    lerp(from, value, ease((at - before) / (point - before)))
}

/// Where a line of the list was, in pixels: from the left of the list, and
/// from the top of the room it falls in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fallen {
    pub(crate) left: f64,
    pub(crate) top: f64,
    pub(crate) wide: f64,
    pub(crate) high: f64,
}

/// A bone the line breaks into.
#[derive(Clone, Debug)]
struct Bone {
    from: f64,
    to: f64,
    long: f64,
    /// How high it bounces, how much it turns, and how it lies.
    up: f64,
    spin: f64,
    rest: f64,
    /// How long it is there, when it goes to dust.
    lasts: f64,
    /// It stays, until the bird takes it.
    stays: bool,
    taken: f64,
}

/// A line that falls.
#[derive(Clone, Debug)]
struct Fall {
    line: Fallen,
    at: f64,
    drop: f64,
    lands: f64,
    bones: Vec<Bone>,
}

/// One thing the bird does.
#[derive(Clone, Debug)]
enum Doing {
    Comes {
        starts: f64,
    },
    Settles,
    Turns {
        was: f64,
    },
    Walks {
        goes: f64,
        bent: bool,
    },
    Eats {
        keys: Vec<Key>,
        long: f64,
        shrugs: bool,
    },
    Looks,
    Leaves {
        way: f64,
        flies: f64,
    },
}

/// What it does, when, where it is, and to which side it looks: -1 for the
/// left, 1 for the right.
#[derive(Clone, Debug)]
struct Act {
    from: f64,
    to: f64,
    x: f64,
    dir: f64,
    doing: Doing,
}

/// What chance decides of a visit: the side it comes from, the one it
/// leaves by, which have nothing to do with each other, whether it looks at
/// who is there, and how far it goes past the bones before it lands.
struct Visit {
    from: f64,
    to: f64,
    looks: bool,
    past: f64,
}

impl Visit {
    fn of(seed: f64, visit: f64) -> Self {
        let side = |of| {
            if chance(seed, visit, of) < 0.5 {
                -1.
            } else {
                1.
            }
        };
        Self {
            from: side(21.),
            to: side(22.),
            looks: chance(seed, visit, 23.) < 1. / RARE,
            past: if chance(seed, visit, 24.) < 0.4 {
                30. + 30. * chance(seed, visit, 25.)
            } else {
                0.
            },
        }
    }
}

/// Its steps are long: more than a third of its height, and more than two a
/// second. The first one and the last one take longer.
fn steps_for(far: f64) -> f64 {
    (far.abs() / 13.5 + 0.5).floor().max(2.)
}

/// Where the bird would stand to take a bone, and to which side it would
/// look.
#[derive(Clone, Copy)]
struct Stand {
    /// The line the bone is of, and which of its bones it is.
    bone: (usize, usize),
    x: f64,
    dir: f64,
}

impl Stand {
    /// What it costs to go there from `x`, looking to `dir`: to turn round
    /// costs as much as a walk.
    fn cost(&self, x: f64, dir: f64) -> f64 {
        let far = self.x - x;
        let goes = if far.abs() <= BACKWARDS {
            self.dir
        } else {
            far.signum()
        };
        let turns = u8::from(goes != dir) + u8::from(self.dir != goes);
        far.abs() + 45. * f64::from(turns)
    }
}

/// A picture is made of these, in pixels: from the left of the list, and
/// from the ground, which is at the bottom of it. Up is under 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dot {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) wide: i32,
    pub(crate) high: i32,
    pub(crate) paint: Paint,
}

/// The lines that fall, and what the bird makes of them.
#[derive(Clone, Debug)]
pub(crate) struct Scene {
    seed: f64,
    /// How wide the list is, and how high the room under its top.
    wide: f64,
    high: f64,
    falls: Vec<Fall>,
    acts: Vec<Act>,
    ends: f64,
}

impl Scene {
    /// Nothing falls yet. No two seeds are the same visit.
    pub(crate) fn new(seed: u16, wide: f64, high: f64) -> Self {
        Self {
            seed: f64::from(seed),
            wide,
            high,
            falls: Vec::new(),
            acts: Vec::new(),
            ends: 0.,
        }
    }

    /// Makes a line fall, `at` seconds from the start: not before those
    /// that fell already.
    pub(crate) fn fall(&mut self, line: Fallen, at: f64) {
        let drop = (self.high - line.high - line.top).max(0.);
        let lands = at + (0.028 * drop.sqrt()).clamp(0.18, 0.55);
        let bones = self.bones_of(line, self.falls.len());
        self.falls.push(Fall {
            line,
            at,
            drop,
            lands,
            bones,
        });
        self.plan();
    }

    /// Whether everything is over at a moment.
    pub(crate) fn is_over(&self, at: f64) -> bool {
        at >= self.ends
    }

    /// The size of what it is played in.
    pub(crate) fn size(&self) -> (f64, f64) {
        (self.wide, self.high)
    }

    fn is_narrow(&self) -> bool {
        self.wide < NARROW
    }

    /// The bones a line breaks into. A few of the first one stay, far
    /// enough from each other to walk, and fewer of those that follow.
    fn bones_of(&self, line: Fallen, index: usize) -> Vec<Bone> {
        let (seed, wide, nth) = (self.seed, self.wide, index as f64);
        let count: u8 = if self.is_narrow() { 4 } else { 16 };
        let mut stays = vec![None; usize::from(count)];
        if self.is_narrow() {
            let places = if Visit::of(seed, 0.).from > 0. {
                [0.12, 0.2, 0.42]
            } else {
                [0.58, 0.8, 0.88]
            };
            let kept: &[usize] = if index == 0 { &[0, 2] } else { &[1] };
            for bone in kept {
                stays[*bone] = Some(places[*bone]);
            }
        } else {
            let start = 0.2 + 0.18 * chance(seed, nth, 31.);
            let step = 0.135 + 0.035 * chance(seed, nth, 32.);
            let places =
                [0., 1., 2.].map(|bone| start + bone * step + 0.02 * chance(seed, nth, 33. + bone));
            let after = [places[(index + 1) % 3] + 0.03];
            let kept: &[f64] = if index == 0 { &places } else { &after };
            for place in kept {
                let of = (place * wide - line.left) / line.wide * f64::from(count);
                let of = whole(of.clamp(0., f64::from(count) - 1.)) as usize;
                stays[of] = Some(*place);
            }
        }
        (0..count)
            .map(f64::from)
            .zip(stays)
            .map(|(bone, stays)| {
                let some = |of: f64| chance(bone, nth, of + seed * 0.37);
                let from = line.left + line.wide * (bone + 0.5) / f64::from(count);
                Bone {
                    from,
                    to: match stays {
                        Some(place) => wide * place,
                        None => (from + (some(1.) - 0.5) * 16.).clamp(5., wide - 5.),
                    },
                    long: match stays {
                        Some(_) => 8. + (some(2.) * 2.).round(),
                        None => 5. + (some(2.) * 4.).round(),
                    },
                    up: 9. + 13. * some(3.),
                    spin: (some(4.) - 0.5) * 7.,
                    rest: (some(5.) - 0.5) * 0.35,
                    lasts: 0.6 + 0.5 * some(6.),
                    stays: stays.is_some(),
                    taken: f64::INFINITY,
                }
            })
            .collect()
    }

    /// Says everything the bird does, one thing after the other. It comes
    /// for what is there, eats what falls meanwhile too, and comes again for
    /// what falls once it has left.
    fn plan(&mut self) {
        let mut plan = Plan {
            wide: self.wide,
            narrow: self.is_narrow(),
            at: 0.,
            x: 0.,
            dir: 1.,
            acts: Vec::new(),
        };
        // Each bone that stays, where it is, and when it can be taken.
        let mut left: Vec<((usize, usize), f64, f64)> = Vec::new();
        for (index, fall) in self.falls.iter().enumerate() {
            for (nth, bone) in fall.bones.iter().enumerate() {
                if bone.stays {
                    left.push(((index, nth), bone.to, fall.lands + 0.6));
                }
            }
        }
        let mut eaten = self.seed as usize % 3;
        let mut visits = 0.;
        while !left.is_empty() {
            let first = left.iter().map(|(_, _, ready)| *ready);
            plan.at = plan.at.max(first.fold(f64::INFINITY, f64::min));
            let visit = Visit::of(self.seed, visits);
            visits += 1.;
            plan.dir = -visit.from;
            plan.x = if visit.from > 0. { self.wide } else { 0. };
            let Some(first) = plan.nearest(&left, visit.from) else {
                break;
            };
            plan.comes(first, &visit);
            let mut looks = visit.looks;
            while let Some(next) = plan.nearest(&left, visit.from) {
                let is_bent = plan.goes_to(next);
                let keys = meal(eaten % 3, is_bent);
                eaten += 1;
                let bone = &mut self.falls[next.bone.0].bones[next.bone.1];
                let taken = keys.iter().find(|key| key.pose.bone.is_some());
                bone.taken = plan.at + taken.map_or(0., |key| key.at);
                let long = keys.last().map_or(0., |key| key.at);
                let eats = Doing::Eats {
                    keys,
                    long: bone.long,
                    shrugs: chance(self.seed, eaten as f64, 27.) < 0.5,
                };
                plan.does(long, eats);
                left.retain(|(bone, _, _)| *bone != next.bone);
                if std::mem::take(&mut looks) {
                    plan.does(LOOKS, Doing::Looks);
                }
            }
            plan.turns(visit.to);
            let edge = if visit.to > 0. {
                self.wide - plan.x
            } else {
                plan.x
            };
            let way = edge + 60.;
            let flies = (way / 150.).clamp(1., 1.8);
            plan.does(CROUCHES + flies, Doing::Leaves { way, flies });
        }
        self.ends = plan.at + 0.1;
        self.acts = plan.acts;
    }

    /// What the bird does at a moment, if it is there.
    fn bird_doing(&self, at: f64) -> Option<Seen> {
        let act = self
            .acts
            .iter()
            .find(|act| (act.from..act.to).contains(&at))?;
        // A line that falls near it catches its eye.
        let heard = self
            .falls
            .iter()
            .any(|fall| (fall.lands..fall.lands + 0.8).contains(&at) && fall.lands > act.from - 3.);
        let stands = Pose {
            keen: heard,
            grounded: true,
            lift: 0.35 + 0.35 * (at * 2.4).sin(),
            ..Pose::default()
        };
        let since = at - act.from;
        let part = since / (act.to - act.from);
        Some(match &act.doing {
            Doing::Comes { starts } => act.comes(*starts, since, self.high),
            Doing::Settles => act.settles(stands, since),
            Doing::Turns { was } => act.turns(stands, *was, part),
            Doing::Walks { goes, bent } => act.walks(stands, *goes, *bent, part),
            Doing::Eats { keys, long, shrugs } => {
                let mut pose = Pose {
                    grounded: true,
                    lift: stands.lift,
                    ..pose_at(keys, since)
                };
                if let Some(bone) = &mut pose.bone {
                    bone.long = *long;
                }
                // It opens its shoulders, and puts its wings back in place.
                let shrug = since - (act.to - act.from) + 0.85;
                if *shrugs && shrug > 0. {
                    pose.lift += 3. * (PI * (shrug / 0.6).min(1.)).sin();
                    pose.tail += 0.1 * (PI * 2. * (shrug / 0.7).min(1.)).sin();
                }
                pose.keen |= heard;
                act.stands(pose)
            }
            Doing::Looks => act.looks(stands, since),
            Doing::Leaves { way, flies } => act.leaves(stands, *way, *flies, since, self.high),
        })
    }

    /// What the bird looks like at a moment. Its body does not go from one
    /// thing to the next at once: it is what it was over the last tenth of a
    /// second, and its tail and its beard come after the rest.
    fn bird_at(&self, at: f64) -> Option<Seen> {
        let mut now = self.bird_doing(at)?;
        let mut all = vec![now.clone()];
        all.extend(
            [0.03, 0.065, 0.1]
                .iter()
                .filter_map(|before| self.bird_doing(at - before))
                .filter(|seen| seen.dir == now.dir && seen.pose.tucked == now.pose.tucked),
        );
        let mean = |of: fn(&Pose) -> f64| {
            all.iter().map(|seen| of(&seen.pose)).sum::<f64>() / all.len() as f64
        };
        let pose = &mut now.pose;
        pose.pitch = mean(|pose| pose.pitch);
        pose.hip = mean(|pose| pose.hip);
        pose.look = mean(|pose| pose.look);
        pose.tail = mean(|pose| pose.tail);
        pose.sway = mean(|pose| pose.sway);
        pose.arch = mean(|pose| pose.arch);
        pose.puff = mean(|pose| pose.puff);
        pose.open = mean(|pose| pose.open);
        pose.head = [mean(|pose| pose.head[0]), mean(|pose| pose.head[1])];
        if pose.wing.is_none()
            && let Some(late) = self.bird_doing(at - 0.17)
            && late.dir == now.dir
        {
            let late = late.pose;
            pose.tail -= 0.45 * (pose.pitch - late.pitch).clamp(-0.4, 0.4);
            let swings = (late.head[0] - pose.head[0]) * 0.07 + (late.look - pose.look) * 0.35;
            pose.beard += swings.clamp(-0.7, 0.7);
        }
        Some(now)
    }

    /// The lines that are still falling at a moment: which of them, and where
    /// each is.
    pub(crate) fn falling(&self, at: f64) -> impl Iterator<Item = (usize, Fallen)> {
        let at = picture_of(at);
        self.falls
            .iter()
            .enumerate()
            .filter(move |(_, fall)| at < fall.lands)
            .map(move |(index, fall)| {
                let part = ((at - fall.at) / (fall.lands - fall.at)).max(0.);
                let top = (fall.line.top + fall.drop * part * part).round();
                (index, Fallen { top, ..fall.line })
            })
    }

    /// What is seen at a moment, besides the lines that are still falling.
    pub(crate) fn picture(&self, at: f64) -> Vec<Dot> {
        let at = picture_of(at);
        let mut dots = Vec::new();
        for fall in self.falls.iter().filter(|fall| at >= fall.lands) {
            fall.draw(at, &mut dots);
        }
        if let Some(seen) = self.bird_at(at) {
            let origin = (whole(seen.at[0]), whole(seen.at[1]));
            add(&mut dots, &bird::draw(&seen.pose), origin, seen.dir > 0.);
        }
        dots
    }
}

/// The moment of the picture that is shown.
fn picture_of(at: f64) -> f64 {
    (at * PICTURES + 1e-3).floor() / PICTURES
}

/// Adds a drawing to a picture.
fn add(dots: &mut Vec<Dot>, cells: &Cells, (left, top): (i32, i32), mirrored: bool) {
    let runs = cells.runs(mirrored).into_iter();
    dots.extend(runs.map(|(x, y, wide, paint)| Dot {
        left: left + x,
        top: top + y,
        wide,
        high: 1,
        paint,
    }));
}

/// What the bird does, as it is being decided.
struct Plan {
    wide: f64,
    narrow: bool,
    at: f64,
    /// Where it is by then, and to which side it looks.
    x: f64,
    dir: f64,
    acts: Vec<Act>,
}

impl Plan {
    fn does(&mut self, long: f64, doing: Doing) {
        self.acts.push(Act {
            from: self.at,
            to: self.at + long,
            x: self.x,
            dir: self.dir,
            doing,
        });
        self.at += long;
    }

    fn turns(&mut self, to: f64) {
        if to != self.dir {
            let was = std::mem::replace(&mut self.dir, to);
            self.does(TURNS, Doing::Turns { was });
        }
    }

    /// The bone that costs the least to go to, among those that are there:
    /// taken from a side where its tail has room. In a narrow list it stays
    /// on the side it came from.
    fn nearest(&self, left: &[((usize, usize), f64, f64)], from: f64) -> Option<Stand> {
        const TAIL: f64 = 40.;
        left.iter()
            .filter(|(_, _, ready)| *ready <= self.at)
            .flat_map(|(bone, to, _)| {
                [-1., 1.].map(|dir| Stand {
                    bone: *bone,
                    x: to - dir * REACH,
                    dir,
                })
            })
            .filter(|stand| {
                if self.narrow {
                    stand.dir == -from
                } else if stand.dir < 0. {
                    stand.x <= self.wide - TAIL
                } else {
                    stand.x >= TAIL
                }
            })
            .min_by(|one, other| {
                let cost = |stand: &Stand| stand.cost(self.x, self.dir);
                cost(one).total_cmp(&cost(other))
            })
    }

    /// It flies in and lands near its first bone. Now and then it lands
    /// further, and has to come back.
    fn comes(&mut self, first: Stand, visit: &Visit) {
        self.x = first.x - self.dir * if self.narrow { 7. } else { 12. };
        if !self.narrow {
            self.x = (self.x + self.dir * visit.past).clamp(40., self.wide - 40.);
        }
        let (far, starts) = if visit.from > 0. {
            (self.wide - self.x, self.wide + 74.)
        } else {
            (self.x, -74.)
        };
        let long = ((far + 70.) / 95.).clamp(1.15, 1.9);
        self.does(long, Doing::Comes { starts });
        self.does(SETTLES, Doing::Settles);
    }

    /// It walks to a bone. Whether it gets there with its head down.
    fn goes_to(&mut self, next: Stand) -> bool {
        let far = next.x - self.x;
        let mut bent = false;
        if far.abs() > 1. {
            // A step or two back is not worth a turn.
            self.turns(if far.abs() <= BACKWARDS {
                next.dir
            } else {
                far.signum()
            });
            bent = far.signum() == self.dir && next.dir == self.dir;
            let long = (steps_for(far) + 0.5) * STEP;
            self.does(long, Doing::Walks { goes: next.x, bent });
        }
        self.x = next.x;
        self.turns(next.dir);
        bent
    }
}

impl Fall {
    /// What the line is once it has landed.
    fn draw(&self, at: f64, dots: &mut Vec<Dot>) {
        let since = at - self.lands;
        let Fallen {
            left, wide, high, ..
        } = self.line;
        let each = wide / self.bones.len() as f64;
        for (index, bone) in self.bones.iter().enumerate() {
            let gone = if bone.stays {
                at >= bone.taken
            } else {
                since > bone.lasts
            };
            if gone {
                continue;
            }
            let nth = index as f64;
            let ([x, up], angle) = bone.at(since);
            if since < 0.1 {
                // The line is in pieces before the pieces are bones.
                let hop = whole(1. + chance(nth, 7., 0.) * 3.);
                dots.push(Dot {
                    left: whole(left + each * nth),
                    top: 2 * (index as i32 % 2) - whole(high) - hop * 2,
                    wide: whole(each) - 1,
                    high: whole(high) - 4,
                    paint: Paint::Piece,
                });
            } else if !bone.stays && since > bone.lasts - 0.2 {
                // The small ones go to dust.
                for grain in [0., 1., 2., 3.] {
                    let up = (bone.lasts - since) * 14. * chance(grain, nth, 0.);
                    dots.push(Dot {
                        left: whole(x + (chance(nth, grain, 0.) - 0.5) * 8.),
                        top: -1 - up.floor() as i32,
                        wide: 1,
                        high: 1,
                        paint: Paint::BoneShade,
                    });
                }
            } else {
                let mut cells = Cells::new((24, 24), (12, 12));
                bird::draw_bone(&mut cells, [0., 0.], angle, bone.long, Edge::None);
                add(dots, &cells, (whole(x), whole(-2.5 - up)), false);
            }
        }
        if since < 0.3 {
            for grain in 0..10_u8 {
                let nth = f64::from(grain);
                let far = since * (20. + 40. * chance(nth, 3., 0.)) - 5. * chance(nth, 5., 0.);
                let up = chance(nth, 9., 0.) * 7. * (since / 0.3 * PI).sin();
                dots.push(Dot {
                    left: whole(if grain % 2 == 1 {
                        left + wide + far
                    } else {
                        left - far
                    }),
                    top: -1 - whole(up),
                    wide: 1,
                    high: 1,
                    paint: Paint::Dust,
                });
            }
        }
    }
}

impl Bone {
    /// Where it is some time after the line landed, how high from the
    /// ground, and its angle: it bounces twice, and lies.
    fn at(&self, since: f64) -> (Spot, f64) {
        const FIRST: f64 = 0.36;
        const SECOND: f64 = 0.2;
        let up = if since < FIRST {
            let part = since / FIRST;
            self.up * 4. * part * (1. - part) + 4. * (1. - part)
        } else if since < FIRST + SECOND {
            let part = (since - FIRST) / SECOND;
            self.up * 1.1 * part * (1. - part)
        } else {
            0.
        };
        let goes = 1. - (1. - (since / (FIRST + SECOND)).clamp(0., 1.)).powi(2);
        let angle = lerp(self.rest + self.spin, self.rest, goes);
        ([lerp(self.from, self.to, goes), up], angle)
    }
}

/// The bird at a moment: where its feet are, from the ground, to which side
/// it looks, and how it is held.
#[derive(Clone, Debug)]
struct Seen {
    at: Spot,
    dir: f64,
    pose: Pose,
}

/// How it is held when it flies.
fn flying() -> Pose {
    Pose {
        tucked: true,
        hip: 17.,
        pitch: -0.8,
        head: [-20.4, -22.8],
        look: 0.02,
        tail: 0.6,
        ..Pose::default()
    }
}

impl Act {
    fn stands(&self, pose: Pose) -> Seen {
        Seen {
            at: [self.x, 0.],
            dir: self.dir,
            pose,
        }
    }

    /// It glides, then stands up in the air, and beats to stop.
    fn comes(&self, starts: f64, since: f64, room: f64) -> Seen {
        let long = self.to - self.from;
        let part = since / long;
        let high = (room - 30.).clamp(0., 28.);
        let lands = ((since - (long - LANDS)) / LANDS).clamp(0., 1.);
        let up = ease(lands * 1.35);
        let mut pose = flying();
        pose.tucked = lands < 0.3;
        pose.keen = true;
        pose.hip = lerp(17., 15.2, up);
        pose.pitch = lerp(-0.8, 0.1, up);
        pose.head = between(pose.head, [-9.4, -35.1], up);
        pose.look = -0.12 - 0.2 * up;
        pose.tail = lerp(0.6, 0.3, up);
        pose.feet = [
            Foot::at(lerp(4., -7., up), lerp(-6., -2. + 2. * lands, up)),
            Foot::at(lerp(6., -1., up), lerp(-6., -3. + 3. * lands, up)),
        ];
        pose.legs = 2. * (1. - lands);
        pose.wing = Some(Wing {
            beat: (since - long) * BEAT + 2.2,
            large: lerp(0.12, 1.05, ease(lands * 3.)),
            lift: lerp(-0.06, 0.45, up),
            sweep: lerp(0.1, 0., up),
            ..Wing::default()
        });
        let waves = 1. + 0.12 * (since * 5.).sin();
        Seen {
            at: [
                lerp(starts, self.x, 1. - (1. - part).powf(1.8)),
                -high * (1. - part).powf(1.6) * waves,
            ],
            dir: self.dir,
            pose,
        }
    }

    /// It takes the shock, closes its wings along its back, and puts its
    /// feathers back in order.
    fn settles(&self, mut pose: Pose, since: f64) -> Seen {
        let down = if since < 0.14 {
            ease(since / 0.14)
        } else {
            1. - ease((since - 0.14) / 0.35)
        };
        let folds = ease(since / 0.42);
        pose.hip = 14.8 - 2.6 * down;
        pose.pitch = lerp(0.1, 0., ease(since / 0.3)) - 0.2 * down;
        pose.head = moved(REST, [-4. * down, 5. * down]);
        pose.look = -0.12 * down;
        pose.tail = 0.3 * (1. - folds);
        if since < 0.36 {
            pose.wing = Some(Wing {
                beat: 2.2 + since * 3.,
                large: 1. - folds,
                lift: lerp(0.5, -0.1, folds),
                long: lerp(1., 0.55, folds),
                sweep: 1.5 * folds,
            });
        } else {
            pose.lift = pose.lift.max(2. - (since - 0.36) * 5.);
        }
        let shakes = ((since - 0.55) / 0.1).clamp(0., 1.) * ((0.98 - since) / 0.12).clamp(0., 1.);
        let wave = ((since - 0.55) * 42.).sin() * shakes;
        pose.puff = 1.2 * shakes;
        pose.head = moved(pose.head, [wave, shakes]);
        pose.look += 0.14 * wave;
        pose.beard = -0.4 * wave;
        pose.tail += 0.09 * wave;
        pose.lift += 0.6 * shakes;
        if since > 1.02 && since < 1.13 {
            pose.blink = 1.;
        }
        self.stands(pose)
    }

    /// It looks where it goes first, and only then its body follows: one
    /// foot is thrown to that side, the other one comes after it, and its
    /// weight goes from one to the other.
    fn turns(&self, stands: Pose, was: f64, part: f64) -> Seen {
        let round = |part: f64| PI * (ease(part) + part.clamp(0., 1.)) / 2.;
        let body = round((part - 0.3) / 0.68);
        let head = round((part - 0.02) / 0.46);
        let starts = body < PI / 2.;
        let side = if starts { 1. } else { -1. };
        let step = ((part - 0.2) / 0.78).clamp(0., 1.) * 3.999;
        let second = step.floor() % 2. == 1.;
        let moves = (PI * (step % 1.)).sin();
        let low = (PI * part).sin();
        let mut feet = stands.feet;
        if step > 0. {
            let toes = [(0., 0.), (0.25, -0.6), (0.7, 0.5), (1., 0.)];
            let foot = &mut feet[usize::from(second)];
            foot.at[1] = -2.6 * moves;
            foot.toe = through(step % 1., &toes);
            foot.flare = -side * moves;
            foot.side = 1.6 * side * moves;
        }
        let pose = Pose {
            side: body.cos().abs(),
            head_side: head.cos() * side,
            hip: 14.8 - 0.9 * low + 0.7 * moves * low,
            head: moved(REST, [0., 0.8 * low]),
            look: -0.12 * low,
            pitch: -0.08 * low,
            roll: if second { -1.2 } else { 1.2 } * moves,
            feet,
            blink: if head.cos().abs() < 0.4 { 1. } else { 0. },
            tail: 0.12 * low,
            lift: stands.lift + if second { 0.8 } else { -0.4 } * moves,
            ..stands
        };
        Seen {
            dir: if starts { was } else { self.dir },
            ..self.stands(pose)
        }
    }

    /// It walks as it was filmed: long steps, the weight on one foot, then
    /// on the other. It does not hop, and its head does not go back and
    /// forth.
    fn walks(&self, stands: Pose, goes: f64, is_bent: bool, part: f64) -> Seen {
        let far = goes - self.x;
        let ahead = far.signum() * self.dir;
        let count = steps_for(far);
        // In steps: the first one and the last one take longer.
        let late = part * (count + 0.5);
        let done = if late < 1.3 {
            late / 1.3
        } else if late > count - 0.7 {
            count - 1. + ((late - count + 0.7) / 1.2).clamp(0., 1.)
        } else {
            late - 0.3
        };
        let walk = Walk {
            far: far.abs(),
            ahead,
            count,
            turn: done.floor().min(count - 1.),
            large: (far.abs() / count / 9.).clamp(0.45, 1.),
        };
        let part = (done - walk.turn).clamp(0., 1.);
        let here = walk.along(done);

        let rise = (PI * part).sin();
        let side = if walk.turn % 2. == 1. { -1. } else { 1. };
        let roll = side * rise * walk.large;
        let ends = if is_bent {
            1.
        } else {
            ease((count - done) / 0.9)
        };
        let leans = if ahead > 0. { 1. } else { 0.35 } * ease(done / 1.1) * ends;
        // Its head goes down on the way to the bone.
        let down = if is_bent {
            ease((done - count + 1.9) / 1.9)
        } else {
            0.
        };
        let bent = bent();
        let head = between(between(REST, [-11.8, -34.], leans), bent.head, down);
        let pose = Pose {
            keen: stands.keen || down > 0.3,
            feet: [0., 1.].map(|foot| walk.foot(foot, here, part)),
            hip: lerp(14.8, 13.7, leans) + 1.9 * walk.large * rise * ease(done * 2.) + 0.5 * down,
            pitch: lerp(-0.11 * leans, bent.pitch, down) + 0.035 * roll,
            head: moved(head, [0.5 * roll, -0.5 * rise * walk.large]),
            look: lerp(-0.24 * leans, bent.look, down),
            tail: lerp(0.08 * leans, bent.tail, down) - 0.05 * roll,
            sway: lerp(0.8, bent.sway, down) + 0.5 * roll,
            arch: lerp(0.4 * leans, bent.arch, down),
            lift: 0.35 + 1.1 * roll,
            ..stands
        };
        Seen {
            at: [self.x + far.signum() * here, 0.],
            ..self.stands(pose)
        }
    }

    /// It turns its head to who is there, thinks about it, and goes on.
    fn looks(&self, stands: Pose, since: f64) -> Seen {
        let left = self.to - self.from - since;
        let turned = ease(since / 0.28) * ease(left / 0.28);
        let leans = ease((since - 0.75) / 0.25) * ease((1.75 - since) / 0.25);
        self.stands(Pose {
            keen: false,
            head_side: (turned * PI / 2.).cos(),
            head: [lerp(-8.8, -7., turned), -34. - 0.6 * turned + leans],
            lean: leans,
            blink: if since > 1.2 && since < 1.32 { 1. } else { 0. },
            ..stands
        })
    }

    /// It looks up, crouches, opens its wings, jumps, and beats.
    fn leaves(&self, stands: Pose, way: f64, flies: f64, since: f64, room: f64) -> Seen {
        const CROUCHED: Spot = [-17.9, -22.8];
        if since < CROUCHES {
            let looks = ease(since / 0.3);
            let bends = ease((since - 0.38) / 0.36);
            let opens = ease((since - 0.5) / 0.35);
            return self.stands(Pose {
                hip: lerp(14.8, 11., bends),
                tail: 0.3 * bends,
                pitch: -0.46 * bends,
                head: between(between(REST, [-8., -36.8], looks), CROUCHED, bends),
                look: lerp(0.3 * looks, 0.12, bends),
                lift: stands.lift + 2. * bends,
                wing: (since > 0.52).then_some(Wing {
                    beat: 1.5,
                    large: opens,
                    lift: lerp(-0.1, 0.35, opens),
                    long: lerp(0.5, 1., opens),
                    sweep: 1.4 * (1. - opens),
                }),
                ..stands
            });
        }
        let since = since - CROUCHES;
        let part = since / flies;
        let up = ease(part * 2.6);
        let high = (room - 26.).clamp(0., 30.);
        let flying = flying();
        let pose = Pose {
            tucked: part > 0.3,
            hip: lerp(11.3, 17., up),
            pitch: lerp(-0.46, -0.8, up),
            tail: lerp(0.3, 0.6, up),
            head: between(CROUCHED, flying.head, up),
            look: 0.1,
            feet: [
                Foot::at(lerp(0., 6., up), lerp(0., -5., up)),
                Foot::at(lerp(4., 8., up), lerp(0., -5., up)),
            ],
            legs: -2. * up,
            wing: Some(Wing {
                beat: 1.5 + since * BEAT,
                lift: lerp(0.35, 0.12, up),
                sweep: 0.06,
                ..Wing::default()
            }),
            keen: stands.keen,
            lift: stands.lift,
            ..flying
        };
        Seen {
            at: [
                self.x + self.dir * way * part.powf(1.4),
                -high * (part * PI / 2.).sin() + 1.2 * (since * BEAT).sin() * up,
            ],
            dir: self.dir,
            pose,
        }
    }
}

/// A walk, in steps.
struct Walk {
    far: f64,
    /// 1 when it goes where it looks, -1 when it goes backwards.
    ahead: f64,
    count: f64,
    /// The step that is being made, and how large steps are.
    turn: f64,
    large: f64,
}

impl Walk {
    /// How far it is after some steps: it starts and stops little by little.
    fn along(&self, steps: f64) -> f64 {
        let part = (steps / self.count).clamp(0., 1.);
        let slow = (0.75 / self.count).min(0.5);
        let speed = 1. / (1. - slow);
        self.far
            * if part < slow {
                speed * part * part / (2. * slow)
            } else if part > 1. - slow {
                1. - speed * (1. - part).powi(2) / (2. * slow)
            } else {
                speed * (part - slow / 2.)
            }
    }

    /// A foot stays where it is until its turn: it never slides. Its heel
    /// leaves first, it goes by with its toes down, it is thrown far ahead
    /// with its toes up, and it slaps the ground.
    fn foot(&self, foot: f64, here: f64, part: f64) -> Foot {
        let large = self.large;
        let stands = FEET[foot as usize];
        let is_mine = self.turn % 2. == foot;
        let last = if is_mine { self.turn } else { self.turn - 1. };
        let spot = |step: f64| {
            if step < 0. {
                -stands
            } else if step + 2. >= self.count {
                self.ahead * self.along(self.count) - stands
            } else {
                self.ahead * self.along(step + 1.5)
            }
        };
        let is_first = self.turn == 0.;
        if is_mine {
            let heel = if is_first { 0. } else { -0.5 };
            let toes = [
                (0., heel),
                (0.2, -0.9),
                (0.5, -0.2),
                (0.72, 0.6),
                (0.88, 0.55),
                (1., 0.),
            ];
            let goes = lerp(spot(last - 2.), spot(last), ease((part - 0.08) / 0.76));
            let up = 4.2 * large * (PI * part.powf(0.8)).sin();
            return Foot {
                at: [self.ahead * here - goes, -up],
                toe: large * through(part, &toes),
                flare: large * through(part, &[(0., 0.), (0.4, 1.9), (0.8, 0.8), (1., -0.9)]),
                side: 0.,
            };
        }
        let leaves = if self.turn + 1. < self.count {
            ease((part - 0.6) / 0.4)
        } else {
            0.
        };
        Foot {
            at: [self.ahead * here - spot(last), 0.],
            toe: -0.5 * large * leaves,
            flare: if is_first {
                0.
            } else {
                -1.1 * large * (1. - ease(part / 0.35)) + 0.5 * large * (PI * part).sin()
            },
            side: 0.,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folded list, the least wide one, the standard one and a large one.
    const WIDTHS: [f64; 4] = [60., 180., 292., 700.];

    fn line(wide: f64, top: f64) -> Fallen {
        if wide < NARROW {
            Fallen {
                left: 28.,
                top,
                wide: 30.,
                high: 15.,
            }
        } else {
            Fallen {
                left: 36.,
                top,
                wide: wide - 44.,
                high: 50.,
            }
        }
    }

    /// The moments of the pictures of a scene, from its start to its end.
    fn moments(scene: &Scene) -> impl Iterator<Item = f64> + use<> {
        let count = (scene.ends * PICTURES).ceil() as u32;
        (0..count).map(|picture| f64::from(picture) / PICTURES)
    }

    #[test]
    fn every_bone_is_eaten_and_nothing_is_left() {
        for wide in WIDTHS {
            for seed in 0..40 {
                let mut scene = Scene::new(seed, wide, 300.);
                scene.fall(line(wide, 60.), 0.);
                let eats = |act: &&Act| matches!(act.doing, Doing::Eats { .. });
                let stay = scene.falls[0].bones.iter().filter(|bone| bone.stays);
                let eaten = scene.acts.iter().filter(eats).count();
                assert!(eaten >= 2 && eaten == stay.count(), "{seed} at {wide}");
                // It takes its time, and does not stay for ever.
                assert!((15. ..45.).contains(&scene.ends), "{}", scene.ends);
                assert!(!scene.is_over(scene.ends - 0.2) && scene.is_over(scene.ends));
                assert_eq!(scene.picture(scene.ends), []);
                // One thing after the other, without a hole.
                for pair in scene.acts.windows(2) {
                    assert_eq!(pair[0].to, pair[1].from);
                }
            }
        }
    }

    #[test]
    fn a_line_that_falls_later_does_not_change_what_was_seen() {
        for wide in WIDTHS {
            for seed in 0..6 {
                let mut scene = Scene::new(seed, wide, 300.);
                scene.fall(line(wide, 60.), 0.);
                for again in [0.1, 6., 14.] {
                    let before = scene.clone();
                    scene.fall(line(wide, 100.), again);
                    assert!(scene.ends > before.ends);
                    let seen = moments(&before).filter(|at| *at < again);
                    for at in seen.step_by(if again < 1. { 1 } else { 23 }) {
                        assert_eq!(scene.picture(at), before.picture(at), "{at} of {seed}");
                    }
                }
                // All are eaten, in as many visits as it takes.
                let is_eaten = |bone: &Bone| !bone.stays || bone.taken < scene.ends;
                assert!(
                    scene
                        .falls
                        .iter()
                        .all(|fall| fall.bones.iter().all(is_eaten))
                );
            }
        }
    }

    #[test]
    fn the_line_falls_to_the_ground_then_nothing_is_under_it() {
        // Also from under the ground, and in a room lower than the bird.
        for (high, top) in [(300., 60.), (48., -30.), (48., 48.)] {
            for wide in WIDTHS {
                let mut scene = Scene::new(3, wide, high);
                scene.fall(line(wide, top), 0.);
                let mut last = f64::NEG_INFINITY;
                for at in moments(&scene) {
                    for (_, line) in scene.falling(at) {
                        assert!(line.top >= last && line.top <= top.max(high - line.high));
                        last = line.top;
                    }
                }
                for dot in moments(&scene).step_by(11).flat_map(|at| scene.picture(at)) {
                    // A bone that turns as it lands is cut by the ground.
                    assert!(dot.top + dot.high <= 6, "{dot:?}");
                    assert!(dot.wide > 0 && dot.high > 0, "{dot:?}");
                }
                assert!(last > f64::NEG_INFINITY);
            }
        }
    }

    #[test]
    fn it_comes_and_leaves_by_either_side_and_seldom_looks_at_who_is_there() {
        let visits: Vec<_> = (0..400)
            .map(|seed| Visit::of(f64::from(seed), 0.))
            .collect();
        for from in [-1., 1.] {
            for to in [-1., 1.] {
                let same = visits
                    .iter()
                    .filter(|visit| visit.from == from && visit.to == to);
                assert!((60..140).contains(&same.count()));
            }
        }
        let looks = visits.iter().filter(|visit| visit.looks).count();
        assert!((25..80).contains(&looks), "{looks}");
    }

    #[test]
    fn it_never_jumps_and_a_foot_that_stands_does_not_slide() {
        for seed in 0..20 {
            let mut scene = Scene::new(seed, 292., 300.);
            scene.fall(line(292., 60.), 0.);
            for act in &scene.acts {
                let is_walk = matches!(act.doing, Doing::Walks { .. });
                let steps = ((act.to - act.from) * 100.) as u32;
                let seen: Vec<_> = (0..steps)
                    .filter_map(|step| scene.bird_doing(act.from + f64::from(step) / 100.))
                    .collect();
                for pair in seen.windows(2) {
                    let (one, next) = (&pair[0], &pair[1]);
                    let far = f64::hypot(next.at[0] - one.at[0], next.at[1] - one.at[1]);
                    assert!(far < 5., "{far} of {:?}", act.doing);
                    if !is_walk {
                        continue;
                    }
                    // Feet are drawn as seen by one that looks to the left.
                    for (foot, after) in one.pose.feet.iter().zip(next.pose.feet) {
                        if foot.at[1] == 0. && after.at[1] == 0. {
                            let was = one.at[0] - act.dir * foot.at[0];
                            let is = next.at[0] - act.dir * after.at[0];
                            assert!((was - is).abs() < 0.2, "{was} to {is}");
                        }
                    }
                }
            }
        }
    }
}
