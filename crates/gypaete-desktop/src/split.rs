//! How the terminals of a page share its room, when it holds several:
//! beside each other, above each other, or both.
//!
//! A tab is brought there by dragging it onto a terminal: it goes on the
//! side of the edge it is nearest to. What is between two terminals is
//! dragged to give one more room. This is where each is and how much room
//! it has, with nothing of the window in it but its units.

use gpui::{Bounds, Pixels, Point};
use gypaete_client::SessionId;

/// Which way the parts of a split follow each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    /// From left to right.
    Across,
    /// From top to bottom.
    Down,
}

/// The side of a terminal a tab is dropped on, or a direction to go in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zone {
    Left,
    Right,
    Above,
    Below,
}

impl Zone {
    /// The side of a terminal whose edge a point of the window is nearest
    /// to, in proportion to its size: a terminal has no middle.
    pub(crate) fn at(terminal: Bounds<Pixels>, point: Point<Pixels>) -> Self {
        let x = (point.x - terminal.origin.x) / terminal.size.width;
        let y = (point.y - terminal.origin.y) / terminal.size.height;
        let edges = [
            (x, Self::Left),
            (1. - x, Self::Right),
            (y, Self::Above),
            (1. - y, Self::Below),
        ];
        edges
            .into_iter()
            .min_by(|(one, _), (other, _)| one.total_cmp(other))
            .map_or(Self::Right, |(_, zone)| zone)
    }

    /// What is left of the terminal when a tab is on this side.
    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Above => Self::Below,
            Self::Below => Self::Above,
        }
    }

    /// The way a split has to go for a tab to be on that side, and whether
    /// the tab comes first in it.
    fn side(self) -> (Axis, bool) {
        match self {
            Self::Left => (Axis::Across, true),
            Self::Right => (Axis::Across, false),
            Self::Above => (Axis::Down, true),
            Self::Below => (Axis::Down, false),
        }
    }

    /// The side to put something on beside a terminal of that size: at its
    /// right when it is wider than it is high, and under it otherwise.
    pub(crate) fn longer(width: f32, height: f32) -> Self {
        if width > height {
            Self::Right
        } else {
            Self::Below
        }
    }
}

/// Where a terminal is in its page, as parts of the width and of the height
/// of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Room {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Room {
    const WHOLE: Self = Self {
        x: 0.,
        y: 0.,
        width: 1.,
        height: 1.,
    };

    /// How far `other` is from this one going towards `zone`, when it is on
    /// that side and level with it; and how far their middles are across.
    fn towards(&self, zone: Zone, other: &Self) -> Option<(f32, f32)> {
        const ROUNDING: f32 = 0.001;
        let (ahead, overlaps, across) = match zone {
            Zone::Right => (
                other.x - (self.x + self.width),
                self.overlaps_down(other),
                { (other.y + other.height / 2.) - (self.y + self.height / 2.) },
            ),
            Zone::Left => (
                self.x - (other.x + other.width),
                self.overlaps_down(other),
                { (other.y + other.height / 2.) - (self.y + self.height / 2.) },
            ),
            Zone::Below => (
                other.y - (self.y + self.height),
                self.overlaps_across(other),
                { (other.x + other.width / 2.) - (self.x + self.width / 2.) },
            ),
            Zone::Above => (
                self.y - (other.y + other.height),
                self.overlaps_across(other),
                { (other.x + other.width / 2.) - (self.x + self.width / 2.) },
            ),
        };
        (ahead > -ROUNDING && overlaps).then_some((ahead.max(0.), across.abs()))
    }

    fn overlaps_down(&self, other: &Self) -> bool {
        other.y < self.y + self.height - 0.001 && other.y + other.height > self.y + 0.001
    }

    fn overlaps_across(&self, other: &Self) -> bool {
        other.x < self.x + self.width - 0.001 && other.x + other.width > self.x + 0.001
    }
}

/// What is on the screen: one tab, or several that share the room.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Layout {
    Tab(SessionId),
    Split(Split),
}

/// Parts that follow each other along an axis. There are two at least, and
/// none of them is a split along the same axis: it would be one with this.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Split {
    pub(crate) axis: Axis,
    pub(crate) parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    /// How much of the room it has. Those of a split make 1 together.
    pub(crate) share: f32,
    pub(crate) layout: Layout,
}

impl Split {
    /// Gives every part the same room.
    pub(crate) fn even(&mut self) {
        let share = 1. / self.parts.len() as f32;
        for part in &mut self.parts {
            part.share = share;
        }
    }

    fn is_even(&self) -> bool {
        let share = 1. / self.parts.len() as f32;
        self.parts
            .iter()
            .all(|part| (part.share - share).abs() < 0.001)
    }

    /// Moves what is before the part at `index` to `at`, given as a part
    /// of the whole split. The two parts it is between share the room they
    /// had, each keeping `least` of the split if there is as much.
    pub(crate) fn move_divider(&mut self, index: usize, at: f32, least: f32) {
        let Some(before) = index.checked_sub(1) else {
            return;
        };
        if index >= self.parts.len() || !at.is_finite() {
            return;
        }
        let start: f32 = self.parts[..before].iter().map(|part| part.share).sum();
        let both = self.parts[before].share + self.parts[index].share;
        let least = least.clamp(0., both / 2.);
        let first = (at - start).clamp(least, both - least);
        self.parts[before].share = first;
        self.parts[index].share = both - first;
    }
}

impl Layout {
    /// The tabs, from left to right and from top to bottom.
    pub(crate) fn tabs(&self) -> Vec<&SessionId> {
        match self {
            Self::Tab(tab) => vec![tab],
            Self::Split(split) => split
                .parts
                .iter()
                .flat_map(|part| part.layout.tabs())
                .collect(),
        }
    }

    pub(crate) fn holds(&self, tab: &SessionId) -> bool {
        self.tabs().contains(&tab)
    }

    /// Whether several tabs share the room.
    pub(crate) fn is_split(&self) -> bool {
        matches!(self, Self::Split(_))
    }

    /// Drops `tab` on a side of the terminal of `target`, wherever `tab`
    /// was before. Dropped on its own terminal, it stays.
    #[cfg(test)]
    pub(crate) fn drop_on(self, target: &SessionId, zone: Zone, tab: &SessionId) -> Self {
        if tab == target || !self.holds(target) {
            return self;
        }
        // The target is still there without the tab, which is another.
        match self.without(tab) {
            Some(mut layout) => {
                layout.put_beside(target, zone, Self::Tab(tab.clone()));
                layout
            }
            None => Self::Tab(tab.clone()),
        }
    }

    /// Puts what another page holds on a side of the terminal of `target`,
    /// as it was there: none of its terminals is in this one. The parts of
    /// a split that had the same room still do; otherwise the two share
    /// what the target had.
    pub(crate) fn put_beside(&mut self, target: &SessionId, zone: Zone, layout: Self) {
        if !self.holds(target) {
            return;
        }
        let (axis, first) = zone.side();
        self.insert(target, axis, first, layout);
        // What came in may go the way the split it came into goes.
        let whole = std::mem::replace(self, Self::Tab(target.clone()));
        if let Some(whole) = whole.keeping(&|_| true) {
            *self = whole;
        }
    }

    fn insert(&mut self, target: &SessionId, axis: Axis, first: bool, layout: Self) {
        let part = |share: f32, layout: Self| Part { share, layout };
        match self {
            Self::Tab(known) if known == target => {
                let known = Self::Tab(known.clone());
                let parts = if first {
                    vec![part(0.5, layout), part(0.5, known)]
                } else {
                    vec![part(0.5, known), part(0.5, layout)]
                };
                *self = Self::Split(Split { axis, parts });
            }
            Self::Tab(_) => {}
            Self::Split(split) => {
                let here = split
                    .parts
                    .iter()
                    .position(|part| matches!(&part.layout, Self::Tab(known) if known == target));
                match here {
                    Some(at) if split.axis == axis => {
                        let even = split.is_even();
                        let share = split.parts[at].share / 2.;
                        split.parts[at].share = share;
                        let at = if first { at } else { at + 1 };
                        split.parts.insert(at, part(share, layout));
                        if even {
                            split.even();
                        }
                    }
                    _ => {
                        if let Some(inside) = split
                            .parts
                            .iter_mut()
                            .find(|part| part.layout.holds(target))
                        {
                            inside.layout.insert(target, axis, first, layout);
                        }
                    }
                }
            }
        }
    }

    /// Where each terminal is in the page.
    pub(crate) fn rooms(&self) -> Vec<(&SessionId, Room)> {
        let mut rooms = Vec::new();
        self.rooms_in(Room::WHOLE, &mut rooms);
        rooms
    }

    fn rooms_in<'a>(&'a self, room: Room, rooms: &mut Vec<(&'a SessionId, Room)>) {
        let split = match self {
            Self::Tab(tab) => return rooms.push((tab, room)),
            Self::Split(split) => split,
        };
        let mut start = 0.;
        for part in &split.parts {
            let inside = match split.axis {
                Axis::Across => Room {
                    x: room.x + start * room.width,
                    width: part.share * room.width,
                    ..room
                },
                Axis::Down => Room {
                    y: room.y + start * room.height,
                    height: part.share * room.height,
                    ..room
                },
            };
            part.layout.rooms_in(inside, rooms);
            start += part.share;
        }
    }

    /// Where the terminal of a tab is in the page.
    pub(crate) fn room_of(&self, tab: &SessionId) -> Option<Room> {
        let rooms = self.rooms();
        rooms
            .into_iter()
            .find(|(known, _)| *known == tab)
            .map(|(_, room)| room)
    }

    /// The terminal next to that of `tab` towards `zone`: the nearest one
    /// on that side, and among those the one most level with it.
    pub(crate) fn neighbour(&self, tab: &SessionId, zone: Zone) -> Option<&SessionId> {
        let rooms = self.rooms();
        let (_, from) = rooms.iter().find(|(known, _)| *known == tab)?;
        rooms
            .iter()
            .filter(|(known, _)| *known != tab)
            .filter_map(|(known, room)| Some((*known, from.towards(zone, room)?)))
            .min_by(|(_, one), (_, other)| {
                (one.0, one.1)
                    .partial_cmp(&(other.0, other.1))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(known, _)| known)
    }

    /// What is left without a tab: the others share its room in the
    /// proportions they had. Nothing when it was alone.
    pub(crate) fn without(self, tab: &SessionId) -> Option<Self> {
        self.keeping(&|known| known != tab)
    }

    /// What is left of the tabs that `keep` tells to keep, if any is.
    pub(crate) fn keeping(self, keep: &impl Fn(&SessionId) -> bool) -> Option<Self> {
        let Split { axis, parts } = match self {
            Self::Tab(tab) => return keep(&tab).then_some(Self::Tab(tab)),
            Self::Split(split) => split,
        };
        let mut left: Vec<Part> = Vec::with_capacity(parts.len());
        for Part { share, layout } in parts {
            match layout.keeping(keep) {
                None => {}
                // What is left of it may go the way this one goes.
                Some(Self::Split(inner)) if inner.axis == axis => {
                    left.extend(inner.parts.into_iter().map(|part| Part {
                        share: share * part.share,
                        layout: part.layout,
                    }));
                }
                Some(layout) => left.push(Part { share, layout }),
            }
        }
        if left.len() < 2 {
            return left.pop().map(|part| part.layout);
        }
        let whole: f32 = left.iter().map(|part| part.share).sum();
        for part in &mut left {
            part.share /= whole;
        }
        Some(Self::Split(Split { axis, parts: left }))
    }

    /// The split that is reached by going through these parts, one inside
    /// the other.
    pub(crate) fn split_at(&mut self, path: &[usize]) -> Option<&mut Split> {
        let Self::Split(split) = self else {
            return None;
        };
        match path.split_first() {
            None => Some(split),
            Some((part, rest)) => split.parts.get_mut(*part)?.layout.split_at(rest),
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;
    use crate::zoom::px;

    fn id(name: &str) -> SessionId {
        SessionId::new(name)
    }

    fn tab(name: &str) -> Layout {
        Layout::Tab(id(name))
    }

    /// The layout in a line: `[a b]` for one beside the other, `(a b)` for
    /// one above the other, each with its share in hundredths.
    fn drawn(layout: &Layout) -> String {
        match layout {
            Layout::Tab(tab) => tab.to_string(),
            Layout::Split(split) => {
                let parts: Vec<String> = split
                    .parts
                    .iter()
                    .map(|part| {
                        let share = (part.share * 100.).round();
                        format!("{}:{share}", drawn(&part.layout))
                    })
                    .collect();
                let parts = parts.join(" ");
                match split.axis {
                    Axis::Across => format!("[{parts}]"),
                    Axis::Down => format!("({parts})"),
                }
            }
        }
    }

    fn dropped(layout: Layout, target: &str, zone: Zone, tab: &str) -> Layout {
        layout.drop_on(&id(target), zone, &id(tab))
    }

    #[test]
    fn a_tab_goes_on_the_side_it_is_dropped_on() {
        assert_eq!(
            drawn(&dropped(tab("a"), "a", Zone::Left, "b")),
            "[b:50 a:50]"
        );
        let layout = dropped(tab("a"), "a", Zone::Right, "b");
        assert_eq!(drawn(&layout), "[a:50 b:50]");
        assert!(layout.is_split() && layout.holds(&id("b")));
        // One more along the same axis is one more part, and all are even.
        let three = dropped(layout.clone(), "a", Zone::Right, "c");
        assert_eq!(drawn(&three), "[a:33 c:33 b:33]");
        // Along the other one, it shares the room of what it is dropped on.
        let below = dropped(layout, "b", Zone::Below, "c");
        assert_eq!(drawn(&below), "[a:50 (b:50 c:50):50]");
        assert_eq!(below.tabs(), [&id("a"), &id("b"), &id("c")]);
        let above = dropped(below, "a", Zone::Above, "d");
        assert_eq!(drawn(&above), "[(d:50 a:50):50 (b:50 c:50):50]");
    }

    #[test]
    fn a_tab_that_is_on_the_screen_moves_there() {
        let layout = dropped(tab("a"), "a", Zone::Right, "b");
        let layout = dropped(layout, "b", Zone::Below, "c");
        // What it leaves is one with the rest.
        assert_eq!(
            drawn(&dropped(layout.clone(), "a", Zone::Above, "c")),
            "[(c:50 a:50):50 b:50]"
        );
        assert_eq!(
            drawn(&dropped(layout.clone(), "a", Zone::Left, "c")),
            "[c:33 a:33 b:33]"
        );
        // Dropped on itself, or on what is not there, nothing moves.
        assert_eq!(dropped(layout.clone(), "c", Zone::Left, "c"), layout);
        assert_eq!(dropped(layout.clone(), "x", Zone::Left, "a"), layout);
    }

    #[test]
    fn what_is_left_shares_the_room() {
        let layout = dropped(tab("a"), "a", Zone::Below, "b");
        let layout = dropped(layout, "b", Zone::Right, "c");
        let layout = dropped(layout, "c", Zone::Below, "d");
        assert_eq!(drawn(&layout), "(a:50 [b:50 (c:50 d:50):50]:50)");
        // The split inside goes the way the one it is in goes, once what
        // was between them is gone.
        let left = layout.clone().without(&id("b")).expect("three are left");
        assert_eq!(drawn(&left), "(a:50 c:25 d:25)");
        let left = left.without(&id("a")).expect("two are left");
        assert_eq!(drawn(&left), "(c:50 d:50)");
        assert_eq!(left.clone().without(&id("c")), Some(tab("d")));
        assert_eq!(tab("d").without(&id("d")), None);
        assert_eq!(left.keeping(&|_| false), None);
    }

    #[test]
    fn what_is_between_two_terminals_is_moved_and_put_back() {
        let layout = dropped(tab("a"), "a", Zone::Right, "b");
        let mut layout = dropped(layout, "b", Zone::Right, "c");
        let split = layout.split_at(&[]).expect("a split");
        // Between the first two: the third keeps its room.
        split.move_divider(1, 0.5, 0.1);
        assert_eq!(drawn(&layout), "[a:50 b:17 c:33]");
        // Not further than what a terminal needs, either way.
        let split = layout.split_at(&[]).expect("a split");
        split.move_divider(1, 0.95, 0.1);
        assert_eq!(drawn(&layout), "[a:57 b:10 c:33]");
        let split = layout.split_at(&[]).expect("a split");
        split.move_divider(2, -3., 0.1);
        assert_eq!(drawn(&layout), "[a:57 b:10 c:33]");
        let split = layout.split_at(&[]).expect("a split");
        split.move_divider(1, f32::NAN, 0.1);
        split.move_divider(0, 0.5, 0.1);
        split.move_divider(3, 0.5, 0.1);
        assert_eq!(drawn(&layout), "[a:57 b:10 c:33]");

        // A tab that comes in where the parts are not even shares the room
        // of the one it is dropped on.
        let mut more = dropped(layout.clone(), "a", Zone::Left, "d");
        assert_eq!(drawn(&more), "[d:28 a:28 b:10 c:33]");
        more.split_at(&[]).expect("a split").even();
        assert_eq!(drawn(&more), "[d:25 a:25 b:25 c:25]");

        // A split inside another is reached by its place.
        let mut inner = dropped(layout, "b", Zone::Below, "e");
        let split = inner.split_at(&[1]).expect("a split");
        split.move_divider(1, 0.7, 0.1);
        assert_eq!(drawn(&inner), "[a:57 (b:70 e:30):10 c:33]");
        assert!(inner.split_at(&[0]).is_none());
        assert!(inner.split_at(&[7]).is_none());
    }

    #[test]
    fn the_nearest_edge_is_the_side() {
        let terminal = Bounds::new(point(px(100.), px(50.)), size(px(400.), px(200.)));
        let at = |x: f32, y: f32| Zone::at(terminal, point(px(x), px(y)));
        assert_eq!(at(110., 150.), Zone::Left);
        assert_eq!(at(490., 150.), Zone::Right);
        assert_eq!(at(300., 60.), Zone::Above);
        assert_eq!(at(300., 240.), Zone::Below);
        // There is no middle: the edge that is nearer in proportion.
        assert_eq!(at(310., 150.), Zone::Right);
        assert_eq!(at(300., 145.), Zone::Above);
        assert_eq!(at(110., 70.), Zone::Left);
        assert_eq!(at(140., 55.), Zone::Above);
        assert_eq!(Zone::longer(300., 200.), Zone::Right);
        assert_eq!(Zone::longer(200., 300.), Zone::Below);
    }

    #[test]
    fn a_page_comes_in_whole_and_as_it_was() {
        let page = dropped(tab("c"), "c", Zone::Below, "d");
        // Beside one terminal: the two halves.
        let mut layout = tab("a");
        layout.put_beside(&id("a"), Zone::Right, page.clone());
        assert_eq!(drawn(&layout), "[a:50 (c:50 d:50):50]");
        // Along the way it is laid out itself: one with the split it comes
        // into, each part with its share of the half.
        let mut down = dropped(tab("a"), "a", Zone::Below, "b");
        down.put_beside(&id("b"), Zone::Below, page.clone());
        assert_eq!(drawn(&down), "(a:33 b:33 c:17 d:17)");
        assert_eq!(down.tabs(), [&id("a"), &id("b"), &id("c"), &id("d")]);
        // Deeper in, beside the one it was dropped on.
        let mut deeper = dropped(tab("a"), "a", Zone::Right, "b");
        let mut deeper_still = deeper.clone();
        deeper.put_beside(&id("b"), Zone::Above, page.clone());
        assert_eq!(drawn(&deeper), "[a:50 (c:25 d:25 b:50):50]");
        deeper_still.put_beside(&id("b"), Zone::Below, tab("e"));
        assert_eq!(drawn(&deeper_still), "[a:50 (b:50 e:50):50]");
        // Not beside what is not there.
        let mut nothing = tab("a");
        nothing.put_beside(&id("x"), Zone::Left, page);
        assert_eq!(nothing, tab("a"));
    }

    #[test]
    fn each_terminal_has_its_room_and_its_neighbours() {
        // `a` at the left, `b` above `c` at the right.
        let layout = dropped(tab("a"), "a", Zone::Right, "b");
        let layout = dropped(layout, "b", Zone::Below, "c");
        let room = |name: &str| layout.room_of(&id(name)).expect("it is there");
        assert_eq!(
            room("a"),
            Room {
                x: 0.,
                y: 0.,
                width: 0.5,
                height: 1.
            }
        );
        assert_eq!(
            room("c"),
            Room {
                x: 0.5,
                y: 0.5,
                width: 0.5,
                height: 0.5
            }
        );
        let next = |from: &str, zone| layout.neighbour(&id(from), zone).map(ToString::to_string);
        assert_eq!(next("a", Zone::Right).as_deref(), Some("b"));
        assert_eq!(next("b", Zone::Left).as_deref(), Some("a"));
        assert_eq!(next("c", Zone::Left).as_deref(), Some("a"));
        assert_eq!(next("b", Zone::Below).as_deref(), Some("c"));
        assert_eq!(next("c", Zone::Above).as_deref(), Some("b"));
        // Nothing beyond the edges of the page.
        assert_eq!(next("a", Zone::Left), None);
        assert_eq!(next("a", Zone::Above), None);
        assert_eq!(next("c", Zone::Right), None);
        // Of two on that side, the one most level with it.
        let wide = dropped(tab("x"), "x", Zone::Below, "y");
        let wide = dropped(wide, "y", Zone::Right, "z");
        let next = |from: &str, zone| wide.neighbour(&id(from), zone).map(ToString::to_string);
        assert_eq!(next("x", Zone::Below).as_deref(), Some("y"));
        assert_eq!(next("z", Zone::Above).as_deref(), Some("x"));
    }
}
