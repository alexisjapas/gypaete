//! What the feast is drawn with: a grid of cells, and shapes that are
//! turned into cells.
//!
//! A cell is a pixel of the window. Points are given in cells from an
//! origin of the grid, `x` to the right and `y` down.

/// A point, or a move from one to another.
pub(super) type Spot = [f64; 2];

/// The colors of the drawing, by what they are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paint {
    /// The head and the front of the breast.
    Cream,
    CreamShade,
    /// The rust of the neck.
    Rust,
    RustShade,
    RustLight,
    /// The pale rust of the breast and of the legs.
    Breast,
    BreastShade,
    /// The back, the wings and the tail.
    Slate,
    SlateDark,
    SlateLight,
    /// The mask, the beard and the pupil.
    Mask,
    /// The beak and the feet.
    Horn,
    HornShade,
    /// The ring of the eye, and what it is when something catches it.
    Ring,
    RingShade,
    RingKeen,
    Iris,
    Bone,
    BoneShade,
    /// The inside of the beak.
    Mouth,
    /// The lines inside of the drawing.
    Line,
    /// The line around it.
    Outline,
    /// What is raised where a line lands.
    Dust,
    /// The pieces of the line itself, before they are bones.
    Piece,
}

/// The nearest whole number, the one above when there are two.
pub(super) fn whole(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

/// The cell a point is in.
pub(super) fn cell_of([x, y]: Spot) -> (i32, i32) {
    (x.floor() as i32, y.floor() as i32)
}

pub(super) fn lerp(from: f64, to: f64, part: f64) -> f64 {
    from + (to - from) * part
}

pub(super) fn between(from: Spot, to: Spot, part: f64) -> Spot {
    [lerp(from[0], to[0], part), lerp(from[1], to[1], part)]
}

pub(super) fn moved([x, y]: Spot, [dx, dy]: Spot) -> Spot {
    [x + dx, y + dy]
}

/// A point turned by an angle around the origin.
pub(super) fn turned([x, y]: Spot, angle: f64) -> Spot {
    let (sin, cos) = angle.sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

/// A point turned by an angle around another one.
pub(super) fn turned_around([x, y]: Spot, angle: f64, around: Spot) -> Spot {
    moved(turned([x - around[0], y - around[1]], angle), around)
}

/// A curve from one point to another that is drawn towards `by`.
pub(super) fn curve(from: Spot, by: Spot, to: Spot) -> Vec<Spot> {
    const PARTS: u32 = 10;
    (0..=PARTS)
        .map(|part| {
            let part = f64::from(part) / f64::from(PARTS);
            between(between(from, by, part), between(by, to, part), part)
        })
        .collect()
}

/// A shape whose corners are cut, twice for each time.
fn rounded(points: &[Spot], times: usize) -> Vec<Spot> {
    let mut points = points.to_vec();
    for _ in 0..times {
        let next = points.iter().cycle().skip(1);
        points = points
            .iter()
            .zip(next)
            .flat_map(|(from, to)| [between(*from, *to, 0.25), between(*from, *to, 0.75)])
            .collect();
    }
    points
}

/// The cells whose middle is in a shape.
fn inside(points: &[Spot]) -> Vec<(i32, i32)> {
    let ends = |axis: usize| {
        let values = points.iter().map(|point| point[axis]);
        let least = values.clone().fold(f64::INFINITY, f64::min);
        let most = values.fold(f64::NEG_INFINITY, f64::max);
        least.floor() as i32..=most.floor() as i32
    };
    let mut cells = Vec::new();
    for row in ends(1) {
        for column in ends(0) {
            let (x, y) = (f64::from(column) + 0.5, f64::from(row) + 0.5);
            let before = points.iter().cycle().skip(points.len() - 1);
            let crossed = points.iter().zip(before).filter(|([ax, ay], [bx, by])| {
                (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
            });
            if crossed.count() % 2 == 1 {
                cells.push((column, row));
            }
        }
    }
    cells
}

/// The cells of a line that gets thinner or thicker on its way: `widths` is
/// how wide it is at each of its points.
fn along(points: &[Spot], widths: &[f64]) -> Vec<(i32, i32)> {
    let mut cells = Vec::new();
    for (ends, widths) in points.windows(2).zip(widths.windows(2)) {
        let long = f64::hypot(ends[1][0] - ends[0][0], ends[1][1] - ends[0][1]);
        let steps = (long * 2.).ceil() as i32 + 1;
        for step in 0..=steps {
            let part = f64::from(step) / f64::from(steps);
            let [x, y] = between(ends[0], ends[1], part);
            let radius = lerp(widths[0], widths[1], part) / 2.;
            let reach = |at: f64| (at - radius).floor() as i32..=(at + radius).floor() as i32;
            for row in reach(y) {
                for column in reach(x) {
                    let far = f64::hypot(f64::from(column) + 0.5 - x, f64::from(row) + 0.5 - y);
                    if far <= radius.max(0.6) {
                        cells.push((column, row));
                    }
                }
            }
        }
    }
    cells.sort_unstable();
    cells.dedup();
    cells
}

/// Whether what is painted has a line around it, on what is under it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    None,
    Drawn,
}

pub(super) struct Cells {
    wide: i32,
    high: i32,
    /// Where the origin is in the grid.
    origin: (i32, i32),
    /// Nothing is drawn from this row on: what stands is not in the ground.
    pub(super) ground: i32,
    of: Vec<Option<Paint>>,
}

impl Cells {
    pub(super) fn new((wide, high): (i32, i32), origin: (i32, i32)) -> Self {
        Self {
            wide,
            high,
            origin,
            ground: i32::MAX,
            of: vec![None; (wide * high) as usize],
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (column, row) = (x + self.origin.0, y + self.origin.1);
        let is_in = (0..self.wide).contains(&column) && (0..self.high).contains(&row);
        is_in.then_some((row * self.wide + column) as usize)
    }

    pub(super) fn at(&self, x: i32, y: i32) -> Option<Paint> {
        self.index(x, y).and_then(|index| self.of[index])
    }

    pub(super) fn set(&mut self, (x, y): (i32, i32), paint: Paint) {
        if y < self.ground
            && let Some(index) = self.index(x, y)
        {
            self.of[index] = Some(paint);
        }
    }

    /// Paints cells, each as its middle says.
    pub(super) fn put(
        &mut self,
        cells: &[(i32, i32)],
        paint: impl Fn(f64, f64) -> Paint,
        edge: Edge,
    ) {
        if edge == Edge::Drawn {
            // Those that are in the middle are painted after.
            for (x, y) in cells {
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if self.at(x + dx, y + dy).is_some() {
                        self.set((x + dx, y + dy), Paint::Line);
                    }
                }
            }
        }
        for (x, y) in cells {
            let paint = paint(f64::from(*x) + 0.5, f64::from(*y) + 0.5);
            self.set((*x, *y), paint);
        }
    }

    /// Fills a shape as it is given.
    pub(super) fn fill(&mut self, points: &[Spot], paint: Paint, edge: Edge) {
        self.put(&inside(points), |_, _| paint, edge);
    }

    /// Fills a shape whose corners are a little round.
    pub(super) fn fill_soft(&mut self, points: &[Spot], paint: Paint, edge: Edge) {
        self.put(&inside(&rounded(points, 1)), |_, _| paint, edge);
    }

    /// Fills a round shape, each cell as its middle says.
    pub(super) fn fill_round(&mut self, points: &[Spot], paint: impl Fn(f64, f64) -> Paint) {
        self.put(&inside(&rounded(points, 2)), paint, Edge::None);
    }

    /// Draws a line that gets thinner or thicker on its way.
    pub(super) fn limb(&mut self, points: &[Spot], widths: &[f64], paint: Paint, edge: Edge) {
        self.put(&along(points, widths), |_, _| paint, edge);
    }

    /// The same, each cell painted as its middle says.
    pub(super) fn limb_with(
        &mut self,
        points: &[Spot],
        widths: &[f64],
        paint: impl Fn(f64, f64) -> Paint,
        edge: Edge,
    ) {
        self.put(&along(points, widths), paint, edge);
    }

    /// What is seen, row by row, with a line around it: where each run of
    /// one color starts, how long it is, and the color. `mirrored` is as
    /// seen from the other side.
    pub(super) fn runs(&self, mirrored: bool) -> Vec<(i32, i32, i32, Paint)> {
        let seen = |x: i32, y: i32| {
            self.at(x, y).or_else(|| {
                [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dy)| self.at(x + dx, y + dy).is_some())
                    .then_some(Paint::Outline)
            })
        };
        let mut runs: Vec<(i32, i32, i32, Paint)> = Vec::new();
        let (left, top) = (-self.origin.0, -self.origin.1);
        for y in top..top + self.high {
            for column in 0..self.wide {
                let x = if mirrored {
                    left + self.wide - 1 - column
                } else {
                    left + column
                };
                let Some(paint) = seen(x, y) else {
                    continue;
                };
                let x = if mirrored { -x - 1 } else { x };
                match runs.last_mut() {
                    Some((start, row, long, same))
                        if *row == y && *start + *long == x && *same == paint =>
                    {
                        *long += 1;
                    }
                    _ => runs.push((x, y, 1, paint)),
                }
            }
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: [Spot; 4] = [[0., 0.], [3., 0.], [3., 3.], [0., 3.]];

    #[test]
    fn a_shape_is_the_cells_whose_middle_is_in_it() {
        assert_eq!(inside(&SQUARE).len(), 9);
        let half = SQUARE.map(|[x, y]| [x + 0.6, y]);
        assert!(!inside(&half).contains(&(0, 0)) && inside(&half).contains(&(3, 0)));
    }

    #[test]
    fn a_drawing_has_a_line_around_it_and_is_seen_from_both_sides() {
        let mut cells = Cells::new((12, 12), (4, 4));
        cells.fill(&SQUARE, Paint::Bone, Edge::None);
        cells.set((0, 1), Paint::Iris);
        let row = |mirrored| {
            let mut runs = cells.runs(mirrored);
            runs.retain(|(_, y, _, _)| *y == 1);
            runs
        };
        assert_eq!(
            row(false),
            [
                (-1, 1, 1, Paint::Outline),
                (0, 1, 1, Paint::Iris),
                (1, 1, 2, Paint::Bone),
                (3, 1, 1, Paint::Outline),
            ]
        );
        assert_eq!(
            row(true),
            [
                (-4, 1, 1, Paint::Outline),
                (-3, 1, 2, Paint::Bone),
                (-1, 1, 1, Paint::Iris),
                (0, 1, 1, Paint::Outline),
            ]
        );
    }

    #[test]
    fn nothing_is_drawn_in_the_ground_nor_out_of_the_grid() {
        let mut cells = Cells::new((8, 8), (4, 4));
        cells.ground = 1;
        cells.fill(
            &SQUARE.map(|[x, y]| [x * 9. - 9., y * 9. - 9.]),
            Paint::Bone,
            Edge::Drawn,
        );
        assert_eq!(cells.at(0, 0), Some(Paint::Bone));
        assert_eq!(cells.at(0, 1), None);
        assert_eq!(cells.at(40, 0), None);
    }
}
