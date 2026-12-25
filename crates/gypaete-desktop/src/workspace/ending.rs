//! How a worktree comes to its end: ready to be merged, merged, or removed
//! with git itself, and how it goes then, with its tabs.

use gpui::{ClickEvent, Context, Div, ElementId, Stateful, Window, div, prelude::*, px};
use gypaete_client::{SessionId, SessionInfo};

use super::look::{Look, MERGE, REVIEW, Tip, small, touched, under_the_pointer};
use super::{Said, Workspace};
use crate::drawn::Named as _;
use crate::marks;
use crate::places::{self, Place};
use crate::review;
use crate::status::{self, Mark};
use crate::theme::Words;

/// How a worktree came to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Its work is ready to be merged.
    Ready,
    /// Its work was said to be ready, and the main working tree has it.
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
                let readiness = worktree.readiness.as_ref()?;
                if readiness.is_merged() {
                    Some(End::Merged)
                } else {
                    readiness.is_ready().then_some(End::Ready)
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
        if self.end_of(place).is_none() {
            return;
        }
        let ending = Said::Ending {
            repository: place.repository.clone(),
            worktree: place.worktree.clone(),
            head: self.head_of(place),
            delete_branch: true,
        };
        self.say(ending, window, cx);
        // What was committed there since the last listing is noticed, and
        // takes the question back.
        self.list_worktrees(window, cx);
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
            Some(End::Ready) if !self.is_up_to_date(&Place::new(&repository, &worktree)) => {
                self.merge_with_main(repository, worktree, head, delete_branch, window, cx);
            }
            Some(End::Ready) => {
                let merge = Some(head);
                self.remove_worktree(repository, worktree, merge, delete_branch, window, cx);
            }
            Some(End::Merged) => {
                self.remove_worktree(repository, worktree, None, delete_branch, window, cx);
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
        } else if end == End::Ready {
            Some((MERGE, "Ready: merge it and remove this worktree"))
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
