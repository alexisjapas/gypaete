//! The pages of each place, which are its tabs (ADR 0063). A page holds one
//! terminal, or several that share its room. Every session of a place is on
//! one page of it, and what is opened has a page of its own at the end,
//! until it is dragged elsewhere. The window keeps them, and their order:
//! no other client hears of them.

use std::collections::{HashMap, HashSet};

use gypaete_client::{SessionId, SessionInfo};

use crate::places::Place;
use crate::split::{Layout, Zone};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pages {
    by_place: HashMap<Place, Vec<Layout>>,
    /// The places whose pages come from a window of before pages, which
    /// kept one arrangement in each: it is put among the other tabs where
    /// its first terminal was, once their sessions are known.
    from_before: HashSet<Place>,
}

impl Pages {
    pub(crate) fn new(by_place: HashMap<Place, Vec<Layout>>, from_before: HashSet<Place>) -> Self {
        Self {
            by_place,
            from_before,
        }
    }

    /// What is kept of them for the next window.
    pub(crate) fn kept(&self) -> &HashMap<Place, Vec<Layout>> {
        &self.by_place
    }

    #[cfg(test)]
    pub(crate) fn left_from_before(&self) -> &HashSet<Place> {
        &self.from_before
    }

    /// The pages of a place, in the order of their tabs.
    pub(crate) fn of(&self, place: &Place) -> &[Layout] {
        self.by_place.get(place).map_or(&[], Vec::as_slice)
    }

    /// Where the page of a tab is: its place, and where it is among the
    /// pages there.
    pub(crate) fn find(&self, tab: &SessionId) -> Option<(&Place, usize)> {
        self.by_place.iter().find_map(|(place, pages)| {
            let at = pages.iter().position(|page| page.holds(tab))?;
            Some((place, at))
        })
    }

    /// The page that holds a tab.
    pub(crate) fn page_of(&self, tab: &SessionId) -> Option<&Layout> {
        let (place, at) = self.find(tab)?;
        self.of(place).get(at)
    }

    /// Makes the pages say what the sessions are: those that are gone leave
    /// them, those that turned out to be elsewhere go there, and those that
    /// no page holds get one of their own at the end of their place.
    pub(crate) fn tidy(&mut self, sessions: &[SessionInfo]) {
        let is_in = |tab: &SessionId, place: &Place| {
            sessions
                .iter()
                .any(|known| known.id == *tab && place.holds(known))
        };
        let mut by_place: HashMap<Place, Vec<Layout>> = HashMap::new();
        for (place, pages) in std::mem::take(&mut self.by_place) {
            let left: Vec<Layout> = pages
                .into_iter()
                .filter_map(|page| page.keeping(&|tab| is_in(tab, &place)))
                .collect();
            if !left.is_empty() {
                by_place.insert(place, left);
            }
        }
        for session in sessions {
            let place = Place::of(session);
            let pages = by_place.entry(place).or_default();
            if !pages.iter().any(|page| page.holds(&session.id)) {
                pages.push(Layout::Tab(session.id.clone()));
            }
        }
        // Where the one arrangement of before goes, now that its terminals
        // and the others are known: by the order they were created in.
        let order = |tab: &SessionId| sessions.iter().position(|known| known.id == *tab);
        self.from_before.retain(|place| {
            let Some(pages) = by_place.get_mut(place) else {
                return true;
            };
            pages.sort_by_key(|page| page.tabs().into_iter().filter_map(order).min());
            false
        });
        self.by_place = by_place;
    }

    /// Takes a tab off its page, whose other terminals share its room. A
    /// page with nothing left goes. Returns where it was.
    fn take_off(&mut self, tab: &SessionId) -> Option<(Place, usize)> {
        let (place, at) = self.find(tab).map(|(place, at)| (place.clone(), at))?;
        let pages = self.by_place.get_mut(&place)?;
        let page = pages.remove(at);
        if let Some(left) = page.without(tab) {
            pages.insert(at, left);
        }
        Some((place, at))
    }

    /// Puts a tab on a page of its own, before the page that is at `at`
    /// among those of its place (at the end past the last one), wherever it
    /// was. A tab alone on its page moves with it.
    pub(crate) fn put_apart(&mut self, tab: &SessionId, at: usize) {
        let Some((place, from)) = self.find(tab).map(|(place, at)| (place.clone(), at)) else {
            return;
        };
        let Some(pages) = self.by_place.get_mut(&place) else {
            return;
        };
        let at = at.min(pages.len());
        pages.insert(at, Layout::Tab(tab.clone()));
        let from = if from >= at { from + 1 } else { from };
        let page = pages.remove(from);
        if let Some(left) = page.without(tab) {
            pages.insert(from, left);
        }
    }

    /// Moves the page of a tab, all of it, before the page that is at `at`
    /// among those of its place.
    pub(crate) fn move_page(&mut self, tab: &SessionId, at: usize) {
        let Some((place, from)) = self.find(tab).map(|(place, at)| (place.clone(), at)) else {
            return;
        };
        let Some(pages) = self.by_place.get_mut(&place) else {
            return;
        };
        let at = at.min(pages.len());
        let page = pages.remove(from);
        let at = if at > from { at - 1 } else { at };
        pages.insert(at, page);
    }

    /// Puts a tab on a side of the terminal of `target`, wherever it was:
    /// on another page, or on that one. Dropped on itself, it stays.
    pub(crate) fn put_tab(&mut self, tab: &SessionId, target: &SessionId, zone: Zone) {
        if tab == target || !self.same_place(tab, target) {
            return;
        }
        if self.take_off(tab).is_none() {
            return;
        }
        self.put(Layout::Tab(tab.clone()), target, zone);
    }

    /// Puts the page of a tab, all of it and as it was, on a side of the
    /// terminal of `target`, which is on another page.
    pub(crate) fn put_page(&mut self, tab: &SessionId, target: &SessionId, zone: Zone) {
        if !self.same_place(tab, target) {
            return;
        }
        let Some((place, from)) = self.find(tab).map(|(place, at)| (place.clone(), at)) else {
            return;
        };
        let Some(pages) = self.by_place.get_mut(&place) else {
            return;
        };
        if pages[from].holds(target) {
            return;
        }
        let page = pages.remove(from);
        self.put(page, target, zone);
    }

    fn put(&mut self, layout: Layout, target: &SessionId, zone: Zone) {
        let Some((place, at)) = self.find(target).map(|(place, at)| (place.clone(), at)) else {
            return;
        };
        if let Some(page) = self
            .by_place
            .get_mut(&place)
            .and_then(|pages| pages.get_mut(at))
        {
            page.put_beside(target, zone, layout);
        }
    }

    /// Lets a page be changed where it is: what is between two of its
    /// terminals is moved there.
    pub(crate) fn page_of_mut(&mut self, tab: &SessionId) -> Option<&mut Layout> {
        let (place, at) = self.find(tab).map(|(place, at)| (place.clone(), at))?;
        self.by_place.get_mut(&place)?.get_mut(at)
    }

    fn same_place(&self, one: &SessionId, other: &SessionId) -> bool {
        match (self.find(one), self.find(other)) {
            (Some((one, _)), Some((other, _))) => one == other,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split::Axis;

    fn session(id: &str, worktree: &str) -> SessionInfo {
        crate::places::tests::session(id, 0, "app", worktree)
    }

    fn id(name: &str) -> SessionId {
        SessionId::new(name)
    }

    /// The pages of a place in a line: each page as its terminals.
    fn drawn(pages: &Pages, worktree: &str) -> Vec<String> {
        pages
            .of(&Place::new("app", worktree))
            .iter()
            .map(|page| {
                let tabs: Vec<String> = page.tabs().iter().map(ToString::to_string).collect();
                tabs.join("+")
            })
            .collect()
    }

    #[test]
    fn what_is_opened_has_a_page_of_its_own_at_the_end() {
        let mut pages = Pages::default();
        let mut sessions = vec![session("1", "fix"), session("2", "fix")];
        pages.tidy(&sessions);
        assert_eq!(drawn(&pages, "fix"), ["1", "2"]);
        pages.put_tab(&id("2"), &id("1"), Zone::Right);
        assert_eq!(drawn(&pages, "fix"), ["1+2"]);
        sessions.push(session("3", "fix"));
        pages.tidy(&sessions);
        // The page of the two is as it was.
        assert_eq!(drawn(&pages, "fix"), ["1+2", "3"]);
        assert_eq!(pages.find(&id("3")).map(|(_, at)| at), Some(1));
        assert_eq!(pages.page_of(&id("2")).map(Layout::is_split), Some(true));

        // One that is gone leaves its room to the others.
        sessions.remove(0);
        pages.tidy(&sessions);
        assert_eq!(drawn(&pages, "fix"), ["2", "3"]);
        // One that turns out to be elsewhere goes there.
        sessions[0].worktree = "other".to_owned();
        pages.tidy(&sessions);
        assert_eq!(drawn(&pages, "fix"), ["3"]);
        assert_eq!(drawn(&pages, "other"), ["2"]);
    }

    #[test]
    fn tabs_are_put_together_and_apart() {
        let mut pages = Pages::default();
        let sessions: Vec<SessionInfo> = ["1", "2", "3", "4"].map(|tab| session(tab, "fix")).into();
        pages.tidy(&sessions);
        pages.put_tab(&id("2"), &id("1"), Zone::Right);
        pages.put_tab(&id("3"), &id("4"), Zone::Below);
        assert_eq!(drawn(&pages, "fix"), ["1+2", "4+3"]);
        // A page comes in whole.
        pages.put_page(&id("3"), &id("2"), Zone::Below);
        assert_eq!(drawn(&pages, "fix"), ["1+2+4+3"]);
        let Some(Layout::Split(split)) = pages.page_of(&id("1")) else {
            panic!("a split");
        };
        assert_eq!(split.axis, Axis::Across);
        // Not onto itself.
        pages.put_page(&id("3"), &id("1"), Zone::Left);
        assert_eq!(drawn(&pages, "fix"), ["1+2+4+3"]);

        // A terminal goes to a page of its own, where it is dropped.
        pages.put_apart(&id("4"), 0);
        assert_eq!(drawn(&pages, "fix"), ["4", "1+2+3"]);
        pages.put_apart(&id("2"), 9);
        assert_eq!(drawn(&pages, "fix"), ["4", "1+3", "2"]);
        // Alone on its page, it moves with it.
        pages.put_apart(&id("4"), 3);
        assert_eq!(drawn(&pages, "fix"), ["1+3", "2", "4"]);
        pages.put_apart(&id("4"), 1);
        assert_eq!(drawn(&pages, "fix"), ["1+3", "4", "2"]);

        // Pages are put in another order.
        pages.move_page(&id("2"), 0);
        assert_eq!(drawn(&pages, "fix"), ["2", "1+3", "4"]);
        pages.move_page(&id("3"), 3);
        assert_eq!(drawn(&pages, "fix"), ["2", "4", "1+3"]);
        pages.move_page(&id("4"), 1);
        assert_eq!(drawn(&pages, "fix"), ["2", "4", "1+3"]);

        // A terminal of a page goes onto another one, which keeps it.
        pages.put_tab(&id("3"), &id("4"), Zone::Left);
        assert_eq!(drawn(&pages, "fix"), ["2", "3+4", "1"]);
        // Nothing goes to another place, nor onto itself.
        let mut elsewhere = sessions.clone();
        elsewhere.push(session("9", "other"));
        pages.tidy(&elsewhere);
        pages.put_tab(&id("9"), &id("1"), Zone::Left);
        pages.put_tab(&id("1"), &id("1"), Zone::Left);
        assert_eq!(drawn(&pages, "fix"), ["2", "3+4", "1"]);
        assert_eq!(drawn(&pages, "other"), ["9"]);
    }

    #[test]
    fn the_arrangement_of_before_is_where_its_first_terminal_was() {
        let fix = Place::new("app", "fix");
        let arranged = Layout::Tab(id("3")).drop_on(&id("3"), Zone::Right, &id("2"));
        let mut pages = Pages::new(
            HashMap::from([(fix.clone(), vec![arranged])]),
            HashSet::from([fix]),
        );
        let sessions: Vec<SessionInfo> = ["1", "2", "3", "4"].map(|tab| session(tab, "fix")).into();
        pages.tidy(&sessions);
        assert_eq!(drawn(&pages, "fix"), ["1", "3+2", "4"]);
        assert!(pages.left_from_before().is_empty());
        // Once only: then it stays where it is put.
        pages.move_page(&id("1"), 3);
        pages.tidy(&sessions);
        assert_eq!(drawn(&pages, "fix"), ["3+2", "4", "1"]);
    }
}
