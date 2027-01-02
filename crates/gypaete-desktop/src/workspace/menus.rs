//! The menus that open on a line of the list or on a button, and what is
//! done when something is chosen in one.

use gpui::{
    AnyElement, ClickEvent, Context, Div, MouseDownEvent, Pixels, Point, Stateful, Window,
    anchored, deferred, div, prelude::*,
};
use gypaete_client::QuestionChange;

use super::look::{Look, small};
use super::remotes::Exchange;
use super::{Menu, Said, Workspace};
use crate::menu::{Action, Runs};
use crate::task_prompt::RenamePrompt;
use crate::theme::Words;
use crate::zoom::px;

impl Workspace {
    /// Opens a menu where a line of the list, or a tab, was clicked.
    pub(super) fn open_menu(
        &mut self,
        at: Point<Pixels>,
        actions: Vec<Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if actions.is_empty() {
            return;
        }
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.said = None;
        self.menu = Some(Menu {
            at,
            actions,
            choice: None,
        });
        // The next key closes it, and is not for the terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Does what was chosen in a menu. What takes something away that
    /// cannot be brought back is asked first.
    pub(crate) fn choose(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        // What is shown has the keys again, unless what follows takes them.
        self.show_selection(window, cx);
        match action {
            Action::NewTab { place, runs } => self.open_tab(&place, &runs, window, cx),
            Action::NewWorktree { repository, runs } => {
                self.ask_for_worktree(repository, runs, window, cx);
            }
            Action::ShowChanges(place) => self.open_review(&place, window, cx),
            Action::GiveAnswer {
                question, session, ..
            } => self.send_answer(question, Some(session), window, cx),
            Action::PutAway(id) => {
                self.change_question(id, QuestionChange::PutAway, window, cx);
            }
            Action::BringBack(id) => {
                self.change_question(id, QuestionChange::BringBack, window, cx);
            }
            Action::Push { place, .. } => self.exchange(place, Exchange::Push, window, cx),
            Action::Pull { place, .. } => self.exchange(place, Exchange::Pull, window, cx),
            Action::JoinMain {
                place, computer, ..
            } => self.join_main(place, computer, window, cx),
            Action::Fetch(place) => self.exchange(place, Exchange::Fetch, window, cx),
            Action::NewTask { repository } => self.ask_for_task(Some(repository), window, cx),
            Action::MarkReady {
                name,
                repository,
                path,
                ready,
            } => {
                self.mark_ready(name, repository, path, ready, window, cx);
            }
            Action::AskToUpdate {
                repository,
                worktree,
            } => self.ask_to_update(repository, worktree, window, cx),
            Action::LeaveOut {
                repository,
                worktree,
            } => self.leave_out(repository, worktree, window, cx),
            Action::RenameBranch {
                repository,
                worktree,
                branch,
            } => {
                self.prompt = None;
                self.naming = None;
                self.said = None;
                self.renaming = Some(RenamePrompt::new(&repository, &worktree, &branch));
                // What is typed is for the prompt, not for the terminal.
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            Action::OwnPage(session) => self.put_apart(session, window, cx),
            Action::ClosePage(session) => self.ask_to_close_page(&session, window, cx),
            Action::CloseSession(session) => self.ask_to_close(session, window, cx),
            Action::MergeWithoutWaiting(place) => self.ask_to_end(&place, window, cx),
            Action::MergeOnceReviewed { place, on } => self.agree_ahead(&place, on, window, cx),
            Action::RemoveWorktree {
                repository,
                worktree,
            } => {
                self.ask_to_remove(repository, worktree, window, cx);
            }
            Action::FindRepository { repository } => {
                self.ask_for_location(repository, window, cx);
            }
            Action::ForgetRepository { repository } => {
                self.say(Said::Forgetting { repository }, window, cx);
            }
            Action::ForgetComputer(name) => self.say(Said::ForgettingComputer(name), window, cx),
            Action::RemoveVoice { name, title } => {
                self.say(Said::RemovingVoice { name, title }, window, cx);
            }
            Action::ForgetCorrection(None) => {
                self.say(Said::ForgettingCorrections, window, cx);
            }
            Action::ForgetCorrection(wrong) => self.forget_corrections(wrong, window, cx),
            Action::DisconnectComputer { name, disconnected } => {
                self.disconnect_other_computer(name, disconnected, window, cx);
            }
            Action::SetReview { repository, on } => self.set_review(repository, on, window, cx),
            Action::ShowPullRequest(place) => self.show_pull_request(&place, window, cx),
            Action::SetPullRequests { repository, on } => {
                self.set_pull_requests(repository, on, window, cx);
            }
            Action::NewVersion { repository } => self.show_new_version(&repository, window, cx),
            Action::SetLeaks { repository, on } => self.set_leaks(repository, on, window, cx),
            Action::Switch {
                session,
                conversation,
            } => self.switch_session(&session, conversation, window, cx),
        }
    }

    /// The keys that do what a menu offers. They are for what is shown: a
    /// menu of something else does not have them.
    fn keys_of(&self, action: &Action) -> Option<&'static str> {
        match action {
            Action::NewTab {
                place,
                runs: Runs::Terminal,
            } if *place == self.place => Some("Ctrl+Shift+T"),
            Action::NewTask { repository } if *repository == self.place.repository => {
                Some("Ctrl+Shift+N")
            }
            Action::ShowChanges(place) if *place == self.place && self.review().is_none() => {
                Some("Ctrl+Shift+D")
            }
            // It closes what is on the side while that has the keys.
            Action::CloseSession(tab)
                if self.selected() == Some(tab) && !self.keys_are_for_side() =>
            {
                Some("Ctrl+Shift+W")
            }
            _ => None,
        }
    }

    /// The menu that is open, kept inside the window.
    pub(super) fn open_menu_box(
        &self,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        // What is chosen for a proposal is under its button.
        let menu = self.menu.as_ref().filter(|menu| menu.choice.is_none())?;
        // Zoomed, the window can be smaller than the menu.
        let around = px(4.);
        let room = window.viewport_size();
        let mut items = menu_box(look, cx)
            .max_w(room.width - around * 2.)
            .max_h(room.height - around * 2.)
            .overflow_y_scroll();
        for (index, action) in menu.actions.iter().enumerate() {
            if index > 0 && action.is_apart_from(&menu.actions[index - 1]) {
                items = items.child(
                    div()
                        .flex_shrink_0()
                        .my(px(4.))
                        .border_t_1()
                        .border_color(colors.line),
                );
            }
            let to_do = action.clone();
            let color = if action.takes_away() {
                colors.failed
            } else {
                colors.text
            };
            items = items.child(
                div()
                    .id(("menu-item", index))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(28.))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .text_color(color)
                    .cursor_pointer()
                    .hover(move |style| style.bg(colors.accent).text_color(colors.on_accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.choose(to_do.clone(), window, cx);
                    }))
                    .child(action.said())
                    // Of the color of the line, which changes under the
                    // pointer.
                    .children(
                        self.keys_of(action)
                            .map(|keys| small(keys).min_w_0().truncate().opacity(0.7)),
                    ),
            );
        }
        let menu = deferred(
            anchored()
                .position(menu.at)
                .snap_to_window_with_margin(around)
                .child(items),
        );
        Some(menu.into_any_element())
    }
}

/// The box of a menu. A click elsewhere closes it.
pub(super) fn menu_box(look: Look, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let colors = look.colors;
    div()
        .id("menu")
        .occlude()
        .flex()
        .flex_col()
        .p(px(4.))
        .bg(colors.raised)
        .border_1()
        .border_color(colors.line)
        .rounded(px(8.))
        .shadow_lg()
        .ours()
        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
            this.menu = None;
            this.show_selection(window, cx);
            // The terminal keeps the focus it was just given, even
            // when the click is on nothing.
            window.prevent_default();
        }))
}
