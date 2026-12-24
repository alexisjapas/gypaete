//! The changes of a place, to the right of its terminals or in the place of
//! them (ADR 0036), and what they have to do with the end of a worktree: it is
//! merged once its changes were opened and the last words of its agent were
//! seen (ADR 0032).

mod beside;
mod send;
mod view;

use std::collections::HashMap;

use gpui::{
    AnyElement, ClickEvent, Context, Entity, FocusHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use gypaete_client::SessionInfo;

use self::beside::Beside;
pub(crate) use self::beside::ReviewEdge;
use self::send::Sent;
use self::view::{ReviewEvent, ReviewView};
use super::look::{Ground, Look, Tip, button, mark_color, small, tab_face, tab_label};
use super::{End, Workspace};
use crate::comments::Comment;
use crate::drawn::Named as _;
use crate::places::{self, Place};
use crate::status::{self, Mark};

/// What the tab of the changes is called.
const CHANGES: &str = "Changes";

/// The changes the window shows, or showed last.
#[derive(Default)]
pub(super) struct Reviews {
    /// Those of the place that was reviewed last: they are as they were
    /// left when they are returned to.
    last: Option<(Entity<ReviewView>, Place, Subscription)>,
    /// They are shown where their place is.
    open: bool,
    /// How they share the window with the terminals.
    pub(super) beside: Beside,
    /// The commit whose changes were opened, by worktree.
    pub(super) reviewed: HashMap<Place, String>,
    /// The comments that no agent took in yet.
    pub(super) comments: HashMap<Place, Vec<Comment>>,
    /// Those that were handed to an agent last.
    sent: Option<Sent>,
}

impl Reviews {
    pub(super) fn new(
        reviewed: HashMap<Place, String>,
        comments: HashMap<Place, Vec<Comment>>,
        share: Option<f32>,
    ) -> Self {
        Self {
            beside: Beside::new(share),
            reviewed,
            comments,
            ..Self::default()
        }
    }

    /// Leaves the window to the terminals. They are beside them the next
    /// time.
    pub(super) fn close(&mut self) {
        self.open = false;
        self.beside.reset();
    }

    /// Lets a terminal be seen: the changes stay where there is room for
    /// both.
    pub(super) fn make_way(&mut self) {
        self.beside.reset();
        if self.beside.is_whole() {
            self.open = false;
        }
    }
}

impl Workspace {
    /// The changes that are shown, if they are.
    pub(crate) fn review(&self) -> Option<&Entity<ReviewView>> {
        let (view, place, _) = self.reviews.last.as_ref()?;
        let shown = self.reviews.open && *place == self.place && !self.in_settings;
        shown.then_some(view)
    }

    /// Whether something else is in the place of the terminals.
    pub(crate) fn is_covered(&self) -> bool {
        self.in_settings || self.is_review_whole()
    }

    /// Whether a place has changes that can be shown: git is there.
    pub(super) fn can_be_reviewed(&self, place: &Place) -> bool {
        !place.is_loose() && self.worktree(place).is_some_and(|known| !known.missing)
    }

    /// Shows the changes of a place: beside its terminals, which keep the
    /// keys, where there is room for both.
    pub(crate) fn open_review(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_there = self.review().is_some() && self.place == *place;
        if !self.can_be_reviewed(place) {
            return;
        }
        if self.place != *place {
            self.select_place(place.clone(), window, cx);
        }
        if !was_there {
            self.reviews.beside.reset();
        }
        self.in_settings = false;
        self.reviews.open = true;
        self.reviews.beside.has_keys = self.shown_view().is_none();
        match &self.reviews.last {
            // As it was left, and with what changed since.
            Some((view, last, _)) if last == place => {
                view.update(cx, |view, cx| view.refresh(cx));
            }
            _ => {
                let look = self.look(window, cx);
                let (client, font) = (self.client.clone(), self.font_family.clone());
                let (place, drawn) = (place.clone(), self.drawn.clone());
                let of = place.clone();
                let comments = self.reviews.comments.get(&place).cloned();
                let view = cx.new(|cx| {
                    let mut view = ReviewView::new(of, client, font, look, drawn, cx);
                    view.set_comments(comments.unwrap_or_default(), cx);
                    view
                });
                // What is being written elsewhere is kept with the rest.
                if let Some((last, ..)) = &self.reviews.last {
                    last.clone().update(cx, |last, cx| last.keep(cx));
                    self.note_comments(cx);
                }
                let subscription =
                    cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
                        ReviewEvent::Left => this.close_review(window, cx),
                        ReviewEvent::Spread => this.spread_review(window, cx),
                        ReviewEvent::Commented => {
                            this.note_comments(cx);
                            cx.notify();
                        }
                        ReviewEvent::Send => this.send_to_the_only_one(cx),
                    });
                self.reviews.last = Some((view, place, subscription));
            }
        }
        self.show_selection(window, cx);
    }

    /// Leaves the changes for the terminals alone.
    pub(super) fn close_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reviews.close();
        self.show_selection(window, cx);
    }

    /// Opens the changes of the place that is shown, or closes them.
    pub(crate) fn toggle_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review().is_some() {
            self.close_review(window, cx);
        } else {
            self.open_review(&self.place.clone(), window, cx);
        }
    }

    /// Something changed in a worktree: that of the changes that are shown,
    /// perhaps. Those that are not shown are read again when they are.
    pub(super) fn refresh_review(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.review() {
            view.clone().update(cx, |view, cx| view.refresh(cx));
        }
    }

    /// Goes on with another connection to the daemon.
    pub(super) fn reconnect_review(&mut self, cx: &mut Context<Self>) {
        if let (Some((view, ..)), Some(client)) = (&self.reviews.last, &self.client) {
            let client = client.clone();
            view.update(cx, |view, cx| view.reconnect(client, cx));
        }
    }

    /// Lets go of what is about worktrees that are gone.
    pub(super) fn forget_reviews(&mut self) {
        let is_there = |place: &Place| {
            let mut places = self.worktrees.iter().map(Place::of_worktree);
            places.any(|known| known == *place)
        };
        self.reviews.comments = std::mem::take(&mut self.reviews.comments)
            .into_iter()
            .filter(|(place, _)| is_there(place))
            .collect();
        let is_gone = matches!(&self.reviews.last, Some((_, place, _)) if !is_there(place));
        self.reviews.reviewed = std::mem::take(&mut self.reviews.reviewed)
            .into_iter()
            .filter(|(place, _)| is_there(place))
            .collect();
        if is_gone {
            self.reviews.last = None;
            self.reviews.open = false;
        }
    }

    /// What has the keys in the changes, when the keys are for them.
    pub(super) fn focus_of_review(&self, cx: &Context<Self>) -> Option<FocusHandle> {
        let view = self.review().filter(|_| self.keys_are_for_review())?;
        Some(view.read(cx).focus(cx))
    }

    /// Whether the changes of a worktree that is ready are to be opened
    /// before it is merged: they never were, or not since its last commit,
    /// or there are comments on them that no agent was handed.
    pub(crate) fn to_review(&self, place: &Place) -> bool {
        self.end_of(place) == Some(End::Ready) && self.is_unreviewed(place)
    }

    /// Whether the last commit of a place was never opened, or has comments
    /// that no agent was handed.
    pub(crate) fn is_unreviewed(&self, place: &Place) -> bool {
        self.reviews.comments.contains_key(place)
            || self.reviews.reviewed.get(place) != Some(&self.head_of(place))
    }

    /// Notes that the changes on the screen were opened, in the window the
    /// user works in. A daemon that cannot tell them has nothing more to
    /// show: the worktree can be merged all the same.
    pub(super) fn note_what_is_reviewed(&mut self, window: &Window, cx: &Context<Self>) {
        if !window.is_window_active() || !self.place.is_attached() {
            return;
        }
        let Some(view) = self.review().map(|view| view.read(cx)) else {
            return;
        };
        let Some(shown) = view.shown() else {
            return;
        };
        let head = if view.refused.is_some() {
            self.head_of(&self.place)
        } else {
            shown.to_owned()
        };
        self.reviews.reviewed.insert(self.place.clone(), head);
    }

    // --------------------------------------------------------------- Drawing

    /// Whether the changes have a tab where the window is.
    pub(super) fn has_changes_tab(&self) -> bool {
        // Nothing changed where worktrees are put together, until an agent
        // repairs there.
        let merge = self.merge_at(&self.place);
        if merge.is_some_and(|merge| merge.agent.is_none() && merge.repairs == 0) {
            return false;
        }
        self.can_be_reviewed(&self.place) && self.client.is_some()
    }

    /// The tab of the changes, before those of the sessions: it is there in
    /// every place that git knows.
    pub(super) fn changes_tab(
        &self,
        narrow: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.has_changes_tab() {
            return None;
        }
        let colors = look.colors;
        let shown = self.is_review_whole();
        let mut ground = Ground::of(shown, false, &colors);
        if self.review().is_some() {
            // As a tab that shares the screen with the one that has the keys.
            ground.border = colors.accent;
        }
        Some(
            div()
                .id("changes-tab")
                .named(&self.drawn, || "changes".to_owned())
                .group("changes-tab")
                .flex_shrink_0()
                .h_full()
                .px(px(2.))
                .flex()
                .items_center()
                .cursor_pointer()
                .tooltip(Tip::of(
                    "What changed here, file by file (Ctrl+Shift+D)".to_owned(),
                    look,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_review(window, cx);
                }))
                .child(
                    tab_face(&ground, narrow, look)
                        .when(!shown, |face| {
                            face.group_hover("changes-tab", move |style| {
                                style.border_color(colors.accent.opacity(0.45))
                            })
                        })
                        .child(tab_label(CHANGES.into(), shown)),
                ),
        )
    }

    /// The changes with what goes with them, where they are open.
    pub(super) fn review_page(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.review()?.clone();
        let beside = &self.reviews.beside;
        view.update(cx, |view, _| {
            view.fit(look, beside.width(), beside.extent())
        });
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .children(self.last_words(look, cx))
                .child(div().flex_1().min_h_0().child(view))
                .children(self.comments_bar(look, cx))
                .children(self.remote_bar(look, cx))
                .into_any_element(),
        )
    }

    /// The agent whose words go with the changes: the one that is still to
    /// be read, or else the one that said something last.
    fn who_speaks(&self) -> Option<&SessionInfo> {
        if let Some(session) = self.to_read(&self.place) {
            return self.session(&session);
        }
        places::tabs(&self.sessions, &self.place)
            .filter(|tab| {
                matches!(
                    status::mark(tab),
                    Mark::Idle | Mark::Working | Mark::Waiting | Mark::Done
                )
            })
            .max_by_key(|tab| tab.status_unix_ms)
    }

    /// What the agent of the place said last, over its changes, with what
    /// leads to all of it.
    fn last_words(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = look.colors;
        let tab = self.who_speaks()?;
        // Its terminal says it, next to the changes.
        let on_screen =
            self.selected() == Some(&tab.id) || self.panes().iter().any(|pane| pane.id == tab.id);
        if on_screen && !self.is_review_whole() {
            return None;
        }
        let words = status::badge(tab)?.text;
        let unread = self.to_read(&self.place).as_ref() == Some(&tab.id);
        let to_it = if unread {
            "Read its message"
        } else {
            "Go to its tab"
        };
        let session = tab.id.clone();
        Some(
            div()
                .flex_shrink_0()
                .px(px(18.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .bg(colors.raised)
                .border_b_1()
                .border_color(colors.line)
                .child(self.mark(
                    status::mark(tab),
                    mark_color(status::mark(tab), &colors, colors.dim),
                    look,
                ))
                .child(
                    small(status::label_without_sign(tab).to_owned())
                        .flex_shrink_0()
                        .max_w(px(210.))
                        .truncate(),
                )
                .child(
                    div()
                        .id("last-words")
                        .flex_1()
                        .min_w_0()
                        .tooltip(Tip::of(words.clone(), look))
                        .child(
                            small(SharedString::from(words))
                                .truncate()
                                .text_color(colors.dim),
                        ),
                )
                .child(
                    button("to-the-agent", to_it, unread, look)
                        .named(&self.drawn, || "to-the-agent".to_owned())
                        .relative()
                        .py(px(2.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select(session.clone(), window, cx);
                        })),
                )
                .into_any_element(),
        )
    }
}
