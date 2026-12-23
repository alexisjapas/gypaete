//! Marble, computed rather than photographed.
//!
//! A [`Slab`] is a stone that goes on in every direction: it has a color at
//! any point, which depends on that point and on the seed of the slab and
//! on nothing else. A surface is a window on it. When the surface grows,
//! more of the stone shows, and what showed stays as it was: nothing is
//! stretched, and nothing moves. Two seeds are two stones.
//!
//! Its figures are the lines along which a slow noise has its middle value,
//! read where another noise has moved the point: they wander, fade and
//! close as the veins of a stone that flowed do. There are wide veins, thin
//! ones and gold, each only in some places.
//!
//! It is drawn in square [`tile`]s, so that a surface that grows only costs
//! what is new. Tiles that touch fit together, since both are cut from the
//! same stone.
//!
//! There is nothing of a UI toolkit here: a tile is pixels.

use gypaete_term::Rgb;

/// How large the figures of the stone are, in pixels of the window.
const FIGURE: f32 = 260.;

/// How far apart the points are at which the noises are computed, in pixels
/// of the window. The sharpest veins are a few pixels wide.
const GRID: f32 = 2.;

/// How many slabs one is chosen from, and how far apart the places are at
/// which each is looked at, in pixels of the window.
const DRAWS: u32 = 12;
const LOOK: f32 = 14.;

/// How much of a surface its veins and its gold should be, and how far from
/// that a slab can be to be chosen at once.
const VEIN: f32 = 0.073;
const GOLD: f32 = 0.022;
const NEAR: f32 = 0.5;

/// What a slab is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stone {
    /// Where the stone is clear.
    pub clear: Rgb,
    /// Where it is cloudy.
    pub cloudy: Rgb,
    /// Its veins, and how much of that color the strongest have.
    pub vein: Rgb,
    pub vein_strength: f32,
    /// The metal, and the same.
    pub gold: Rgb,
    pub gold_strength: f32,
}

impl Stone {
    /// Off-white marble, with grey veins that lean toward purple.
    pub const MARBLE: Self = Self {
        clear: Rgb::from_hex(0xfaf7f4),
        cloudy: Rgb::from_hex(0xe8e1dd),
        vein: Rgb::from_hex(0x968488),
        vein_strength: 0.55,
        gold: Rgb::from_hex(0xba944e),
        gold_strength: 0.5,
    };

    /// Porphyry: the dark purple stone of the emperors.
    pub const PORPHYRY: Self = Self {
        clear: Rgb::from_hex(0x21141b),
        cloudy: Rgb::from_hex(0x180e14),
        vein: Rgb::from_hex(0x7a4a5e),
        vein_strength: 0.5,
        gold: Rgb::from_hex(0xc49a52),
        gold_strength: 0.42,
    };
}

/// A stone without edges. The same seed is the same stone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slab {
    seed: u32,
}

/// The noises at a point: how cloudy it is, how far it is from a wide vein,
/// a thin one and gold, on one side or the other, and how much there is of
/// the veins and of the gold around. All of them change slowly from point
/// to point, unlike the color they lead to: they are computed on a grid and
/// read between the lines, which costs far less than each pixel.
#[derive(Clone, Copy, Debug)]
struct Figures([f32; 6]);

impl Figures {
    /// Between the four corners of a square of the grid: those above from
    /// the left, then those below.
    fn between(corners: &[Self; 4], right: f32, down: f32) -> Self {
        Self(std::array::from_fn(|index| {
            let [a, b, c, d] = corners.map(|corner| corner.0[index]);
            let (above, below) = (a + (b - a) * right, c + (d - c) * right);
            above + (below - above) * down
        }))
    }

    /// How much there is of a vein and of gold, each a part of 1.
    fn inlay(self) -> (f32, f32) {
        let Self([_, wide, thin, gold, veined, gilded]) = self;
        let line = |distance: f32, sharpness: f32| (-distance.abs() * sharpness).exp();
        // A wide vein is a line in a smoke of the same color.
        let veins = line(wide, 34.) * 0.95 + line(wide, 7.) * 0.28 + line(thin, 46.) * 0.42;
        (
            (veins * part(veined, 0.36, 3.2)).min(1.),
            line(gold, 60.) * part(gilded, 0.44, 4.),
        )
    }
}

/// How far a value is past `from`, as a part of 1.
fn part(value: f32, from: f32, slope: f32) -> f32 {
    ((value - from) * slope).clamp(0., 1.)
}

impl Slab {
    pub const fn new(seed: u32) -> Self {
        Self { seed }
    }

    /// A slab with the right measure of veins and gold in its first `width`
    /// by `height` pixels from the top left, where some have next to none
    /// and others are covered with them: of a few, the first that is near
    /// it, or the nearest. The same seed is the same choice.
    pub fn with_veins(seed: u32, width: f32, height: f32) -> Self {
        let mut best = (Self::new(seed), f32::MAX);
        for draw in 0..DRAWS {
            // Far from the seeds next to this one, and their own draws.
            let slab = Self::new(seed.wrapping_add(draw.wrapping_mul(0x9e37_79b9)));
            let (vein, gold) = slab.drawn(width, height);
            // Twice as much is as far as half as much.
            let off = |part: f32, right: f32| (part.max(0.001) / right).ln().abs();
            let distance = off(vein, VEIN) + off(gold, GOLD);
            if distance < best.1 {
                best = (slab, distance);
            }
            if distance < NEAR {
                break;
            }
        }
        best.0
    }

    /// How much of a surface its veins and its gold are, looked at in
    /// places.
    fn drawn(self, width: f32, height: f32) -> (f32, f32) {
        let (columns, rows) = ((width / LOOK) as u32, (height / LOOK) as u32);
        let (mut vein, mut gold) = (0., 0.);
        for row in 0..rows {
            for column in 0..columns {
                let figures = self.figures(column as f32 * LOOK, row as f32 * LOOK);
                let inlay = figures.inlay();
                vein += inlay.0;
                gold += inlay.1;
            }
        }
        let places = (columns * rows).max(1) as f32;
        (vein / places, gold / places)
    }

    /// The color of the stone at a point, in pixels of the window.
    pub fn color(self, stone: &Stone, x: f32, y: f32) -> Rgb {
        let (column, row) = ((x / GRID).floor(), (y / GRID).floor());
        let corner =
            |right: f32, down: f32| self.figures((column + right) * GRID, (row + down) * GRID);
        let corners = [
            corner(0., 0.),
            corner(1., 0.),
            corner(0., 1.),
            corner(1., 1.),
        ];
        let figures = Figures::between(&corners, x / GRID - column, y / GRID - row);
        self.paint(stone, figures, x, y)
    }

    fn figures(self, x: f32, y: f32) -> Figures {
        let (x, y) = (x / FIGURE, y / FIGURE);
        // Where the point was before the stone flowed.
        let flow_x = self.cloud(x + 3., y + 8., 5) - 0.5;
        let flow_y = self.cloud(x + 40., y + 21., 5) - 0.5;
        let across = x * 0.75 + y * 0.55 + flow_x * 2.1;
        let along = y * 0.9 - x * 0.5 + flow_y * 2.1;
        let vein = |x: f32, y: f32| (self.cloud(x, y, 4) - 0.5) * 2.;
        Figures([
            self.cloud(across * 0.8 + 5., along * 0.8, 4),
            vein(across * 0.7 + 60., along * 0.45 + 12.),
            vein(across * 1.7 + 90., along * 1.1 + 33.),
            vein(across * 0.6 + 130., along * 0.4 + 71.),
            self.cloud(x * 0.8 + 200., y * 0.8, 3),
            self.cloud(x * 0.7 + 90., y * 0.7 + 50., 3),
        ])
    }

    /// The color at a point whose figures are known.
    fn paint(self, stone: &Stone, figures: Figures, x: f32, y: f32) -> Rgb {
        let (vein, gold) = figures.inlay();
        let color = stone
            .clear
            .mix(stone.cloudy, part(figures.0[0], 0.3, 2.2))
            // Gold takes the place of a vein it crosses.
            .mix(stone.vein, vein * (1. - gold) * stone.vein_strength)
            .mix(stone.gold, gold * stone.gold_strength);

        // A grain of a step or so of color, without which the slow changes
        // show as bands.
        let grain = (self.at(x.floor() as i32, y.floor() as i32) - 0.5) * 2.4;
        let grained = |channel: u8| (f32::from(channel) + grain).round() as u8;
        Rgb::new(grained(color.r), grained(color.g), grained(color.b))
    }

    /// Noise of several sizes at once, between 0 and 1: each octave is half
    /// as large and half as strong as the one before, and turned, so that
    /// the grid they are made on does not show.
    fn cloud(self, mut x: f32, mut y: f32, octaves: u32) -> f32 {
        let (mut sum, mut total, mut strength) = (0., 0., 0.5);
        for _ in 0..octaves {
            sum += strength * self.noise(x, y);
            total += strength;
            strength *= 0.5;
            (x, y) = (x * 1.6 + y * 1.2 + 17.3, x * -1.2 + y * 1.6 + 9.1);
        }
        sum / total
    }

    /// A value between 0 and 1 that changes smoothly from place to place.
    fn noise(self, x: f32, y: f32) -> f32 {
        let (left, top) = (x.floor(), y.floor());
        let smooth = |t: f32| t * t * t * (t * (t * 6. - 15.) + 10.);
        let (u, v) = (smooth(x - left), smooth(y - top));
        let (left, top) = (left as i32, top as i32);
        let row = |line: i32| {
            let (from, to) = (self.at(left, line), self.at(left.wrapping_add(1), line));
            from + (to - from) * u
        };
        let (above, below) = (row(top), row(top.wrapping_add(1)));
        above + (below - above) * v
    }

    /// The value at a corner of the grid: anything, and always the same.
    fn at(self, x: i32, y: i32) -> f32 {
        let mut hash = (x as u32).wrapping_mul(0x9e37_79b1)
            ^ (y as u32).wrapping_mul(0x85eb_ca77)
            ^ self.seed.wrapping_mul(0xc2b2_ae3d);
        hash = (hash ^ (hash >> 15)).wrapping_mul(0x2c1b_3c6d);
        hash = (hash ^ (hash >> 12)).wrapping_mul(0x297a_2d39);
        hash ^= hash >> 15;
        (hash >> 8) as f32 / (1 << 24) as f32
    }
}

/// A square cut from a slab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// Which square: the one at the origin of the slab is `(0, 0)`, and
    /// they go on to the right and down.
    pub column: i32,
    pub row: i32,
    /// How many pixels of the display a side has.
    pub side: u32,
    /// How many more are drawn all around, which belong to the squares next
    /// to it: a display that shows the square between two of its own pixels
    /// then finds stone past the edge.
    pub margin: u32,
    /// How many pixels of the display a pixel of the window is.
    pub scale: f32,
}

/// Draws a square of a slab: four bytes a pixel, which are its blue, green,
/// red and alpha, row after row from the top.
pub fn tile(slab: Slab, stone: &Stone, cut: Cut) -> Vec<u8> {
    let drawn = cut.side + 2 * cut.margin;
    let place = |square: i32, pixel: u32| {
        let first = i64::from(square) * i64::from(cut.side) - i64::from(cut.margin);
        ((first + i64::from(pixel)) as f32 + 0.5) / cut.scale
    };
    // The lines of the grid are those of the slab, not of the square: two
    // squares that touch read between the same ones.
    let first_line = |square: i32| (place(square, 0) / GRID).floor();
    let (left, top) = (first_line(cut.column), first_line(cut.row));
    let lines = |square: i32, first: f32| (place(square, drawn - 1) / GRID - first) as usize + 2;
    let (columns, rows) = (lines(cut.column, left), lines(cut.row, top));
    let grid: Vec<Figures> = (0..rows)
        .flat_map(|row| (0..columns).map(move |column| (column, row)))
        .map(|(column, row)| slab.figures((left + column as f32) * GRID, (top + row as f32) * GRID))
        .collect();

    let mut pixels = Vec::with_capacity((drawn * drawn * 4) as usize);
    for line in 0..drawn {
        let y = place(cut.row, line);
        let down = y / GRID - top;
        let row = down as usize * columns;
        for pixel in 0..drawn {
            let x = place(cut.column, pixel);
            let right = x / GRID - left;
            let first = row + right as usize;
            let corners = [
                grid[first],
                grid[first + 1],
                grid[first + columns],
                grid[first + columns + 1],
            ];
            let figures = Figures::between(&corners, right.fract(), down.fract());
            let color = slab.paint(stone, figures, x, y);
            pixels.extend([color.b, color.g, color.r, 255]);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUT: Cut = Cut {
        column: 0,
        row: 0,
        side: 64,
        margin: 0,
        scale: 1.,
    };

    fn pixel(tile: &[u8], width: u32, x: u32, y: u32) -> &[u8] {
        let first = ((y * width + x) * 4) as usize;
        &tile[first..first + 4]
    }

    #[test]
    fn a_seed_is_a_stone() {
        let draw = |seed| tile(Slab::new(seed), &Stone::MARBLE, CUT);
        assert_eq!(draw(7), draw(7));
        assert_ne!(draw(7), draw(8));
        assert_eq!(draw(7).len(), 64 * 64 * 4);
    }

    #[test]
    fn a_slab_is_chosen_for_its_veins() {
        for seed in 0..40 {
            let slab = Slab::with_veins(seed, 292., 640.);
            assert_eq!(slab, Slab::with_veins(seed, 292., 640.));
            let (vein, gold) = slab.drawn(292., 640.);
            assert!((0.03..0.15).contains(&vein), "seed {seed}: {vein} of veins");
            assert!((0.008..0.05).contains(&gold), "seed {seed}: {gold} of gold");
        }
        assert_ne!(
            Slab::with_veins(1, 292., 640.),
            Slab::with_veins(2, 292., 640.)
        );
    }

    #[test]
    fn squares_that_touch_are_cut_from_the_same_stone() {
        // The margin of one is the edge of the next, in both directions.
        let draw = |column, row| {
            let cut = Cut {
                column,
                row,
                margin: 1,
                scale: 1.25,
                ..CUT
            };
            tile(Slab::new(3), &Stone::PORPHYRY, cut)
        };
        let (here, right, below) = (draw(2, 1), draw(3, 1), draw(2, 2));
        for along in 0..66 {
            assert_eq!(pixel(&here, 66, 65, along), pixel(&right, 66, 1, along));
            assert_eq!(pixel(&here, 66, along, 65), pixel(&below, 66, along, 1));
        }
    }

    #[test]
    fn a_finer_display_shows_the_same_stone() {
        let slab = Slab::new(11);
        let fine = Cut {
            side: 128,
            scale: 2.,
            ..CUT
        };
        let (coarse, fine) = (
            tile(slab, &Stone::MARBLE, CUT),
            tile(slab, &Stone::MARBLE, fine),
        );
        for (x, y) in [(5, 5), (40, 12), (20, 60)] {
            let (one, other) = (pixel(&coarse, 64, x, y), pixel(&fine, 128, 2 * x, 2 * y));
            for (one, other) in one.iter().zip(other) {
                assert!(one.abs_diff(*other) < 12, "{one} and {other}");
            }
        }
    }

    /// The relative luminance of a color, as WCAG defines it.
    fn luminance(color: Rgb) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    #[test]
    fn no_vein_hides_what_is_written_on_it() {
        // The faintest text there is on each stone.
        let on_marble = luminance(Rgb::from_hex(0x4a3841));
        let on_porphyry = luminance(Rgb::from_hex(0xd9cbd0));
        for seed in 0..24 {
            for step in 0..4_000_u32 {
                // Points all over a surface as large as a display.
                let x = (step * 37 % 2_560) as f32;
                let y = (step * 101 % 1_440) as f32;
                let at = |stone| luminance(Slab::new(seed).color(stone, x, y)) + 0.05;
                let light = at(&Stone::MARBLE) / (on_marble + 0.05);
                assert!(light >= 4.5, "marble, seed {seed} at {x}, {y}: {light}");
                let dark = (on_porphyry + 0.05) / at(&Stone::PORPHYRY);
                assert!(dark >= 4.5, "porphyry, seed {seed} at {x}, {y}: {dark}");
            }
        }
    }
}
