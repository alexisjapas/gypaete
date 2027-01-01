//! Where a picture of the topics has each of them: a lane for each theme, a
//! column for how far down its needs go, and the links between them, which
//! never run through a card.
//!
//! The same topics always give the same picture. Lengths are in the unit of
//! whoever draws, from the top left corner.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use crate::roadmap::Roadmap;

/// How large a card is.
pub const CARD: (f32, f32) = (192., 84.);
/// What is between two columns: links change rows there.
pub const GUTTER: f32 = 36.;
/// What is under the cards of a row, where links pass that cannot go
/// straight.
pub const PASSAGE: f32 = 16.;
/// What a lane has above its cards when it has a name.
pub const LANE_HEAD: f32 = 32.;

/// Where the links are in a passage, from its top: apart enough to be told
/// from each other.
const TRACKS: [f32; 3] = [4., 8., 12.];

/// From the left of a column to that of the next one.
const COLUMN: f32 = CARD.0 + GUTTER;
const ROW: f32 = CARD.1 + PASSAGE;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub lanes: Vec<Lane>,
    pub cards: Vec<Card>,
    pub links: Vec<Link>,
}

/// The topics of a theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// `None` for those that have none.
    pub theme: Option<String>,
    pub top: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// Its place in [`Roadmap::topics`].
    pub topic: usize,
    pub left: f32,
    pub top: f32,
}

/// From the right edge of a topic to the left edge of one that needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub start: (f32, f32),
    pub strokes: Vec<Stroke>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroke {
    Line((f32, f32)),
    /// A curve that leaves and arrives level, and is between two columns.
    Bend((f32, f32)),
}

impl Stroke {
    #[must_use]
    pub fn end(self) -> (f32, f32) {
        match self {
            Self::Line(end) | Self::Bend(end) => end,
        }
    }

    /// The two points that pull the curve that starts at `from`.
    #[must_use]
    pub fn pulls(self, from: (f32, f32)) -> ((f32, f32), (f32, f32)) {
        let end = self.end();
        let middle = f32::midpoint(from.0, end.0);
        ((middle, from.1), (middle, end.1))
    }
}

/// A way to go from a card to another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

/// A row and a column.
type Cell = (usize, usize);

impl Layout {
    /// The picture of the topics in `shown`, where so many `columns` can be
    /// seen at once: those that have no link go on the next row there. One
    /// that has links is where they put it, however far that is.
    #[must_use]
    pub fn new(roadmap: &Roadmap, shown: &[usize], columns: usize) -> Self {
        let columns = columns.max(1);
        let mut shown = shown.to_vec();
        shown.sort_unstable();
        shown.dedup();
        shown.retain(|at| *at < roadmap.topics.len());
        let needs = needs_of(roadmap, &shown);
        let depth = depths(&shown, &needs);
        let linked: HashSet<usize> = needs
            .iter()
            .flat_map(|(to, needs)| needs.iter().chain((!needs.is_empty()).then_some(to)))
            .copied()
            .collect();

        // Those that have links first, for a chain to be on one row.
        let lanes = lanes_of(roadmap, &shown);
        let mut grids: Vec<Grid> = Vec::new();
        for (_, topics) in &lanes {
            let mut grid = Grid::default();
            let mut placed: Vec<usize> = topics
                .iter()
                .copied()
                .filter(|topic| linked.contains(topic))
                .collect();
            placed.sort_by_key(|topic| (depth[topic], *topic));
            for topic in placed {
                grid.place_near(topic, depth[&topic], &needs[&topic]);
            }
            grids.push(grid);
        }
        // The rows of all the lanes, one after the other, as links count
        // them.
        let mut spans: Vec<Range<usize>> = Vec::new();
        for grid in &grids {
            let first = spans.last().map_or(0, |span| span.end);
            spans.push(first..first + grid.rows);
        }
        let mut cells: HashMap<usize, Cell> = HashMap::new();
        for (grid, span) in grids.iter().zip(&spans) {
            for ((row, column), topic) in &grid.cells {
                cells.insert(*topic, (span.start + row, *column));
            }
        }
        let routes = routes(&needs, &cells);

        // The others where nothing is and no link passes.
        for ((grid, span), (_, topics)) in grids.iter_mut().zip(&spans).zip(&lanes) {
            for (row, column) in routes.iter().flat_map(Route::passes) {
                if span.contains(&row) {
                    grid.kept.insert((row - span.start, column));
                }
            }
            for topic in topics.iter().filter(|topic| !linked.contains(topic)) {
                grid.place_free(*topic, columns);
            }
        }
        draw(&lanes, &grids, &spans, &routes)
    }

    /// The card next to that of `topic`, or the first one when it has none
    /// here.
    #[must_use]
    pub fn next(&self, topic: Option<usize>, way: Way) -> Option<usize> {
        let from = topic.and_then(|topic| self.cards.iter().find(|card| card.topic == topic));
        let Some(from) = from else {
            return self.cards.first().map(|card| card.topic);
        };
        let ahead = |card: &&Card| match way {
            Way::Left => card.left < from.left,
            Way::Right => card.left > from.left,
            Way::Up => card.top < from.top,
            Way::Down => card.top > from.top,
        };
        // What is off the way counts more than what is far along it.
        let far = |card: &Card| {
            let across = (card.left - from.left).abs();
            let down = (card.top - from.top).abs();
            match way {
                Way::Left | Way::Right => across + 8. * down,
                Way::Up | Way::Down => down + 8. * across,
            }
        };
        let cards = self.cards.iter().filter(ahead);
        let nearest = cards.min_by(|a, b| far(a).total_cmp(&far(b)));
        nearest.map(|card| card.topic)
    }
}

/// What each topic that is shown needs among them, without what comes back
/// to where it started: a picture goes from left to right.
fn needs_of(roadmap: &Roadmap, shown: &[usize]) -> BTreeMap<usize, Vec<usize>> {
    let mut needs: BTreeMap<usize, Vec<usize>> = shown
        .iter()
        .map(|at| {
            let mut needs = roadmap.topics[*at].needs.clone();
            needs.retain(|need| need != at && shown.binary_search(need).is_ok());
            needs.dedup();
            (*at, needs)
        })
        .collect();
    let mut done: HashSet<usize> = HashSet::new();
    for start in shown {
        if done.contains(start) {
            continue;
        }
        let mut path = vec![(*start, 0)];
        while let Some((at, followed)) = path.last_mut() {
            let (at, nth) = (*at, *followed);
            let Some(need) = needs[&at].get(nth).copied() else {
                done.insert(at);
                path.pop();
                continue;
            };
            if path.iter().any(|(on, _)| *on == need) {
                if let Some(needs) = needs.get_mut(&at) {
                    needs.remove(nth);
                }
                continue;
            }
            if let Some((_, followed)) = path.last_mut() {
                *followed += 1;
            }
            if !done.contains(&need) {
                path.push((need, 0));
            }
        }
    }
    needs
}

/// How many topics come one after the other before each one, at most.
fn depths(shown: &[usize], needs: &BTreeMap<usize, Vec<usize>>) -> HashMap<usize, usize> {
    let mut depth: HashMap<usize, usize> = shown.iter().map(|at| (*at, 0)).collect();
    // Nothing comes back to itself here, so that this ends after as many
    // rounds as there are topics in the longest chain.
    loop {
        let mut moved = false;
        for (at, needs) in needs {
            let after = needs.iter().map(|need| depth[need] + 1).max().unwrap_or(0);
            if depth[at] < after {
                depth.insert(*at, after);
                moved = true;
            }
        }
        if !moved {
            return depth;
        }
    }
}

/// The topics by theme, in the order of the alphabet, those without a theme
/// last. Capitals do not make another theme.
fn lanes_of(roadmap: &Roadmap, shown: &[usize]) -> Vec<(Option<String>, Vec<usize>)> {
    let mut lanes: BTreeMap<(bool, String), (Option<String>, Vec<usize>)> = BTreeMap::new();
    for at in shown {
        let theme = roadmap.topics[*at].topic.theme();
        let key = (theme.is_none(), theme.unwrap_or_default().to_lowercase());
        let lane = lanes
            .entry(key)
            .or_insert_with(|| (theme.map(str::to_owned), Vec::new()));
        lane.1.push(*at);
    }
    lanes.into_values().collect()
}

/// Where the topics of one lane are.
#[derive(Default)]
struct Grid {
    rows: usize,
    cells: BTreeMap<Cell, usize>,
    /// The cells that links pass through.
    kept: HashSet<Cell>,
}

impl Grid {
    /// Puts a topic on the row of the first of its needs that is here, when
    /// nothing is between them, or on the closest row where there is room.
    fn place_near(&mut self, topic: usize, column: usize, needs: &[usize]) {
        let near = needs
            .iter()
            .find_map(|need| self.cells.iter().find(|(_, topic)| *topic == need))
            .map(|(cell, _)| *cell);
        let free = |row: usize, after: usize| {
            (after..=column).all(|column| !self.cells.contains_key(&(row, column)))
        };
        let row = match near {
            Some((row, from)) if free(row, from + 1) => row,
            _ => {
                let near = near.map_or(0, |(row, _)| row);
                let mut rows: Vec<usize> =
                    (0..=self.rows).filter(|row| free(*row, column)).collect();
                rows.sort_by_key(|row| row.abs_diff(near));
                rows.first().copied().unwrap_or(self.rows)
            }
        };
        self.put(topic, (row, column));
    }

    /// Puts a topic that has no link in the first cell where nothing is.
    fn place_free(&mut self, topic: usize, columns: usize) {
        let mut cells =
            (0..=self.rows).flat_map(|row| (0..columns).map(move |column| (row, column)));
        let free = cells
            .find(|cell| !self.cells.contains_key(cell) && !self.kept.contains(cell))
            // The row after the last one is all free.
            .unwrap_or((self.rows, 0));
        self.put(topic, free);
    }

    fn put(&mut self, topic: usize, cell: Cell) {
        self.rows = self.rows.max(cell.0 + 1);
        self.cells.insert(cell, topic);
    }
}

/// How a link goes from one card to another.
#[derive(Clone, Copy, Debug)]
struct Route {
    from: usize,
    to: usize,
    /// The row and column of each.
    start: Cell,
    end: Cell,
    by: By,
}

#[derive(Clone, Copy, Debug)]
enum By {
    /// They are in columns next to each other.
    Bend,
    /// Through the cells of this row, where nothing is.
    Row(usize),
    /// Under the cards of this row, on this track.
    Passage(usize, usize),
}

impl Route {
    /// The cells it goes through.
    fn passes(&self) -> impl Iterator<Item = Cell> + use<> {
        let row = match self.by {
            By::Row(row) => Some(row),
            By::Bend | By::Passage(..) => None,
        };
        let columns = self.start.1 + 1..self.end.1;
        row.into_iter()
            .flat_map(move |row| columns.clone().map(move |column| (row, column)))
    }
}

fn routes(needs: &BTreeMap<usize, Vec<usize>>, cells: &HashMap<usize, Cell>) -> Vec<Route> {
    let taken: HashSet<Cell> = cells.values().copied().collect();
    // What already passes somewhere, by where it comes from: links from one
    // card can go together, others would be taken for one.
    let mut passing: HashMap<Cell, usize> = HashMap::new();
    let mut tracks: HashMap<(usize, usize, usize), usize> = HashMap::new();
    let mut links: Vec<(usize, usize)> = needs
        .iter()
        .flat_map(|(to, needs)| needs.iter().map(move |from| (*from, *to)))
        .collect();
    // The short ones choose first: they have the fewest ways to go.
    links.sort_by_key(|(from, to)| (cells[to].1 - cells[from].1, *from, *to));
    links
        .into_iter()
        .map(|(from, to)| {
            let (start, end) = (cells[&from], cells[&to]);
            let between = start.1 + 1..end.1;
            let is_free = |row: usize| {
                between.clone().all(|column| {
                    let cell = (row, column);
                    !taken.contains(&cell)
                        && passing.get(&cell).is_none_or(|passes| *passes == from)
                })
            };
            let by = if between.is_empty() {
                By::Bend
            } else if let Some(row) = [start.0, end.0].into_iter().find(|row| is_free(*row)) {
                passing.extend(between.clone().map(|column| ((row, column), from)));
                By::Row(row)
            } else {
                // The passages between the two rows, that next to the start
                // first; the one under them when they are the same.
                let mut rows: Vec<usize> = if start.0 < end.0 {
                    (start.0..end.0).collect()
                } else {
                    (end.0..start.0).rev().collect()
                };
                if rows.is_empty() {
                    rows.push(start.0);
                }
                let ways = rows
                    .iter()
                    .flat_map(|row| (0..TRACKS.len()).map(move |track| (*row, track)));
                let is_free = |(row, track): &(usize, usize)| {
                    between.clone().all(|column| {
                        let taken = tracks.get(&(*row, *track, column));
                        taken.is_none_or(|passes| *passes == from)
                    })
                };
                let (row, track) = ways.clone().find(is_free).unwrap_or((rows[0], 0));
                tracks.extend(between.map(|column| ((row, track, column), from)));
                By::Passage(row, track)
            };
            Route {
                from,
                to,
                start,
                end,
                by,
            }
        })
        .collect()
}

/// Turns rows and columns into lengths.
fn draw(
    lanes: &[(Option<String>, Vec<usize>)],
    grids: &[Grid],
    spans: &[Range<usize>],
    routes: &[Route],
) -> Layout {
    let mut layout = Layout::default();
    // Without a theme anywhere, there is nothing to name.
    let named = lanes.iter().any(|(theme, _)| theme.is_some());
    let mut tops: HashMap<usize, f32> = HashMap::new();
    let mut columns = 0;
    for (((theme, _), grid), span) in lanes.iter().zip(grids).zip(spans) {
        let head = if named { LANE_HEAD } else { 0. };
        let height = head + grid.rows as f32 * ROW;
        for ((row, column), topic) in &grid.cells {
            columns = columns.max(column + 1);
            layout.cards.push(Card {
                topic: *topic,
                left: *column as f32 * COLUMN,
                top: layout.height + head + *row as f32 * ROW,
            });
        }
        for (nth, row) in span.clone().enumerate() {
            tops.insert(row, layout.height + head + nth as f32 * ROW);
        }
        layout.lanes.push(Lane {
            theme: theme.clone(),
            top: layout.height,
            height,
        });
        layout.height += height;
    }
    layout.width = (columns as f32 * COLUMN - GUTTER).max(0.);
    let middle = |row: usize| tops[&row] + CARD.1 / 2.;
    layout.links = routes
        .iter()
        .map(|route| {
            let left = |column: usize| column as f32 * COLUMN;
            let start = (left(route.start.1) + CARD.0, middle(route.start.0));
            let end = (left(route.end.1), middle(route.end.0));
            let level = match route.by {
                By::Bend => None,
                By::Row(row) => Some(middle(row)),
                By::Passage(row, track) => Some(tops[&row] + CARD.1 + TRACKS[track]),
            };
            let strokes = match level {
                None => vec![Stroke::Bend(end)],
                Some(level) => vec![
                    Stroke::Bend((start.0 + GUTTER, level)),
                    Stroke::Line((end.0 - GUTTER, level)),
                    Stroke::Bend(end),
                ],
            };
            Link {
                from: route.from,
                to: route.to,
                start,
                strokes,
            }
        })
        .collect();
    layout
}

#[cfg(test)]
mod tests;
