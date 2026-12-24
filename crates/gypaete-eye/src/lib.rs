//! The eye of Gypaete, for the two programs that show it: the window, next
//! to its name, and the icon of the notification area. Its shape while its
//! lids move, and how a blink goes, so that both blink alike.
//!
//! Nothing here draws or waits: it says what the shape is made of, and how
//! far a blink is at a given time. The eyes at rest are drawings, in
//! `crates/gypaete-tray/icons`.

use std::time::{Duration, Instant};

/// How many agents that work are many.
const MANY: usize = 3;

/// The eye of the bearded vulture, for each thing it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eye {
    /// Closed: no daemon runs, or the session is stopped.
    Asleep,
    /// Open: a daemon runs, and no agent works.
    Awake,
    /// Its red globe larger: agents work.
    Working,
    /// Larger still: many do.
    Busy,
    /// Wide open, all red: an agent waits for the user.
    Attention,
}

/// The radii of an eye that is open: those of its globe, of its iris and of
/// its pupil, and that of the curve of its lids along the globe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Open {
    pub globe: f32,
    pub iris: f32,
    pub pupil: f32,
    pub lids: f32,
}

impl Eye {
    pub const ALL: [Eye; 5] = [
        Eye::Asleep,
        Eye::Awake,
        Eye::Working,
        Eye::Busy,
        Eye::Attention,
    ];

    /// The eye of a daemon that runs, with this many agents that wait for
    /// the user and that work.
    pub fn open(waiting: usize, working: usize) -> Self {
        match (waiting, working) {
            (0, 0) => Eye::Awake,
            (0, working) if working < MANY => Eye::Working,
            (0, _) => Eye::Busy,
            _ => Eye::Attention,
        }
    }

    /// What the drawing of this eye is made of. `None` for the closed one.
    pub fn radii(self) -> Option<Open> {
        let (globe, iris, pupil, lids) = match self {
            Eye::Awake => (16., 10.4, 5.4, 40.07),
            Eye::Working => (18.6, 11.6, 5.8, 36.35),
            Eye::Busy => (21.2, 12.8, 6.4, 33.86),
            Eye::Attention => (24., 14., 7., 32.27),
            Eye::Asleep => return None,
        };
        Some(Open {
            globe,
            iris,
            pupil,
            lids,
        })
    }
}

/// The side of the drawings of the eye, and the middle of it.
pub const SIDE: f32 = 64.;
pub const MIDDLE: f32 = 32.;

/// The colors of the eye, which are the same wherever it is shown.
pub const LIDS: u32 = 0xa0_2e_5b;
pub const GLOBE: u32 = 0xe0_18_2d;
pub const IRIS: u32 = 0xff_ee_cb;
pub const PUPIL: u32 = 0x1a_0d_13;

/// One of the two lids, the other being the same turned half way round: a
/// curve along the outside of the eye, from one end to the other, and
/// another one back along its globe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lid {
    pub ends: [(f32, f32); 2],
    /// The radius of the curve along the outside.
    pub outside: f32,
    /// What the curve back is pulled to, from its start and from its end.
    pub pulls: [(f32, f32); 2],
}

impl Lid {
    /// The lid of the closed eye, as it is drawn.
    pub const CLOSED: Self = Self {
        ends: [(3.67, 37.16), (60.33, 23.04)],
        outside: 29.2,
        pulls: [(46., 42.1), (18., 18.1)],
    };

    /// The lid of an open eye, whose curve along the globe has this radius,
    /// once it is `nearer` to the outside than it is drawn.
    pub fn open(radius: f32, nearer: f32) -> Self {
        let ends: [(f32, f32); 2] = [(1.3, 36.31), (59.37, 17.45)];
        let [(x0, y0), (x1, y1)] = ends;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let half = dx.hypot(dy) / 2.;
        // How far the curve goes from the line between its ends, and the
        // radius of the one that goes further.
        let deep = radius - (radius * radius - half * half).sqrt() + nearer;
        let radius = (half * half + deep * deep) / (2. * deep);
        // The same curve, given by what it is pulled to.
        let angle = (half / radius).asin();
        let pull = 4. / 3. * (angle / 2.).tan() * radius;
        let (along, across) = (pull * angle.cos(), pull * angle.sin());
        let (ux, uy) = (dx / (2. * half), dy / (2. * half));
        Self {
            ends,
            outside: 31.,
            pulls: [
                (x1 - along * ux + across * uy, y1 - along * uy - across * ux),
                (x0 + along * ux + across * uy, y0 + along * uy - across * ux),
            ],
        }
    }

    /// This lid, `part` of the way to another.
    #[must_use]
    pub fn towards(self, other: Self, part: f32) -> Self {
        let between = |from: f32, to: f32| from + (to - from) * part;
        let points = |from: [(f32, f32); 2], to: [(f32, f32); 2]| {
            [0, 1].map(|at| {
                let ((x0, y0), (x1, y1)) = (from[at], to[at]);
                (between(x0, x1), between(y0, y1))
            })
        };
        Self {
            ends: points(self.ends, other.ends),
            outside: between(self.outside, other.outside),
            pulls: points(self.pulls, other.pulls),
        }
    }
}

/// How much is seen of what is behind the lids once they are `closed` that
/// far, both from 0 to 1. It is behind them while they close, and has faded
/// away once they have: there is a line between them.
pub fn seen(closed: f32) -> f32 {
    1. - ease(((closed - 0.5) / 0.5).clamp(0., 1.))
}

/// Slow, then fast, then slow again: from 0 to 1.
pub fn ease(part: f32) -> f32 {
    if part < 0.5 {
        4. * part.powi(3)
    } else {
        1. - (2. - 2. * part).powi(3) / 2.
    }
}

/// How far a move that lasts `lasts` is, from 0 to 1.
pub fn part(since: Instant, lasts: Duration, now: Instant) -> f32 {
    let gone = now.saturating_duration_since(since);
    (gone.as_secs_f32() / lasts.as_secs_f32()).min(1.)
}

/// The lids of the eye close, and open again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blink {
    /// When they began to close.
    since: Instant,
}

impl Blink {
    /// How long the lids take to close, stay closed, and take to open
    /// again.
    pub const CLOSES: Duration = Duration::from_millis(150);
    pub const STAYS: Duration = Duration::from_millis(70);
    pub const OPENS: Duration = Duration::from_millis(260);

    pub fn new(now: Instant) -> Self {
        Self { since: now }
    }

    /// The eye is asked to blink again. Lids that close already go on, and
    /// those that open close from where they are.
    #[must_use]
    pub fn again(self, now: Instant) -> Self {
        let opens = self.since + Self::CLOSES + Self::STAYS;
        if now <= opens {
            return self;
        }
        let open = part(opens, Self::OPENS, now);
        let since = now.checked_sub(Self::CLOSES.mul_f32(1. - open));
        Self::new(since.unwrap_or(now))
    }

    /// How far the lids are closed, from 0 to 1.
    pub fn closed(self, now: Instant) -> f32 {
        let opens = self.since + Self::CLOSES + Self::STAYS;
        if now < opens {
            ease(part(self.since, Self::CLOSES, now))
        } else {
            1. - ease(part(opens, Self::OPENS, now))
        }
    }

    /// Whether the lids are open again, and stay so.
    pub fn is_over(self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= Self::CLOSES + Self::STAYS + Self::OPENS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_more_agents_work_the_larger_the_eye() {
        assert_eq!(Eye::open(0, 0), Eye::Awake);
        assert_eq!(Eye::open(0, 1), Eye::Working);
        assert_eq!(Eye::open(0, 2), Eye::Working);
        assert_eq!(Eye::open(0, 3), Eye::Busy);
        assert_eq!(Eye::open(1, 3), Eye::Attention);
    }

    #[test]
    fn the_eye_that_moves_is_the_one_that_is_drawn() {
        let drawings = [
            (
                Eye::Awake,
                include_str!("../../gypaete-tray/icons/gypaete-eye.svg"),
            ),
            (
                Eye::Working,
                include_str!("../../gypaete-tray/icons/gypaete-eye-working.svg"),
            ),
            (
                Eye::Busy,
                include_str!("../../gypaete-tray/icons/gypaete-eye-busy.svg"),
            ),
            (
                Eye::Attention,
                include_str!("../../gypaete-tray/icons/gypaete-eye-attention.svg"),
            ),
        ];
        for (eye, drawing) in drawings {
            let open = eye.radii().expect("it is open");
            for (radius, color) in [(open.globe, GLOBE), (open.iris, IRIS), (open.pupil, PUPIL)] {
                let circle = format!(r##"r="{radius}" fill="#{color:06x}""##);
                assert!(drawing.contains(&circle), "{eye:?}: {circle}");
            }
            let lid = format!(
                "M1.30 36.31A31 31 0 0 1 59.37 17.45A{0} {0} 0 0 0 1.30 36.31Z",
                open.lids
            );
            assert!(drawing.contains(&lid), "{eye:?}: {lid}");
            assert!(drawing.contains(&format!(r##"fill="#{LIDS:06x}""##)));

            // The curve given by what it is pulled to is the one of the
            // drawing: its middle is as far from its ends.
            let middle = |lid: Lid| {
                let [(x0, y0), (x3, y3)] = lid.ends;
                let [(x2, y2), (x1, y1)] = lid.pulls;
                let of = |a: f32, b: f32, c: f32, d: f32| (a + 3. * b + 3. * c + d) / 8.;
                let (x, y) = (of(x0, x1, x2, x3), of(y0, y1, y2, y3));
                (x - MIDDLE).hypot(y - MIDDLE)
            };
            let far = middle(Lid::open(open.lids, 0.));
            // The globe never touches its lids, however hard it looks.
            let gap = far - open.globe;
            assert!((3. ..4.).contains(&gap), "{eye:?}: {gap}");
            let nearer = middle(Lid::open(open.lids, 2.)) - far;
            assert!((nearer - 2.).abs() < 0.01, "{eye:?}: {nearer}");
        }
        // The closed one is raised by 1.9 where it is drawn.
        let asleep = include_str!("../../gypaete-tray/icons/gypaete-eye-asleep.svg");
        assert!(asleep.contains(
            "M3.67 39.06A29.2 29.2 0 0 1 60.33 24.94C46 44 18 20 3.67 39.06Z\" \
             transform=\"rotate(0 32 32) translate(0 -1.9)"
        ));
        assert_eq!(Eye::Asleep.radii(), None);
    }

    #[test]
    fn a_blink_closes_the_lids_and_opens_them_again() {
        let start = Instant::now();
        let blink = Blink::new(start);
        let shut = start + Blink::CLOSES;
        assert!(blink.closed(start) == 0. && !blink.is_over(start));
        assert!(blink.closed(shut) == 1. && blink.closed(shut + Blink::STAYS / 2) == 1.);
        let open = shut + Blink::STAYS + Blink::OPENS;
        assert!(blink.closed(open) == 0. && blink.is_over(open));
        // What is behind the lids is gone while they are closed.
        assert!(seen(0.) == 1. && seen(0.5) == 1. && seen(1.) == 0.);

        // Asked again while it closes, it goes on; while it opens, it closes
        // from where it is; and once it is over it starts anew.
        assert_eq!(blink.again(start + Blink::CLOSES / 2), blink);
        let opening = shut + Blink::STAYS + Blink::OPENS / 2;
        let again = blink.again(opening);
        assert!((again.closed(opening) - blink.closed(opening)).abs() < 0.05);
        assert!(!again.is_over(open));
        assert_eq!(blink.again(open), Blink::new(open));
    }
}
