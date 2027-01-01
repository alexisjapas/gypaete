//! What the user types in the window itself: the task an agent starts
//! with, the name of a new worktree and the new name of a branch.

use gpui::{ClickEvent, Context, Div, Pixels, SharedString, Window, div, prelude::*};
use gypaete_client::CreateSession;

use super::look::{Look, asked, button, chip, main_button, small};
use super::{Said, Workspace, session_to_create};
use crate::describe;
use crate::drawn::Named as _;
use crate::menu::Runs;
use crate::task_prompt::{
    self, Named, RenamePrompt, Task as AskedTask, TaskPrompt, Unfinished, WorktreePrompt,
};
use crate::theme::Words;
use crate::zoom::{Px, px};

/// How many characters of what is typed for a task fit there.
const PROMPT_CHARACTERS: usize = 44;

/// How high all the rest of the prompt for a worktree is, around what its
/// agent is asked.
const AROUND_A_REQUEST: Px = Px(270.);

impl Workspace {
    /// Opens the prompt for a task: a branch, in whose worktree a program
    /// is started. The repositories are asked for first, away from the UI
    /// thread. The prompt opens on `repository`, or else on that of what is
    /// being looked at.
    pub(crate) fn ask_for_task(
        &mut self,
        repository: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.asking || self.prompt.is_some() {
            return;
        }
        self.naming = None;
        self.renaming = None;
        self.asking = true;
        let listing = cx.background_spawn(async move { client.list_repositories() });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
                this.said = None;
                this.menu = None;
                match listed {
                    Ok(repositories) => {
                        let preferred = repository.unwrap_or_else(|| this.place.repository.clone());
                        this.prompt = Some(TaskPrompt::new(repositories, &preferred));
                        // What is typed is for the prompt, not for the
                        // terminal, however it is typed.
                        window.focus(&this.focus_handle, cx);
                    }
                    // A daemon older than this window, for one: said where
                    // the prompt would be, rather than nothing happening.
                    Err(error) => {
                        let refusal = Said::Refusal {
                            what: "The repositories cannot be listed".to_owned(),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts the task that is typed in the prompt, if it is one yet.
    fn submit_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.prompt.as_ref().and_then(TaskPrompt::task) {
            self.prompt = None;
            self.start_task(task, window, cx);
        }
    }

    /// Does what a key, or the button that stands for it, did to the prompt
    /// for the name of a new worktree.
    pub(super) fn named(&mut self, named: Named, window: &mut Window, cx: &mut Context<Self>) {
        let asked = match named {
            Named::Open => return,
            Named::Cancelled => None,
            Named::Asked(name) => Some(name),
        };
        // Not before the user could read all that its agent is asked.
        let prompt = self.naming.as_ref();
        if asked.is_some() && prompt.is_some_and(|prompt| prompt.shows_more()) {
            cx.notify();
            return;
        }
        if let (Some(prompt), Some(name)) = (self.naming.take(), asked)
            && self.can_start_for(&prompt.request, window, cx)
        {
            let program = prompt.program();
            let (repository, topic) = (prompt.repository, prompt.topic);
            self.new_worktree(repository, name, topic, &program, window, cx);
        }
        self.show_selection(window, cx);
    }

    /// Does what a key, or the button that stands for it, did to the prompt
    /// for another name.
    pub(super) fn renamed(&mut self, renamed: Named, window: &mut Window, cx: &mut Context<Self>) {
        let asked = match renamed {
            Named::Open => return,
            Named::Cancelled => None,
            Named::Asked(branch) => Some(branch),
        };
        if let (Some(prompt), Some(branch)) = (self.renaming.take(), asked) {
            self.rename_branch(&prompt, branch, window, cx);
        }
        self.show_selection(window, cx);
    }

    /// Starts what the prompt asked for. A task that cannot be started
    /// says why where its terminal would be.
    pub(super) fn start_task(
        &mut self,
        task: AskedTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let create = CreateSession {
            cwd: task.directory,
            worktree: Some(task.worktree),
            ..session_to_create(&task.program)
        };
        self.start(create, None, window, cx);
    }

    /// A task that is asked for: for which repository, and what is typed.
    pub(super) fn task_dialog(
        &self,
        prompt: &TaskPrompt,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let cancel = |words| {
            button("cancel", words, false, look)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)))
        };
        let Some(repository) = prompt.repository() else {
            let cancel = cancel("Close");
            let add = button("add", "Add a repository", true, look).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.dismiss(window, cx);
                    this.ask_for_repository(window, cx);
                },
            ));
            return Self::dialog_content(
                "No repository is known".to_owned(),
                div()
                    .text_color(colors.dim)
                    .child("A task has a worktree of its own, in a repository."),
                "Any key closes this",
                [Some(cancel), Some(add)],
                look,
            );
        };
        let cancel = cancel("Cancel");

        let choices = prompt.has_a_choice().then(|| {
            let mut choices = div().flex().flex_wrap().gap(px(6.));
            for (index, choice) in prompt.repositories().iter().enumerate() {
                let chosen = choice.name == repository.name;
                choices = choices.child(
                    chip(("repository", index), chosen, look)
                        .py(px(2.))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(prompt) = &mut this.prompt {
                                prompt.choose(index);
                                cx.notify();
                            }
                        }))
                        .theirs()
                        .child(SharedString::from(choice.name.clone())),
                );
            }
            choices
        });

        let line = self.typed(
            prompt.around_cursor(),
            "branch, then a command",
            false,
            look,
        );
        let hint = match prompt.unfinished() {
            Some(Unfinished::Quote) => "A quote is not closed.",
            Some(Unfinished::Backslash) => "Nothing follows the backslash.",
            // What a branch stands for: it is how an agent is started in a
            // worktree that exists, the main one included.
            None => "A branch that has a worktree is joined. Without a command, your shell starts.",
        };
        let keys = if prompt.has_a_choice() {
            "Enter starts it, Tab changes the repository"
        } else {
            "Enter starts it, Esc cancels"
        };
        let start = main_button("start", "Start", prompt.task().is_some(), false, look).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.submit_task(window, cx);
            }),
        );
        Self::dialog_content(
            format!("New task in {}", repository.name),
            asked(look)
                .children(choices)
                .child(line)
                .child(small(hint).text_color(colors.dim)),
            keys,
            [Some(cancel), Some(start)],
            look,
        )
    }

    /// The name that is asked for a new worktree, with the one that is
    /// proposed.
    pub(super) fn worktree_dialog(
        &self,
        prompt: &WorktreePrompt,
        height: Pixels,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let cancel = button("cancel", "Cancel", false, look)
            .named(&self.drawn, || "cancel".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let is_drawn = prompt.request_shown().bounds().size.height > px(0.);
        let is_all_shown = prompt.is_all_shown() || !is_drawn;
        if !is_drawn && !prompt.request.is_empty() {
            // Whether it has more than its box is known once it was drawn.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let words = if is_all_shown { "Create" } else { "Read on" };
        let create = button("create", words, true, look)
            .named(&self.drawn, || "create".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let name = this.naming.as_ref().map(|prompt| prompt.text().to_owned());
                this.named(name.map_or(Named::Open, Named::Asked), window, cx);
            }));
        let has_a_worktree = self.worktrees.iter().any(|known| {
            known.repository == prompt.repository
                && !known.branch.is_empty()
                && known.branch == prompt.text()
        });
        let hint = if prompt.text().is_empty() {
            "Without a name, Gypaete gives it one."
        } else if has_a_worktree {
            "This branch is checked out already: a tab is opened there."
        } else {
            "Its branch gets this name too. A branch that exists is checked out as it is."
        };
        let opens = match &prompt.runs {
            Runs::Terminal => "It opens with a terminal.".to_owned(),
            Runs::Agent { label, .. } => format!("It opens with {label}."),
        };
        Self::dialog_content(
            format!("New worktree in {}", prompt.repository),
            asked(look)
                .child(self.typed(
                    prompt.around_cursor(),
                    "name of the worktree",
                    prompt.is_untouched(),
                    look,
                ))
                .child(small(format!("{hint} {opens}")).text_color(look.colors.dim))
                .children(
                    (!prompt.request.is_empty()).then(|| self.request_box(prompt, height, look)),
                ),
            if is_all_shown {
                "Enter creates it, Esc cancels"
            } else {
                "Enter shows the rest, Esc cancels"
            },
            [Some(cancel), Some(create)],
            look,
        )
    }

    /// What an agent is asked as it starts: what is sent for the user is
    /// read by them first. It turns in its own box, so that the name and the
    /// buttons stay in sight.
    fn request_box(&self, prompt: &WorktreePrompt, height: Pixels, look: Look) -> Div {
        let colors = look.colors;
        let room = height - AROUND_A_REQUEST;
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(small("It is asked first:").text_color(colors.dim))
            .child(
                div()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.line)
                    // Apart from what is around the text, which would count as
                    // something that is left to show.
                    .child(
                        div()
                            .id("request")
                            .named(&self.drawn, || "request".to_owned())
                            .max_h(room.clamp(px(40.), px(320.)))
                            .overflow_y_scroll()
                            .track_scroll(prompt.request_shown())
                            .child(small(prompt.request.clone())),
                    ),
            )
    }

    /// Another name that is asked for the branch of a worktree.
    pub(super) fn rename_dialog(
        &self,
        prompt: &RenamePrompt,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let cancel = button("cancel", "Cancel", false, look)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let rename = main_button(
            "rename",
            "Rename",
            prompt.submit() != Named::Open,
            false,
            look,
        )
        .named(&self.drawn, || "rename".to_owned())
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            let renamed = this.renaming.as_ref().map(RenamePrompt::submit);
            this.renamed(renamed.unwrap_or(Named::Open), window, cx);
        }));
        Self::dialog_content(
            format!("Rename the branch {}", prompt.branch),
            asked(look)
                .child(self.typed(prompt.around_cursor(), "name of the branch", false, look))
                .child(small("Its worktree stays where it is.").text_color(look.colors.dim)),
            "Enter renames it, Esc cancels",
            [Some(cancel), Some(rename)],
            look,
        )
    }

    /// One line that is being typed, given as what is before where typing
    /// goes and what is after it; `hint` is shown while it is empty. What
    /// is typed next takes the place of a line that is `replaced`, which is
    /// drawn as selected.
    fn typed(
        &self,
        (before, after): (&str, &str),
        hint: &'static str,
        replaced: bool,
        look: Look,
    ) -> Div {
        let colors = look.colors;
        let empty = before.is_empty() && after.is_empty();
        let (before, after) = task_prompt::window(before, after, PROMPT_CHARACTERS);
        // Where what is typed goes.
        let cursor = div().flex_shrink_0().w(px(2.)).h(px(18.)).bg(colors.accent);
        let line = div()
            .flex()
            .items_center()
            .overflow_hidden()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(6.))
            .bg(colors.background)
            .border_1()
            .border_color(colors.accent)
            .font_family(self.font_family.clone())
            .text_size(px(14.))
            .whitespace_nowrap();
        if empty {
            line.text_color(colors.dim).child(cursor).child(hint)
        } else {
            line.child(
                div()
                    .when(replaced, |before| before.bg(colors.accent.opacity(0.22)))
                    .child(SharedString::from(before)),
            )
            .child(cursor)
            .child(SharedString::from(after))
        }
    }
}
