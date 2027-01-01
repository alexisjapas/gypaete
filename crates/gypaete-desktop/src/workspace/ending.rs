//! How a worktree comes to its end: ready to be merged, merged, or removed
//! with git itself, and how it goes then, with its tabs.

use gpui::{ClickEvent, Context, Div, ElementId, Stateful, Window, div, prelude::*};
use gypaete_client::{
    AgentInfo, Readiness, Review, ReviewStep, SessionId, SessionInfo, WorktreeInfo,
};

use super::look::{
    BEING_REVIEWED, Look, MERGE, MERGES_ONCE_REVIEWED, REVIEW, Tip, small, touched,
    under_the_pointer,
};
use super::repositories::Removing;
use super::{Said, Workspace};
use crate::drawn::Named as _;
use crate::marks;
use crate::menu::{self, Action};
use crate::places::{self, Place};
use crate::review;
use crate::status::{self, Mark};
use crate::theme::Words;
use crate::zoom::px;

/// How a worktree came to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Its work is ready to be merged.
    Ready,
    /// The main working tree has its work, whoever merged it, and nobody is
    /// seen at work there.
    Merged,
    /// It was removed with git itself: only its tabs are left.
    Removed,
}

impl End {
    /// What is said of the worktree, in a word.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Ready => "ready to merge",
            Self::Merged => "merged",
            Self::Removed => "removed",
        }
    }
}

impl Workspace {
    /// How a worktree came to its end, if it did and no agent works there
    /// or waits for the user.
    pub(crate) fn end_of(&self, place: &Place) -> Option<End> {
        if !place.is_attached() {
            return None;
        }
        let end = match self.worktree(place) {
            Some(worktree) => {
                let readiness = worktree.readiness.as_ref();
                let is = |so: fn(&Readiness) -> bool| readiness.is_some_and(so);
                if is(Readiness::is_merged) || self.is_merged_by_git(place) {
                    // Nobody is to lose the folder they work in.
                    (!self.others_may_work_in(place)).then_some(End::Merged)
                } else {
                    is(Readiness::is_ready).then_some(End::Ready)
                }
            }
            None => self
                .removed_with_git
                .contains(place)
                .then_some(End::Removed),
        }?;
        // A reviewer at work holds nothing back: the question says that its
        // review is not over.
        let goes_on = self.sessions_of(place).any(|session| {
            !review::is_reviewer(session)
                && matches!(status::mark(session), Mark::Working | Mark::Waiting)
        });
        (!goes_on).then_some(end)
    }

    /// Asks whether to do away with a worktree that came to its end. Its
    /// changes are opened first when it is to be merged, and then what its
    /// agents said is read: each is shown instead when it was not. One that
    /// is merged already is asked about at once.
    pub(crate) fn ask_to_end(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.to_review(place) {
            self.open_review(place, window, cx);
            return;
        }
        if let Some(session) = self.to_read_first(place) {
            self.select(session, window, cx);
            return;
        }
        if self.end_of(place).is_none() || self.goes_by_pull_request(place, window, cx) {
            return;
        }
        let ending = Said::Ending {
            repository: place.repository.clone(),
            worktree: place.worktree.clone(),
            head: self.head_of(place),
            delete_branch: true,
        };
        self.say(ending, window, cx);
        if self.end_of(place) == Some(End::Ready) {
            let asked = vec![(place.clone(), self.head_of(place))];
            self.look_for_leaks(asked, window, cx);
        }
        // What was committed there since the last listing is noticed, and
        // takes the question back.
        let computer = self.computer_of(&place.repository);
        self.list_worktrees_of(computer, window, cx);
    }

    /// The commit a worktree has checked out, as far as the daemon said.
    pub(super) fn head_of(&self, place: &Place) -> String {
        self.worktree(place)
            .map(|worktree| worktree.head.clone())
            .unwrap_or_default()
    }

    /// Takes back the question about a worktree that came to its end when
    /// it goes on after all: an agent was given something to do, or it has
    /// changed since.
    pub(super) fn withdraw_what_goes_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.withdraw_what_is_merged(window, cx);
        self.withdraw_what_is_cleared(window, cx);
        let Some(Said::Ending {
            repository,
            worktree,
            head,
            ..
        }) = &self.said
        else {
            return;
        };
        let place = Place::new(repository, worktree);
        if self.end_of(&place).is_none() || self.head_of(&place) != *head {
            self.said = None;
            self.show_selection(window, cx);
        }
    }

    /// Does away with a worktree that came to its end: it is merged if it
    /// was not, and removed with its tabs and, with `delete_branch`, its
    /// branch. Only the tabs are closed when git
    /// does not have it any more.
    pub(super) fn end(
        &mut self,
        repository: String,
        worktree: String,
        head: String,
        delete_branch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.end_of(&Place::new(&repository, &worktree)) {
            Some(End::Ready)
                if !self.is_up_to_date(&Place::new(&repository, &worktree))
                    // GitHub puts it with what it has.
                    && !self.merges_by_pull_request(&repository) =>
            {
                self.merge_with_main(repository, worktree, head, delete_branch, window, cx);
            }
            Some(End::Ready) => {
                let how = Removing::Merge(head);
                self.remove_worktree(repository, worktree, how, delete_branch, window, cx);
            }
            Some(End::Merged) => {
                // A daemon that is older than this window does not tell.
                let place = Place::new(&repository, &worktree);
                let how = match self
                    .worktree(&place)
                    .and_then(|known| known.remains.as_ref())
                {
                    Some(_) => Removing::Finished(head),
                    None => Removing::Asked,
                };
                self.remove_worktree(repository, worktree, how, delete_branch, window, cx);
            }
            Some(End::Removed) => {
                let (active, inactive) = self.inside(&repository, &worktree);
                for session in active.iter().chain(&inactive) {
                    self.close(session, cx);
                }
                let place = Place::new(&repository, &worktree);
                self.bones.left(place, true);
            }
            None => {}
        }
    }

    /// What goes with a worktree when it is removed: the sessions there
    /// whose program runs, then the others.
    pub(crate) fn inside(
        &self,
        repository: &str,
        worktree: &str,
    ) -> (Vec<SessionId>, Vec<SessionId>) {
        let place = Place::new(repository, worktree);
        let directory = self.worktree(&place).map(|known| known.path.as_str());
        let (active, inactive): (Vec<&SessionInfo>, Vec<&SessionInfo>) =
            places::inside(&self.sessions, &place, directory)
                .partition(|session| !session.stopped && session.exit.is_none());
        let ids = |sessions: Vec<&SessionInfo>| {
            let sessions = sessions.into_iter();
            sessions.map(|session| session.id.clone()).collect()
        };
        (ids(active), ids(inactive))
    }

    /// The branch that can go with a worktree that came to its end: none
    /// when git does not have the worktree any more, or on no branch.
    pub(crate) fn branch_to_delete(&self, place: &Place) -> Option<&str> {
        if self.end_of(place)? == End::Removed {
            return None;
        }
        let branch = self.worktree(place)?.branch.as_str();
        (!branch.is_empty()).then_some(branch)
    }

    /// The review of the commit that is ready in a worktree, if it has one.
    pub(super) fn review_of(&self, place: &Place) -> Option<&Review> {
        self.worktree(place)?.readiness.as_ref()?.review.as_ref()
    }

    /// Whether "Merge" waits for the review of a worktree, as something makes
    /// it go on (ADR 0064).
    pub(crate) fn review_at_work(&self, place: &Place) -> bool {
        let Some(review) = self.review_of(place) else {
            return false;
        };
        let tabs: Vec<&SessionInfo> = self.sessions_of(place).collect();
        review::at_work(review, &tabs)
    }

    /// Whether the user agreed to merge a worktree once it is reviewed, at
    /// the commit it has.
    pub(crate) fn merges_once_reviewed(&self, place: &Place) -> bool {
        let head = self.head_of(place);
        self.review_of(place)
            .is_some_and(|review| !head.is_empty() && review.once_reviewed == head)
    }

    /// What the menu of the line of a worktree offers: what
    /// [`menu::of_worktree`] says and, while "Merge" waits for its review
    /// (ADR 0064), to merge without waiting and to merge once reviewed. One
    /// that is merged by pull request has that to show instead (ADR 0065).
    pub(crate) fn actions_of_worktree(
        &self,
        worktree: &WorktreeInfo,
        agents: &[AgentInfo],
    ) -> Vec<Action> {
        let mut actions = menu::of_worktree(worktree, agents);
        let place = Place::of_worktree(worktree);
        if worktree.by_pull_request {
            if self.held_pull(&place).is_some() {
                let at = (actions.iter())
                    .position(|action| matches!(action, Action::MarkReady { .. }))
                    .unwrap_or(actions.len());
                actions.insert(at, Action::ShowPullRequest(place));
            }
            return actions;
        }
        let waits = self.end_of(&place) == Some(End::Ready)
            && self.review_at_work(&place)
            && !self.is_being_merged(&place)
            && !self.is_merging(&place.repository);
        if !waits {
            return actions;
        }
        let mut offered = vec![Action::MergeWithoutWaiting(place.clone())];
        // Once its points are with its author, the commit is to change.
        let reads = self
            .review_of(&place)
            .is_some_and(|review| review.step == ReviewStep::Running);
        // One that asks something is not merged by itself.
        let agreed = self.merges_once_reviewed(&place);
        if reads && (agreed || self.waits_for_an_answer(&place).is_none()) {
            offered.push(Action::MergeOnceReviewed { on: !agreed, place });
        }
        let at = (actions.iter())
            .position(|action| matches!(action, Action::MarkReady { .. }))
            .unwrap_or(actions.len());
        actions.splice(at..at, offered);
        actions
    }

    /// What takes the place of "Merge" while the review goes on: a quiet
    /// mark that says so, and leads to the tab of the reviewer.
    fn being_reviewed(
        &self,
        mark: Stateful<Div>,
        place: &Place,
        selected: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let color = if selected {
            colors.dim_on_accent
        } else {
            colors.dim
        };
        let reviewer = self
            .review_of(place)
            .and_then(|review| review.session.clone());
        let (words, tip) = if self.pull_step(place).is_some() {
            (
                BEING_REVIEWED,
                "A second agent reads it before it goes to GitHub. You are told when it is done; \
                 the menu shows the pull request without waiting",
            )
        } else if self.merges_once_reviewed(place) && self.waits_for_an_answer(place).is_none() {
            (
                MERGES_ONCE_REVIEWED,
                "A second agent reads it. It is merged by itself once that ends well, \
                 through the check; you are told otherwise",
            )
        } else {
            (
                BEING_REVIEWED,
                "A second agent reads it. You are told when it is done; the menu merges \
                 without waiting",
            )
        };
        let ground = if selected {
            under_the_pointer(selected, &colors).0
        } else {
            touched(&colors)
        };
        mark.relative()
            .flex_shrink_0()
            .h(px(20.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .cursor_pointer()
            .px(px(7.))
            .text_color(color)
            .hover(move |style| style.bg(ground))
            .tooltip(Tip::of(tip.to_owned(), look))
            // The reviewer is shown rather than the question.
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if let Some(reviewer) = reviewer.clone() {
                    this.select(reviewer, window, cx);
                }
            }))
            .child(small(words).ours())
    }

    /// What a place that came to its end offers: to read what its agent
    /// said last and, once that was read, to do away with it. `selected` is
    /// whether it is on the line that is shown, `part` what the tests call it.
    pub(super) fn end_button(
        &self,
        id: impl Into<ElementId>,
        part: String,
        place: &Place,
        selected: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let end = self.end_of(place)?;
        // What is being merged goes by itself, and nothing else is merged
        // meanwhile.
        if self.is_being_merged(place) {
            return None;
        }
        let waits = self.is_merging(&place.repository);
        // In words while there is something to go through first, and a bin
        // where nothing is left but to throw away.
        let words = if self.to_review(place) {
            Some((
                REVIEW,
                "Send or drop the comments on its changes, then merge",
            ))
        } else if self.to_read_first(place).is_some() {
            Some((REVIEW, "Read what the agent said last, then close its tabs"))
        } else if end == End::Ready && waits {
            return None;
        } else if end == End::Ready && self.review_at_work(place) {
            let mark = div()
                .id(id)
                .named(&self.drawn, || format!("{part} being reviewed"));
            return Some(self.being_reviewed(mark, place, selected, look, cx));
        } else if end == End::Ready {
            Some(match self.pull_step(place) {
                Some(step) => (step.label(), step.tip()),
                None if self.waits_for_an_answer(place).is_some() => {
                    (MERGE, "Its agent has not had your answer: merge it without")
                }
                None => (MERGE, "Ready: merge it and remove this worktree"),
            })
        } else {
            None
        };
        let colors = look.colors;
        let color = if selected {
            colors.on_accent
        } else {
            colors.text
        };
        let ended = place.clone();
        let button = div()
            .id(id)
            .named(&self.drawn, || part)
            .relative()
            .flex_shrink_0()
            .h(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                // The line under the button is not what was clicked.
                cx.stop_propagation();
                this.ask_to_end(&ended, window, cx);
            }));
        Some(if let Some((words, tip)) = words {
            let (ground, written) = under_the_pointer(selected, &colors);
            button
                .px(px(7.))
                .border_1()
                // That of the words: it is seen on the line that is shown too.
                .border_color(color)
                .text_color(color)
                .hover(move |style| style.bg(ground).text_color(written))
                .tooltip(Tip::of(tip.to_owned(), look))
                .child(small(words).ours())
        } else {
            let tip = match end {
                End::Ready | End::Merged => "Merged: remove this worktree",
                End::Removed => "Removed: close its tabs",
            };
            let ground = if selected {
                under_the_pointer(selected, &colors).0
            } else {
                touched(&colors)
            };
            button
                .w(px(20.))
                .hover(move |style| style.bg(ground))
                .tooltip(Tip::of(tip.to_owned(), look))
                .child(marks::bin(color))
        })
    }
}
