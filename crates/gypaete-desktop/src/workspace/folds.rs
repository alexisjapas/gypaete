//! Repositories folded to their name in the list, with their working trees
//! under it left out until they are unfolded.
//!
//! A repository is folded unless it is active: a session runs there, or
//! something waits there for the user. It unfolds when it becomes so, and
//! folds when it stops being so. A click on the sign before its name folds
//! or unfolds it, which wins until it becomes active or stops being so. The repository of
//! the place that is shown is not folded under the eyes of the user. Once
//! the place is elsewhere it folds, but not while the pointer is over the
//! list: no line moves from under it.
//!
//! A repository that several computers have is one here, under the name it is
//! shown by: it is active when it is on any of them, and folds whole.
//!
//! None of this is the list folded to its marks, nor is it kept: each window
//! starts with what is active.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use gpui::{ClickEvent, Context, Div, SharedString, Stateful, div, prelude::*};
use gypaete_client::SessionInfo;

use super::look::{Look, Tip, small, touched};
use super::project::name_shown;
use super::{End, Workspace};
use crate::computers::bare;
use crate::drawn::Named as _;
use crate::marks::{self, MARK};
use crate::places::{self, Place};
use crate::status::Mark;
use crate::theme::TEXT_FONT;
use crate::zoom::{Px, px};

/// How wide what the sign that folds is clicked in is, and what is before it.
/// The name comes right after, with a little room of its own.
pub(super) const FOLDS_WIDTH: Px = Px(15.);
pub(super) const BEFORE_FOLDS: Px = Px(2.);

/// What the list folds, and what the user folded or unfolded.
#[derive(Debug, Default)]
pub(crate) struct Folds {
    /// What a click on its sign made of a repository, and whether it was
    /// active then: it holds as long as that does not change.
    by_hand: HashMap<String, ByHand>,
    /// The repositories that are open because a place of theirs is or was
    /// shown.
    kept: HashSet<String>,
    /// The place that was shown when the list was last drawn.
    seen: Option<Place>,
    /// The pointer is over the list.
    pointer_in: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ByHand {
    folded: bool,
    active: bool,
}

impl Folds {
    /// Brings what is folded up to date with what is active and with the
    /// place that is shown.
    fn look(&mut self, shown: &Place, is_active: impl Fn(&str) -> bool) {
        self.by_hand
            .retain(|repository, hand| hand.active == is_active(repository));
        let arrived = self.seen.as_ref() != Some(shown);
        self.seen = Some(shown.clone());
        if shown.is_loose() {
            self.let_go(shown);
            return;
        }
        let repository = &shown.repository;
        // What leads to a place, a click, a key or a notice, unfolds its
        // repository. Folded by hand while it is shown, it stays so.
        if arrived && self.by_hand.get(repository).is_some_and(|hand| hand.folded) {
            self.by_hand.remove(repository);
        }
        if !self.by_hand.contains_key(repository) {
            self.kept.insert(repository.clone());
        }
        self.let_go(shown);
    }

    /// Lets the repositories that were kept open fold, but that of the place
    /// that is shown, once no line can move from under the pointer.
    fn let_go(&mut self, shown: &Place) {
        if !self.pointer_in {
            self.kept
                .retain(|repository| *repository == shown.repository);
        }
    }

    pub(crate) fn is_folded(&self, repository: &str, active: bool) -> bool {
        match self.by_hand.get(repository) {
            Some(hand) if hand.active == active => hand.folded,
            _ => !active && !self.kept.contains(repository),
        }
    }

    /// What a click on the sign before the name of a repository does.
    fn toggle(&mut self, repository: &str, active: bool) {
        let folded = !self.is_folded(repository, active);
        self.kept.remove(repository);
        self.by_hand
            .insert(repository.to_owned(), ByHand { folded, active });
    }

    /// Opens a repository the user has just added, as a click would: nothing
    /// is active in it yet.
    pub(crate) fn unfold(&mut self, repository: &str) {
        let hand = ByHand {
            folded: false,
            active: false,
        };
        self.by_hand.insert(repository.to_owned(), hand);
    }
}

impl Workspace {
    /// Whether a session runs in a repository, in its main working tree or
    /// in a worktree, or something there waits for the user: a question, or
    /// a worktree that is ready to be merged. Those that are only stopped do
    /// not count. It is asked of every computer that has the repository.
    pub(super) fn is_active(&self, repository: &str) -> bool {
        let shown = self.others.shown_as(repository);
        let runs = self.sessions.iter().any(|session| {
            self.others.shown_as(&session.repository) == shown
                && !session.stopped
                && session.exit.is_none()
        });
        runs || self.asked_in(repository) > 0
            || self
                .places_of(repository)
                .iter()
                .any(|place| self.end_of(place) == Some(End::Ready))
    }

    pub(crate) fn is_folded(&self, repository: &str) -> bool {
        // What is in no repository has no name that folds it.
        if bare(repository).is_empty() {
            return false;
        }
        let shown = self.others.shown_as(repository);
        self.folds.is_folded(shown, self.is_active(shown))
    }

    /// Done before the window is drawn: it follows the events it draws.
    pub(super) fn look_at_folds(&mut self) {
        let mut active: HashMap<String, bool> = HashMap::new();
        for repository in places::repositories(&self.worktrees)
            .into_iter()
            .chain(
                self.sessions
                    .iter()
                    .map(|session| session.repository.as_str()),
            )
            .map(|repository| self.others.shown_as(repository).to_owned())
        {
            if let Entry::Vacant(vacant) = active.entry(repository) {
                let is = self.is_active(vacant.key());
                vacant.insert(is);
            }
        }
        let repository = self.others.shown_as(&self.place.repository);
        let shown = Place::new(repository, &self.place.worktree);
        self.folds.look(&shown, |repository| {
            active.get(repository).copied().unwrap_or(false)
        });
    }

    /// Folds a repository, or unfolds it.
    pub(crate) fn fold(&mut self, repository: &str, cx: &mut Context<Self>) {
        let shown = self.others.shown_as(repository);
        let active = self.is_active(shown);
        self.folds.toggle(shown, active);
        cx.notify();
    }

    /// Notes whether the pointer is over the list, where a line must not
    /// move from under it.
    pub(super) fn notes_the_pointer(
        &self,
        list: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        list.on_hover(cx.listener(|this, over: &bool, _, cx| {
            this.folds.pointer_in = *over;
            if !over {
                cx.notify();
            }
        }))
    }

    /// The places of a repository on every computer that has it: its working
    /// trees, and those only a session tells of.
    fn places_of(&self, repository: &str) -> Vec<Place> {
        let shown = self.others.shown_as(repository);
        let mut places: Vec<Place> = self
            .worktrees
            .iter()
            .filter(|worktree| self.others.shown_as(&worktree.repository) == shown)
            .map(Place::of_worktree)
            .collect();
        for session in &self.sessions {
            let place = Place::of(session);
            if self.others.shown_as(&session.repository) == shown && !places.contains(&place) {
                places.push(place);
            }
        }
        places
    }

    /// The sign before the name of a repository, which folds or unfolds it.
    /// It has the room before the names, over the height of the line.
    pub(super) fn what_folds(
        &self,
        name: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let folded = self.is_folded(name);
        let color = look.colors.dim_on_stone;
        let tip = if folded {
            "Show its working trees"
        } else {
            "Fold its working trees"
        };
        let hover = touched(&look.colors);
        let sign = div()
            .id(SharedString::from(format!("fold:{name}")))
            .named(&self.drawn, || format!("fold:{name}"))
            .relative()
            .flex_shrink_0()
            .w(FOLDS_WIDTH)
            .h(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tooltip(Tip::ours(tip.to_owned(), look))
            .child(marks::fold(folded, color));
        self.folds_on_click(sign, name, cx)
    }

    /// The name of a repository: a click on it opens the page of the project
    /// (ADR 0065). One the daemon did not list has none: it is folded.
    pub(super) fn name_that_opens(
        &self,
        name: &str,
        listed: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let shown = self
            .project_open()
            .is_some_and(|open| self.others.shown_as(open) == name);
        let part = div()
            .id(SharedString::from(format!("name:{name}")))
            .named(&self.drawn, || format!("name:{name}"))
            .relative()
            .flex_1()
            .min_w_0()
            .truncate()
            // The computer it is on, if it is another one, is said beside.
            .child(SharedString::from(crate::computers::bare(name).to_owned()));
        if !listed {
            return self.folds_on_click(part, name, cx);
        }
        let repository = name.to_owned();
        name_shown(part, shown, look).on_click(cx.listener(
            move |this, event: &ClickEvent, window, cx| {
                // A right click opens its menu.
                if event.standard_click() {
                    this.reach_again(&repository, window, cx);
                    this.open_project(&repository, window, cx);
                }
            },
        ))
    }

    fn folds_on_click(
        &self,
        part: Stateful<Div>,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let repository = name.to_owned();
        part.on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            // A right click opens its menu.
            if event.standard_click() {
                this.fold(&repository, cx);
            }
        }))
    }

    /// What the line of a repository that is folded says: how many lines it
    /// hides, and whether an agent works or waits under it. A click on it
    /// unfolds it, as one on the sign does.
    pub(super) fn foldable(
        &self,
        line: Stateful<Div>,
        name: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.is_folded(name) {
            return line;
        }
        let places = self.places_of(name);
        let marks = places.iter().filter_map(|place| {
            let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
            self.mark_of(place, &tabs)
        });
        let mark = marks.fold(None, |most, mark| match (most, mark) {
            (Some(Mark::Waiting), _) | (_, Mark::Waiting) => Some(Mark::Waiting),
            (Some(Mark::Working), _) | (_, Mark::Working) => Some(Mark::Working),
            _ => None,
        });
        let dim = look.colors.dim_on_stone;
        let count = places.len();
        let tip = match count {
            1 => "Its working tree is folded: click to show it".to_owned(),
            count => format!("Its {count} working trees are folded: click to show them"),
        };
        let folded = div()
            .id(SharedString::from(format!("folded:{name}")))
            .named(&self.drawn, || format!("folded:{name}"))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .ml(px(8.))
            .mr(px(6.))
            .font_family(TEXT_FONT)
            .tooltip(Tip::ours(tip, look))
            .children(mark.map(|mark| self.mark_of_line(MARK, Some(mark), false, dim, look)))
            .child(small(count.to_string()).text_color(dim));
        line.child(self.folds_on_click(folded, name, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(repository: &str) -> Place {
        Place::new(repository, "")
    }

    #[test]
    fn what_is_not_active_is_folded_and_what_is_is_not() {
        let mut folds = Folds::default();
        folds.look(&Place::default(), |_| false);
        assert!(folds.is_folded("quiet", false));
        assert!(!folds.is_folded("busy", true));
    }

    #[test]
    fn what_is_done_by_hand_holds_until_it_becomes_active_or_stops() {
        let mut folds = Folds::default();
        folds.look(&Place::default(), |_| false);
        folds.toggle("quiet", false);
        folds.toggle("busy", true);
        folds.look(&Place::default(), |repository| repository == "busy");
        assert!(!folds.is_folded("quiet", false));
        assert!(folds.is_folded("busy", true));

        // Each changes: the one opened by hand folds again once it was
        // active, and the one folded by hand when it stops.
        folds.look(&Place::default(), |repository| repository == "quiet");
        assert!(!folds.is_folded("quiet", true));
        folds.look(&Place::default(), |_| false);
        assert!(folds.is_folded("quiet", false));
        assert!(folds.is_folded("busy", false));
    }

    #[test]
    fn the_repository_shown_is_kept_open_until_the_pointer_is_away() {
        let mut folds = Folds::default();
        folds.look(&shown("quiet"), |_| false);
        assert!(!folds.is_folded("quiet", false));

        folds.pointer_in = true;
        folds.look(&shown("other"), |_| false);
        assert!(!folds.is_folded("quiet", false), "no line moves away");
        assert!(!folds.is_folded("other", false));

        folds.pointer_in = false;
        folds.look(&shown("other"), |_| false);
        assert!(folds.is_folded("quiet", false));
        assert!(!folds.is_folded("other", false));
    }

    #[test]
    fn a_repository_folded_by_hand_opens_when_one_goes_to_it() {
        let mut folds = Folds::default();
        folds.look(&shown("busy"), |_| true);
        folds.toggle("busy", true);
        // While it is shown, as the user wanted.
        folds.look(&shown("busy"), |_| true);
        assert!(folds.is_folded("busy", true));

        folds.look(&Place::default(), |_| true);
        folds.toggle("other", true);
        folds.look(&Place::new("other", "branch"), |_| true);
        assert!(!folds.is_folded("other", true));
    }
}
