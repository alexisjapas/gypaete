//! How the terminals of a place share the room, when several are on the
//! screen: beside each other, above each other, or both.
//!
//! A tab is brought there by dragging it onto a terminal: near an edge it
//! goes on that side, in the middle it takes its place. What is between two
//! terminals is dragged to give one more room. This is where each is and
//! how much room it has, with nothing of the window in it but its units.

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

/// Where in a terminal a tab is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zone {
    Left,
    Right,
    Above,
    Below,
    /// Not near any edge: in the place of what is there.
    Middle,
}

/// How near an edge a tab goes on that side, as a part of the terminal.
const EDGE: f32 = 0.27;

impl Zone {
    /// The zone of a terminal a point of the window is in.
    pub(crate) fn at(terminal: Bounds<Pixels>, point: Point<Pixels>) -> Self {
        let x = (point.x - terminal.origin.x) / terminal.size.width;
        let y = (point.y - terminal.origin.y) / terminal.size.height;
        let edges = [
            (x, Self::Left),
            (1. - x, Self::Right),
            (y, Self::Above),
            (1. - y, Self::Below),
        ];
        let nearest = edges
            .into_iter()
            .min_by(|(one, _), (other, _)| one.total_cmp(other));
        match nearest {
            Some((distance, zone)) if distance < EDGE => zone,
            _ => Self::Middle,
        }
    }

    /// What is left of the terminal when a tab is on this side.
    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Above => Self::Below,
            Self::Below => Self::Above,
            Self::Middle => Self::Middle,
        }
    }

    /// The way a split has to go for a tab to be on that side, and whether
    /// the tab comes first in it. Nothing for the middle.
    fn side(self) -> Option<(Axis, bool)> {
        match self {
            Self::Left => Some((Axis::Across, true)),
            Self::Right => Some((Axis::Across, false)),
            Self::Above => Some((Axis::Down, true)),
            Self::Below => Some((Axis::Down, false)),
            Self::Middle => None,
        }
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

    /// Calls `change` on every tab.
    fn change_each(&mut self, change: &mut impl FnMut(&mut SessionId)) {
        match self {
            Self::Tab(tab) => change(tab),
            Self::Split(split) => {
                for part in &mut split.parts {
                    part.layout.change_each(change);
                }
            }
        }
    }

    /// Puts `tab` where `other` is. If it is on the screen already, the two
    /// change places.
    pub(crate) fn put_in_place_of(&mut self, other: &SessionId, tab: &SessionId) {
        self.change_each(&mut |known| {
            if known == other {
                *known = tab.clone();
            } else if known == tab {
                *known = other.clone();
            }
        });
    }

    /// Drops `tab` on a zone of the terminal of `target`, wherever `tab`
    /// was before. Dropped on its own terminal, it stays.
    pub(crate) fn drop_on(self, target: &SessionId, zone: Zone, tab: &SessionId) -> Self {
        if tab == target || !self.holds(target) {
            return self;
        }
        let Some((axis, first)) = zone.side() else {
            let mut layout = self;
            layout.put_in_place_of(target, tab);
            return layout;
        };
        // The target is still there without the tab, which is another.
        match self.without(tab) {
            Some(mut layout) => {
                layout.insert(target, axis, first, tab);
                layout
            }
            None => Self::Tab(tab.clone()),
        }
    }

    /// Puts a tab beside or above another. The parts of a split that had
    /// the same room still do; otherwise the two share what the other had.
    fn insert(&mut self, target: &SessionId, axis: Axis, first: bool, tab: &SessionId) {
        let part = |share: f32, tab: &SessionId| Part {
            share,
            layout: Self::Tab(tab.clone()),
        };
        match self {
            Self::Tab(known) if known == target => {
                let mut parts = vec![part(0.5, target), part(0.5, tab)];
                if first {
                    parts.reverse();
                }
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
                        split.parts.insert(at, part(share, tab));
                        if even {
                            split.even();
                        }
                    }
                    _ => {
                        for part in &mut split.parts {
                            part.layout.insert(target, axis, first, tab);
                        }
                    }
                }
            }
        }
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
    use gpui::{point, px, size};

    use super::*;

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
        // In the middle, the two change places; a tab that is not on the
        // screen takes the place of the other.
        assert_eq!(
            drawn(&dropped(layout.clone(), "a", Zone::Middle, "c")),
            "[c:50 (b:50 a:50):50]"
        );
        assert_eq!(
            drawn(&dropped(layout.clone(), "a", Zone::Middle, "d")),
            "[d:50 (b:50 c:50):50]"
        );
        // Dropped on itself, or on what is not there, nothing moves.
        assert_eq!(dropped(layout.clone(), "c", Zone::Left, "c"), layout);
        assert_eq!(dropped(layout.clone(), "x", Zone::Left, "a"), layout);
        assert_eq!(
            drawn(&dropped(tab("a"), "a", Zone::Middle, "b")),
            "b".to_owned()
        );
    }

    #[test]
    fn what_is_left_shares_the_room() {
        let layout = dropped(tab("a"), "a", Zone::Below, "b");
        let layout = dropped(layout, "b", Zone::Right, "c");
        let mut layout = dropped(layout, "c", Zone::Below, "d");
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

        layout.put_in_place_of(&id("d"), &id("e"));
        assert_eq!(drawn(&layout), "(a:50 [b:50 (c:50 e:50):50]:50)");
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
    fn near_an_edge_is_on_that_side() {
        let terminal = Bounds::new(point(px(100.), px(50.)), size(px(400.), px(200.)));
        let at = |x: f32, y: f32| Zone::at(terminal, point(px(x), px(y)));
        assert_eq!(at(110., 150.), Zone::Left);
        assert_eq!(at(490., 150.), Zone::Right);
        assert_eq!(at(300., 60.), Zone::Above);
        assert_eq!(at(300., 240.), Zone::Below);
        assert_eq!(at(300., 150.), Zone::Middle);
        // In a corner, the edge that is nearer in proportion.
        assert_eq!(at(110., 70.), Zone::Left);
        assert_eq!(at(140., 55.), Zone::Above);
    }
}
