//! The bearded vulture: a skeleton that is turned into cells.
//!
//! It looks to the left. The origin is the ground between its feet, and up
//! is negative. Its proportions, its colors and the way it stands are those
//! of the real one.

use super::cells::{
    Cells, Edge, Paint, Spot, between, cell_of, curve, lerp, moved, turned, turned_around, whole,
};

/// A foot: where it is, and how it is held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Foot {
    pub(super) at: Spot,
    /// Under 0 its heel is up, and over 0 its toes are.
    pub(super) toe: f64,
    /// How far behind its feathers are.
    pub(super) flare: f64,
    /// How far it is to the side, when the bird is seen from the front.
    pub(super) side: f64,
}

impl Foot {
    pub(super) fn at(x: f64, y: f64) -> Self {
        Self {
            at: [x, y],
            ..Self::default()
        }
    }
}

/// The wings, when they are open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Wing {
    /// Where the beat is, as an angle.
    pub(super) beat: f64,
    /// How large it is.
    pub(super) large: f64,
    /// How high the wings are around it.
    pub(super) lift: f64,
    /// How long they are: 1 when they are fully open.
    pub(super) long: f64,
    /// How far back they go.
    pub(super) sweep: f64,
}

impl Default for Wing {
    fn default() -> Self {
        Self {
            beat: 0.,
            large: 1.,
            lift: 0.,
            long: 1.,
            sweep: 0.,
        }
    }
}

/// A bone in the beak: where its middle is from the head, its angle, and
/// whether it goes behind the beak.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Held {
    pub(super) at: Spot,
    pub(super) angle: f64,
    pub(super) behind: bool,
    pub(super) long: f64,
}

/// How the bird is held. Lengths are in cells and angles in radians.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pose {
    /// How far it leans, forward under 0.
    pub(super) pitch: f64,
    /// How high its hip is.
    pub(super) hip: f64,
    pub(super) head: Spot,
    /// Where it looks: down under 0.
    pub(super) look: f64,
    /// How far its beak is open.
    pub(super) open: f64,
    /// Its eye is closed at 1.
    pub(super) blink: f64,
    /// Something catches its eye.
    pub(super) keen: bool,
    /// Where what it swallows is in its neck: from the head at 0 to the
    /// breast at 1, and nothing under 0.
    pub(super) gulp: f64,
    pub(super) tail: f64,
    /// How ruffled its feathers are.
    pub(super) puff: f64,
    /// How high the shoulder of the folded wing is.
    pub(super) lift: f64,
    pub(super) beard: f64,
    /// How its neck bends: back, and up.
    pub(super) sway: f64,
    pub(super) arch: f64,
    /// How far its weight goes to the side, when it turns round.
    pub(super) roll: f64,
    /// How much of its side is seen: 1 from the side, 0 from the front. The
    /// same for its head, under 0 when it looks behind.
    pub(super) side: f64,
    pub(super) head_side: f64,
    /// How far its head leans, when it looks at who is there.
    pub(super) lean: f64,
    /// How far back its feet hang.
    pub(super) legs: f64,
    pub(super) feet: [Foot; 2],
    /// It stands: nothing of it is under the ground.
    pub(super) grounded: bool,
    /// It flies, with its feet in its feathers.
    pub(super) tucked: bool,
    pub(super) wing: Option<Wing>,
    pub(super) bone: Option<Held>,
}

/// Where its head is when it stands.
pub(super) const REST: Spot = [-8.2, -35.6];
/// Where its feet are when it stands, along the ground.
pub(super) const FEET: [f64; 2] = [2.5, -4.5];

impl Default for Pose {
    /// It stands, seen from its side.
    fn default() -> Self {
        Self {
            pitch: 0.,
            hip: 14.8,
            head: REST,
            look: 0.,
            open: 0.,
            blink: 0.,
            keen: false,
            gulp: -1.,
            tail: 0.,
            puff: 0.,
            lift: 0.,
            beard: 0.,
            sway: 0.8,
            arch: 0.,
            roll: 0.,
            side: 1.,
            head_side: 1.,
            lean: 0.,
            legs: 0.,
            feet: FEET.map(|x| Foot::at(x, 0.)),
            grounded: false,
            tucked: false,
            wing: None,
            bone: None,
        }
    }
}

/// A bone: a shaft of two cells, and two knobs at each end.
pub(super) fn draw_bone(cells: &mut Cells, [x, y]: Spot, angle: f64, long: f64, edge: Edge) {
    let (sin, cos) = angle.sin_cos();
    let half = long / 2.;
    let at = |along: f64, beside: f64| {
        [
            x + cos * along - sin * beside,
            y + sin * along + cos * beside,
        ]
    };
    let shaft = [at(-half, 0.), at(half, 0.)];
    cells.limb(&shaft, &[1.8, 1.8], Paint::Bone, edge);
    for end in [-half, half] {
        for beside in [-1.1, 1.1] {
            cells.limb(&[at(end, beside); 2], &[2., 2.], Paint::Bone, edge);
        }
    }
    cells.limb(&shaft, &[2.1, 2.1], Paint::Bone, Edge::None);
    // Its shade is under it.
    let under = if cos < 0. { -0.9 } else { 0.9 };
    let shade = [at(2. - half, under), at(half - 2., under)];
    cells.limb(&shade, &[0.9, 0.9], Paint::BoneShade, Edge::None);
}

/// The paints of a drawing made by hand.
fn paint_of(letter: char) -> Option<Paint> {
    Some(match letter {
        'C' => Paint::Cream,
        'c' => Paint::CreamShade,
        'K' => Paint::Mask,
        'Y' => Paint::Horn,
        'y' => Paint::HornShade,
        'E' => Paint::Ring,
        'e' => Paint::RingShade,
        'F' => Paint::RingKeen,
        'I' => Paint::Iris,
        _ => return None,
    })
}

/// Its head when it looks at who looks at it.
const FACE: [&str; 11] = [
    "..CCCCC..",
    ".CCCYCCC.",
    "CKEEYEEKC",
    "KEIKYKIEK",
    "CKEEYEEKC",
    ".CKYYYKC.",
    ".cKYyYKc.",
    "..cKyKc..",
    "...KKK...",
    "...K.K...",
    "....K....",
];
/// What it is from its third row on when its eyes are closed.
const FACE_ASLEEP: [&str; 3] = ["CKKKYKKKC", "KcccYcccK", "CKKKYKKKC"];

fn draw_face(cells: &mut Cells, [x, y]: Spot, pose: &Pose) {
    let mut face = FACE;
    if pose.blink >= 1. {
        face[2..5].copy_from_slice(&FACE_ASLEEP);
    }
    let (left, top) = (whole(x) - 4, whole(y) - 4);
    let mut all = Vec::new();
    for (row, letters) in (0..).zip(face) {
        for (column, letter) in (0..).zip(letters.chars()) {
            if let Some(paint) = paint_of(letter) {
                // It leans to one side by moving its columns.
                let down = whole(f64::from(column - 4) * 0.3 * pose.lean);
                all.push(((left + column, top + row + down), paint));
            }
        }
    }
    let places: Vec<_> = all.iter().map(|(at, _)| *at).collect();
    cells.put(&places, |_, _| Paint::Mask, Edge::Drawn);
    for (at, paint) in all {
        cells.set(at, paint);
    }
}

/// Its eye from the side: a red ring, a pale iris, and the pupil, which
/// looks ahead.
fn eye(pose: &Pose) -> [&'static str; 3] {
    match (pose.blink, pose.keen) {
        (closed, _) if closed >= 1. => ["KKKK", "cccc", "KKKK"],
        (closed, true) if closed > 0. => ["cccc", "FKIF", "eFFe"],
        (closed, false) if closed > 0. => ["cccc", "EKIE", "eEEe"],
        (_, true) => ["FFFF", "FKIF", "FFFF"],
        (_, false) => ["eEEe", "EKIE", "eEEe"],
    }
}

/// What the parts of the body are placed with.
struct Body<'a> {
    pose: &'a Pose,
    lean: f64,
    side: f64,
    /// It is seen from the front.
    facing: bool,
    /// How far it is to the side.
    aside: f64,
}

impl<'a> Body<'a> {
    fn of(pose: &'a Pose) -> Self {
        let side = pose.side.max(0.05);
        Self {
            pose,
            lean: pose.pitch - if pose.tucked { 0. } else { 0.08 },
            side,
            facing: pose.side < 0.42,
            aside: pose.roll * (1. - side),
        }
    }

    /// Where a point given from the hip is once it leans.
    fn leant(&self, spot: Spot) -> Spot {
        moved(turned(spot, self.lean), [0., -self.pose.hip])
    }

    fn at(&self, spot: Spot) -> Spot {
        let [x, y] = self.leant(spot);
        [x * self.side + self.aside, y]
    }

    /// The breast is nearly as broad from the front as from the side, and
    /// hides the start of the wing when it is seen from between the two.
    fn breast(&self, spot: Spot) -> Spot {
        let [x, y] = self.leant(spot);
        let narrower = if x < 0. { self.broad() } else { self.side };
        [x * narrower + self.aside, y]
    }

    fn broad(&self) -> f64 {
        lerp(0.86, 1., self.side)
    }

    /// The folded wing, which is over the side of the body.
    fn wing(&self, spot: Spot) -> Spot {
        moved(self.at(spot), [(1. - self.side) * 3., 0.])
    }

    fn all<const N: usize>(&self, spots: [Spot; N]) -> [Spot; N] {
        spots.map(|spot| self.at(spot))
    }

    fn on_wing<const N: usize>(&self, spots: [Spot; N]) -> [Spot; N] {
        spots.map(|spot| self.wing(spot))
    }

    /// An open wing: the arm, then the hand, which follows it.
    fn draw_open_wing(&self, cells: &mut Cells, wing: Wing, near: bool) {
        const PARTS: usize = 12;
        let part = |index: usize| index as f64 / PARTS as f64;
        let large = wing.large.min(1.);
        let shoulder = self.at([-2.6, -12.]);
        let (lean, start) = if near {
            (0.5, shoulder)
        } else {
            (-0.34, moved(shoulder, [-2., -1.]))
        };
        let broad = lerp(4.5, 7.4, wing.long);
        // It goes down open, and up half closed, and its tip comes last.
        let closes = (wing.beat - 0.5).cos().max(0.) * large;
        let lags = 1.6 * (wing.beat - 0.9).cos() * large;
        let step = 30. * wing.long * (1. - 0.24 * closes) / PARTS as f64;
        let mut bones = vec![start];
        let mut last = start;
        for index in 1..=PARTS {
            let far = part(index);
            let angle = wing.lift + wing.large * (0.6 + 0.62 * far) * (wing.beat - 1.5 * far).sin();
            let back = -0.14 + 0.62 * far * far + closes * 0.75 * far + wing.sweep;
            last = moved(
                last,
                [back * step, (lean * angle.cos() - angle.sin()) * step],
            );
            bones.push(last);
        }
        let (mut front, mut back) = (Vec::new(), Vec::new());
        for (index, bone) in bones.iter().enumerate() {
            let far = part(index);
            let deep = if far < 0.45 {
                1.
            } else {
                1. - 0.86 * ((far - 0.45) / 0.55).powf(1.5)
            };
            front.push(moved(*bone, [-1.2 * (1. - far), 0.]));
            let trails = 1.4 * (1. - far) + lags * far * 1.2;
            back.push(moved(*bone, [broad * deep, trails]));
        }
        let (dark, middle, edge) = if near {
            (Paint::SlateDark, Paint::Slate, Edge::Drawn)
        } else {
            (Paint::Line, Paint::SlateDark, Edge::None)
        };
        let around: Vec<_> = front.iter().chain(back.iter().rev()).copied().collect();
        cells.fill_soft(&around, dark, edge);
        // What covers the front of it is lighter.
        let cover = &front[..PARTS - 1];
        let under = |index: usize| between(front[index], back[index], 0.55 - 0.25 * part(index));
        let covers: Vec<_> = cover
            .iter()
            .copied()
            .chain((0..cover.len()).rev().map(under))
            .collect();
        cells.fill_soft(&covers, middle, Edge::None);
        if near {
            let light: Vec<_> = front[..PARTS - 3]
                .iter()
                .map(|spot| moved(*spot, [0.7, 0.4]))
                .collect();
            cells.limb(&light, &[1.; PARTS], Paint::SlateLight, Edge::None);
        }
        // Long feathers, and the ends of the last ones apart.
        for index in (3..PARTS).step_by(2) {
            let feather = [
                between(front[index], back[index], 0.6),
                moved(back[index], [0.4, 0.4]),
            ];
            cells.limb(&feather, &[0.8, 0.8], Paint::Line, Edge::None);
        }
        for end in &back[PARTS - 3..PARTS] {
            let feather = [*end, moved(*end, [1.7, 0.6 + lags * 0.4])];
            cells.limb(&feather, &[1.1, 0.8], dark, Edge::None);
        }
    }

    /// The tail: long, and pointed like a wedge.
    fn draw_tail(&self, cells: &mut Cells) {
        if self.facing {
            let tail = [[0., -11.], [0., -3.]];
            cells.limb(&tail, &[4.6, 3.], Paint::SlateDark, Edge::None);
            return;
        }
        let tail = |spot| self.at(turned_around(spot, self.pose.tail, [6., 1.]));
        let wedge = [
            [7., 0.],
            [16., 4.4],
            [24., 8.6],
            [31.5, 13.2],
            [24., 11.6],
            [16., 8.],
            [7., 4.],
        ];
        cells.fill_soft(&wedge.map(tail), Paint::SlateDark, Edge::None);
        let light = [[15., 5.], [22., 8.4], [29., 12.]].map(tail);
        cells.limb(&light, &[1., 1., 0.8], Paint::Slate, Edge::None);
        let line = [[14., 6.4], [19., 8.6], [25., 11.4]].map(tail);
        cells.limb(&line, &[0.8; 3], Paint::Line, Edge::None);
    }

    /// A leg: feathers down to the foot, like trousers. The second one is
    /// behind the body when it is seen from the side.
    fn draw_leg(&self, cells: &mut Cells, second: bool) {
        let (side, facing) = (self.side, self.facing);
        let far = second && !facing;
        // The foot turns on its heel when its toes are up, and on its toes
        // when its heel is. Its feathers come after it.
        let held = self.pose.feet[usize::from(second)];
        let apart = if second { -4.4 } else { 4.4 };
        let ground = [lerp(apart, held.at[0], side) + held.side, held.at[1]];
        let tip = -1. - 2.4 * side;
        let top = if facing {
            [ground[0] * 0.8 + self.aside, 1. - self.pose.hip]
        } else {
            self.at(if second { [-2.4, -0.6] } else { [2.6, -1.6] })
        };
        let around = [if held.toe > 0. { 1.6 } else { tip }, -0.5];
        let foot = |spot| moved(turned_around(spot, held.toe * side, around), ground);
        let ankle = moved(foot([0.8, -2.8]), [self.pose.legs, 0.]);
        let knee = [
            lerp(top[0], ankle[0], 0.55) - (1.3 - 0.5 * ground[1]) * side,
            lerp(top[1], ankle[1], 0.52),
        ];
        let shin = [ankle, foot([0.5, -0.8])];
        cells.limb(&shin, &[2.2, 1.8], Paint::HornShade, Edge::None);
        let toes = [foot([1.6, -0.6]), foot([tip, -0.5])];
        let horn = if far { Paint::HornShade } else { Paint::Horn };
        cells.limb(&toes, &[1.2, 1.1], horn, Edge::None);
        for claw in [[tip - 0.2, -0.5], [2., -0.5]] {
            cells.set(cell_of(foot(claw)), Paint::Line);
        }
        let wool = |x: f64, y: f64| {
            let down = (y - top[1]) / (ankle[1] - top[1]);
            let beside = x - lerp(top[0], ankle[0], down);
            if far || beside > 2.2 {
                Paint::BreastShade
            } else if beside < -1.6 {
                Paint::Cream
            } else {
                Paint::Breast
            }
        };
        let (thigh, calf) = match (facing, far) {
            (true, _) => ([6.4, 5.4, 3.], [4.6, 4.2, 2.8]),
            (false, true) => ([6.8, 5.6, 3.2], [5., 4.8, 3.2]),
            (false, false) => ([8.8, 7., 3.6], [6., 5.6, 3.6]),
        };
        let edge = if far { Edge::None } else { Edge::Drawn };
        cells.limb_with(&[top, knee, ankle], &thigh, wool, edge);
        let cuff = [
            lerp(knee[0], ankle[0], 0.75) + 0.6 + held.flare,
            lerp(knee[1], ankle[1], 0.8),
        ];
        let calves = [between(top, knee, 0.6), knee, cuff];
        cells.limb_with(&calves, &calf, wool, Edge::None);
        if !far {
            let heel = (whole(ankle[0] + 1.), whole(ankle[1] + 0.4));
            cells.set(heel, Paint::BreastShade);
        }
    }

    /// The breast seen from the front, between the two wings.
    fn draw_front(&self, cells: &mut Cells) {
        let (hip, aside) = (-self.pose.hip, self.aside);
        let breast = [
            [-5.6, -14.],
            [-7.8, -9.],
            [-7., -1.],
            [0., 3.],
            [7., -1.],
            [7.8, -9.],
            [5.6, -14.],
            [0., -15.4],
        ];
        let breast = breast.map(|spot| moved(spot, [aside, hip]));
        cells.fill_round(&breast, |x, y| {
            let speckled = (x.floor() as i32 * 5 + y.floor() as i32 * 3 + 200) % 11 == 0;
            if y < hip - 11. {
                Paint::Rust
            } else if y < hip - 9. {
                Paint::RustLight
            } else if (x - aside).abs() > 5. || speckled {
                Paint::BreastShade
            } else {
                Paint::Breast
            }
        });
        for side in [-1., 1.] {
            let on_side = |[x, y]: Spot| [x * side + aside, hip + y];
            let wing = [
                [4., -14.6],
                [7.6, -12.6],
                [10., -5.],
                [8.4, 3.],
                [6.6, 4.8],
                [6.6, -5.],
            ];
            cells.fill_soft(&wing.map(on_side), Paint::Slate, Edge::Drawn);
            let shade = [[8.4, -6.], [7.6, 3.]].map(on_side);
            cells.limb(&shade, &[1.4, 1.], Paint::SlateDark, Edge::None);
        }
    }

    /// The trunk seen from its side: the breast, and the back under the
    /// wing.
    fn draw_trunk(&self, cells: &mut Cells) {
        let puff = self.pose.puff;
        let (tucked, open) = (self.pose.tucked, self.pose.wing.is_some());
        let trunk: &[Spot] = if tucked {
            &[
                [-9.4, -14.6],
                [-11., -9.8],
                [-8.6, -3.4],
                [-1.2, 2.],
                [6., 4.],
                [13., 4.6],
                [8.4, -4.8],
                [3.6, -11.],
                [-3.4, -15.],
            ]
        } else {
            &[
                [-9.4 - puff, -15.6],
                [-12.2 - puff, -10.8],
                [-11.8 - puff, -5.6],
                [-8.6, -0.4 + puff],
                [-3., 2.2 + puff],
                [4., 3.],
                [9., 2.4],
                [11., 0.],
                [8. + puff, -6.6],
                [4. + puff, -12.],
                [-2., -15.6],
            ]
        };
        let trunk: Vec<_> = trunk.iter().map(|spot| self.breast(*spot)).collect();
        cells.fill_round(&trunk, |x, y| {
            let beside = x - self.aside;
            let narrower = if beside < 0. { self.broad() } else { self.side };
            let [along, down] = turned([beside / narrower, y + self.pose.hip], -self.lean);
            if along > 7. {
                return Paint::SlateDark;
            }
            let shoulder = if down < -10. { 3. } else { 0. };
            if open && along > 2. - down * 0.12 - shoulder {
                return if down < 1. {
                    Paint::Slate
                } else {
                    Paint::BreastShade
                };
            }
            let wave = f64::from((x.floor() as i32 * 7 + 700) % 3) * 0.8;
            if along > -4.6 && down < if tucked { -8. } else { -9.6 } {
                if tucked {
                    Paint::Slate
                } else {
                    Paint::SlateDark
                }
            } else if down < -12.4 + wave && along < -8. {
                Paint::Rust
            } else if down < -10.6 + wave {
                Paint::RustLight
            } else if down > 1.6 || along > 1. {
                Paint::BreastShade
            } else if along < -10.4 {
                Paint::Cream
            } else {
                Paint::Breast
            }
        });
        // The breast is not smooth.
        if !tucked {
            for spot in [[-8.2, -7.6], [-7., -3.8], [-9.8, -5.2]] {
                let from = self.breast(spot);
                let tuft = [from, moved(from, [1., 1.])];
                cells.limb(&tuft, &[0.9, 0.9], Paint::BreastShade, Edge::None);
            }
        }
    }

    /// Its feet in its feathers, when it flies.
    fn draw_tucked_feet(&self, cells: &mut Cells) {
        let feathers = self.all([[3., 0.4], [10., 3.8]]);
        cells.limb(&feathers, &[4.4, 3.], Paint::Breast, Edge::None);
        let toes = self.all([[10.5, 4.], [14.5, 5.4]]);
        cells.limb(&toes, &[1.6, 1.2], Paint::Horn, Edge::None);
    }

    /// The wing when it is folded: it goes over the side of the body.
    fn draw_folded_wing(&self, cells: &mut Cells) {
        let lift = self.pose.lift;
        let wing = self.on_wing([
            [-1.8, -13.4 - lift],
            [-4., -10. - lift],
            [-3.8, -5.8],
            [-1.6, -1.6],
            [3., 2.],
            [9., 4.8],
            [15., 6.6],
            [21., 9.],
            [27.5, 12.],
            [21., 6.4],
            [14., 0.4],
            [8.6, -5.6],
            [4.4, -11. - lift],
            [1.2, -13.8 - lift],
        ]);
        cells.fill_soft(&wing, Paint::Slate, Edge::Drawn);
        let long_feathers = self.on_wing([
            [2.4, -1.6],
            [8., 1.],
            [13., 1.4],
            [14., 0.4],
            [21., 6.4],
            [27.5, 12.],
            [21., 9.],
            [15., 6.6],
            [9., 4.8],
            [3., 2.],
        ]);
        cells.fill_soft(&long_feathers, Paint::SlateDark, Edge::None);
        let front = self.on_wing([[-1.8, -11.8 - lift], [-3.2, -9. - lift], [-2.8, -5.6]]);
        cells.limb(&front, &[1.2, 1.2, 1.], Paint::SlateLight, Edge::None);
        for feather in [
            [[0., -9.4], [3., -7.6]],
            [[1.4, -11.], [5.6, -7.8]],
            [[-0.6, -5.8], [3.4, -4.]],
            [[3.6, -7.], [7., -4.4]],
            [[2.6, -3.6], [6., -1.6]],
            [[7.4, -3.], [10.4, -0.4]],
        ] {
            let feather = self.on_wing(feather);
            cells.limb(&feather, &[0.9, 0.9], Paint::SlateLight, Edge::None);
        }
        for line in [[[5.4, 0.8], [15., 4.6]], [[13., 3.], [22., 8.]]] {
            cells.limb(&self.on_wing(line), &[0.8, 0.8], Paint::Line, Edge::None);
        }
    }
}

/// What the parts of the head are placed with.
struct Head<'a> {
    pose: &'a Pose,
    at: Spot,
    side: f64,
}

impl Head<'_> {
    /// Its parts are given larger than they are.
    const SCALE: f64 = 0.64;

    fn at(&self, spot: Spot) -> Spot {
        let [x, y] = turned(spot.map(|value| value * Self::SCALE), self.pose.look);
        [self.at[0] + x * self.side, self.at[1] + y]
    }

    /// The lower half of the beak, which opens.
    fn jaw(&self, spot: Spot) -> Spot {
        self.at(turned_around(spot, -self.pose.open * 0.75, [-4., 1.5]))
    }

    fn draw_bone(&self, cells: &mut Cells, behind: bool) {
        if let Some(bone) = self.pose.bone.filter(|bone| bone.behind == behind) {
            let angle = self.pose.look + bone.angle;
            draw_bone(cells, self.at(bone.at), angle, bone.long, Edge::Drawn);
        }
    }

    fn draw(&self, cells: &mut Cells) {
        self.draw_bone(cells, true);
        if self.pose.open > 0.1 {
            let mouth = [
                self.at([-4., 0.]),
                self.at([-12., 1.6]),
                self.jaw([-11.4, 2.6]),
                self.jaw([-4., 3.]),
            ];
            cells.fill(&mouth, Paint::Mouth, Edge::None);
        }
        let jaw = [
            [-4., 0.8],
            [-10.6, 1.],
            [-11.4, 2.],
            [-9., 2.8],
            [-3.5, 3.4],
        ];
        let jaw = jaw.map(|spot| self.jaw(spot));
        cells.fill(&jaw, Paint::HornShade, Edge::Drawn);
        self.draw_skull(cells);
        self.draw_beard(cells);
        let beak = [
            [-3.6, -4.2],
            [-8.4, -3.4],
            [-12.6, -2.2],
            [-14.9, 0.],
            [-14.8, 3.2],
            [-13., 1.2],
            [-10., 1.],
            [-9.4, -0.8],
            [-6.6, -2.2],
        ];
        let beak = beak.map(|spot| self.at(spot));
        cells.fill(&beak, Paint::Horn, Edge::Drawn);
        let hook = [[-14.1, 0.4], [-14.2, 2.4]].map(|spot| self.at(spot));
        cells.limb(&hook, &[1., 0.9], Paint::HornShade, Edge::None);
        cells.set(cell_of(self.at([-9.6, -1.2])), Paint::Line);
        // The feathers of its nape stick out.
        for feather in [[[4., -2.6], [7.6, -1.6]], [[4.6, 1.], [8.4, 3.]]] {
            let feather = feather.map(|spot| self.at(spot));
            cells.limb(&feather, &[1.2, 0.7], Paint::Cream, Edge::None);
        }
        self.draw_bone(cells, false);
        self.draw_eye(cells);
    }

    fn draw_skull(&self, cells: &mut Cells) {
        let skull = [
            [-7., -2.6],
            [-3.4, -4.4],
            [1., -5.4],
            [5., -4.],
            [6.8, -0.4],
            [5.6, 3.2],
            [1., 4.6],
            [-5., 3.6],
        ];
        cells.fill_round(&skull.map(|spot| self.at(spot)), |x, y| {
            let from = [(x - self.at[0]) / self.side, y - self.at[1]];
            if turned(from, -self.pose.look)[1] > 1.4 {
                Paint::CreamShade
            } else {
                Paint::Cream
            }
        });
        let mask = [
            [-10., -1.6],
            [-4.6, -3.2],
            [0.4, -3.9],
            [3.4, -3.],
            [3.2, -0.8],
            [0., 0.8],
            [-4., 1.],
            [-7.4, 1.8],
            [-10.2, 1.4],
        ];
        let mask = mask.map(|spot| self.at(spot));
        cells.fill_soft(&mask, Paint::Mask, Edge::None);
    }

    /// The beard hangs, whatever the head does.
    fn draw_beard(&self, cells: &mut Cells) {
        let side = self.side.signum();
        let chin = self.jaw([-7.4, 2.6]);
        let angle = (self.pose.look * 0.35 + self.pose.beard) * side;
        let [x, y] = turned([-0.25 * side, 1.], angle);
        let beard = [
            moved(chin, [0.4, -0.6]),
            moved(chin, [x * 2.4, y * 2.4]),
            moved(chin, [x * 4.2, y * 4.2]),
        ];
        cells.limb(&beard, &[2., 1.5, 0.8], Paint::Mask, Edge::None);
    }

    /// The eye is drawn by hand, and is never turned: it stays an eye.
    fn draw_eye(&self, cells: &mut Cells) {
        let (x, y) = cell_of(self.at([-0.4, -1.4]));
        for (row, letters) in (0..).zip(eye(self.pose)) {
            for (column, letter) in (0..).zip(letters.chars()) {
                let column = if self.side < 0. { 3 - column } else { column };
                if let Some(paint) = paint_of(letter) {
                    cells.set((x - 1 + column, y - 1 + row), paint);
                }
            }
        }
    }
}

/// The neck: thick, and it stretches for what goes down.
fn draw_neck(cells: &mut Cells, body: &Body<'_>, neck: Spot, nape: Spot) {
    let pose = body.pose;
    let bend = [
        lerp(neck[0], nape[0], 0.45) + pose.sway * body.side,
        lerp(neck[1], nape[1], 0.5) - pose.arch,
    ];
    let line = curve(moved(neck, [0.5, 1.]), bend, nape);
    let last = (line.len() - 1) as f64;
    let widths: Vec<f64> = (0..line.len())
        .map(|index| {
            let up = index as f64 / last;
            let swells = if pose.gulp >= 0. {
                3. * (-(1. - up - pose.gulp).powi(2) / 0.018).exp()
            } else {
                0.
            };
            lerp(11.4, 6.6, up.powf(0.8)) + swells
        })
        .collect();
    let [across, high] = [nape[0] - neck[0], nape[1] - neck[1]];
    let long = f64::hypot(across, high);
    let paint = |x: f64, y: f64| {
        let [x_from, y_from] = [x - neck[0], y - neck[1]];
        let up = (y_from * high + x_from * across) / (long * long);
        let up = up + f64::from((x.floor() as i32 * 7 + 70) % 3) * 0.07;
        let front = (x_from * high - y_from * across) / long;
        if !body.facing && front < -2.6 && up < 0.5 {
            Paint::SlateDark
        } else if up > 0.66 || (front <= 0. && up > 0.42) {
            Paint::Cream
        } else if front > 0. && up > 0.36 {
            Paint::Rust
        } else {
            Paint::RustLight
        }
    };
    cells.limb_with(&line, &widths, paint, Edge::None);
    if (0. ..=1.).contains(&pose.gulp) {
        let goes = between(nape, neck, pose.gulp);
        let fold = [moved(goes, [-1., 1.5]), moved(goes, [1.5, 2.])];
        cells.limb(&fold, &[1., 1.], Paint::RustShade, Edge::None);
    }
}

/// How large the grid of a drawing is, and where its origin is: the bird
/// fits with its wings open, wherever they are.
const GRID: (i32, i32) = (110, 100);
const ORIGIN: (i32, i32) = (66, 78);

pub(super) fn draw(pose: &Pose) -> Cells {
    let mut cells = Cells::new(GRID, ORIGIN);
    if pose.grounded {
        cells.ground = 0;
    }
    let body = Body::of(pose);
    if let Some(wing) = pose.wing {
        body.draw_open_wing(&mut cells, wing, false);
    }
    body.draw_tail(&mut cells);
    if !pose.tucked {
        body.draw_leg(&mut cells, true);
    }
    if body.facing {
        body.draw_front(&mut cells);
    } else {
        body.draw_trunk(&mut cells);
    }
    if pose.tucked {
        body.draw_tucked_feet(&mut cells);
    } else {
        body.draw_leg(&mut cells, false);
    }

    let at = [pose.head[0] * body.side + body.aside, pose.head[1]];
    let looks_here = pose.head_side.abs() < 0.45;
    let head = Head {
        pose,
        at,
        side: pose.head_side.abs().max(0.45).copysign(pose.head_side),
    };
    let nape = if looks_here {
        moved(at, [0.5, 3.])
    } else {
        head.at([2.8, 1.4])
    };
    let neck = if body.facing {
        [body.aside, -pose.hip - 12.]
    } else {
        body.breast([-5.8, -12.])
    };
    draw_neck(&mut cells, &body, neck, nape);
    if let Some(wing) = pose.wing {
        body.draw_open_wing(&mut cells, wing, true);
    } else if !body.facing {
        body.draw_folded_wing(&mut cells);
    }
    if looks_here {
        draw_face(&mut cells, at, pose);
    } else {
        head.draw(&mut cells);
    }
    cells
}
