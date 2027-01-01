//! What is not committed, committed from the changes with a message of the
//! user (ADR 0060): all the files listed under its heading, as they are on
//! the disk, once no agent of the place is at work.

use gpui::{
    AnyElement, ClickEvent, Context, Entity, Focusable as _, Subscription, Task, Window, div,
    prelude::*,
};
use gypaete_client::CommitChanges;

use super::super::super::Workspace;
use super::super::super::look::{Tip, button, small};
use super::{ReviewView, Row};
use crate::drawn::Named as _;
use crate::places;
use crate::status;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::zoom::px;
use crate::{describe, too_old};

const HINT: &str = "What these changes do";

/// The box of the message, and what became of the last commit.
#[derive(Default)]
pub(super) struct Commit {
    text: Option<Entity<TextBox>>,
    /// Taken once the box was drawn in a window.
    subscription: Option<Subscription>,
    /// Why nothing can be committed now, as the window knows it.
    hindrance: Option<String>,
    committing: Option<Task<()>>,
    refused: Option<String>,
    /// The box had the keys when the page was last drawn.
    typing: bool,
}

impl Commit {
    /// The box, when it has the keys.
    pub(super) fn typed_into(&self) -> Option<&Entity<TextBox>> {
        self.text.as_ref().filter(|_| self.typing)
    }
}

impl Workspace {
    /// Why what is not committed in the place that is shown cannot be
    /// committed now: one of its agents is not at rest.
    pub(in crate::workspace) fn commit_hindrance(&self) -> Option<String> {
        let tab = places::tabs(&self.sessions, &self.place).find(|tab| {
            !tab.agent.is_empty() && !tab.stopped && tab.exit.is_none() && !tab.is_at_rest()
        })?;
        let why = match tab.status {
            gypaete_client::Status::Waiting => "waits for an answer",
            gypaete_client::Status::None => "has not said yet that it is there",
            _ => "is at work",
        };
        Some(format!(
            "{} {why}: this can be committed once it is done",
            status::label(tab)
        ))
    }
}

impl ReviewView {
    /// Takes what the window knows of the agents of the place.
    pub(in crate::workspace) fn hold_commits(&mut self, hindrance: Option<String>) {
        self.commit.hindrance = hindrance;
    }

    /// The box, made the first time it is needed, and listened to once
    /// there is a window.
    pub(super) fn prepare_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inks = self.inks();
        let text = self
            .commit
            .text
            .get_or_insert_with(|| cx.new(|cx| TextBox::new("", HINT, inks, cx)))
            .clone();
        if self.commit.subscription.is_none() {
            let subscription =
                cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                    TextBoxEvent::Changed => {
                        this.remeasure_section();
                        cx.notify();
                    }
                    TextBoxEvent::Done => this.commit(window, cx),
                    TextBoxEvent::Cancelled => window.focus(&this.focus_handle, cx),
                });
            self.commit.subscription = Some(subscription);
        }
        self.commit.typing = text.focus_handle(cx).is_focused(window);
    }

    /// The heading of what is not committed takes another height.
    fn remeasure_section(&mut self) {
        let is_it = |row: &Row| matches!(row, Row::Section { uncommitted: true });
        if let Some(at) = self.changes.rows().iter().position(is_it) {
            self.rows.remeasure_items(at..at + 1);
        }
    }

    /// The paths of what is not committed, as they were listed: both names
    /// of one that was renamed.
    fn uncommitted_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        for file in self.changes.files.iter().map(|file| &file.file) {
            if file.uncommitted {
                if !file.old_path.is_empty() {
                    paths.push(file.old_path.clone());
                }
                paths.push(file.path.clone());
            }
        }
        paths
    }

    fn can_commit(&self, cx: &Context<Self>) -> bool {
        let written = self.commit.text.as_ref();
        let written = written.is_some_and(|text| !text.read(cx).text().trim().is_empty());
        written
            && self.commit.hindrance.is_none()
            && self.commit.committing.is_none()
            && self.client.is_some()
            && !self.uncommitted_paths().is_empty()
    }

    /// Commits all that is listed as not committed, with what is written.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            return;
        }
        let (Some(client), Some(text)) = (self.client.clone(), self.commit.text.clone()) else {
            return;
        };
        let commit = CommitChanges {
            repository: self.place.repository.clone(),
            name: self.place.worktree.clone(),
            head: self.changes.told.head.clone(),
            paths: self.uncommitted_paths(),
            message: text.read(cx).text().to_owned(),
        };
        self.commit.refused = None;
        let committing = cx.background_spawn(async move { client.commit_changes(commit) });
        self.commit.committing = Some(cx.spawn_in(window, async move |this, cx| {
            let done = committing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commit.committing = None;
                match done {
                    Ok(()) => {
                        // A new box, empty, for what comes next.
                        this.commit.text = None;
                        this.commit.subscription = None;
                        window.focus(&this.focus_handle, cx);
                        this.refresh(cx);
                    }
                    Err(error) if error.is_unsupported() => {
                        this.commit.refused = Some(too_old(
                            &error,
                            "the daemon that runs is older than this window: restart it",
                        ));
                    }
                    Err(error) => this.commit.refused = Some(describe(&error)),
                }
                this.remeasure_section();
                cx.notify();
            });
        }));
        self.remeasure_section();
        cx.notify();
    }

    /// The box and its button, under the heading of what is not committed.
    pub(super) fn commit_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.commit.text.clone()?;
        let look = self.look;
        let colors = look.colors;
        let inks = self.inks();
        text.update(cx, |text, _| text.fit(inks));
        let can_commit = self.can_commit(cx);
        let said = if self.commit.committing.is_some() {
            "Committing…".to_owned()
        } else if let Some(refused) = &self.commit.refused {
            format!("Not committed: {refused}")
        } else if let Some(hindrance) = &self.commit.hindrance {
            hindrance.clone()
        } else {
            "All the files below, as they are on the disk. Enter commits, Shift+Enter starts \
             another line"
                .to_owned()
        };
        let commit = button("commit-changes", "Commit", can_commit, look)
            .named(&self.drawn, || "commit-changes".to_owned())
            .relative()
            .py(px(2.))
            .flex_shrink_0()
            .map(|button| {
                if can_commit {
                    button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.commit(window, cx);
                    }))
                } else {
                    let button = button.opacity(0.5).cursor_default();
                    match &self.commit.hindrance {
                        Some(hindrance) => button.tooltip(Tip::of(hindrance.clone(), look)),
                        None => button,
                    }
                }
            });
        Some(
            div()
                .max_w(px(760.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("commit-message")
                                .named(&self.drawn, || "commit-message".to_owned())
                                .flex_1()
                                .min_w_0()
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(colors.line)
                                .bg(colors.raised)
                                .child(text),
                        )
                        .child(commit),
                )
                .child(small(said).text_color(if self.commit.refused.is_some() {
                    colors.removed
                } else {
                    colors.dim
                }))
                .into_any_element(),
        )
    }
}
