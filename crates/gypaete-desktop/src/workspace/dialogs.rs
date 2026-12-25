//! What the window says or asks over everything else, until it is answered:
//! what cannot be done, what is about to be removed, merged or closed, and
//! the prompts for a task, a worktree and the name of a branch.

use gpui::{
    ClickEvent, Context, Div, MouseButton, MouseDownEvent, Pixels, SharedString, Stateful, Window,
    deferred, div, prelude::*, px,
};
use gypaete_client::{Comparison, CreateSession, SessionId};

use super::look::{
    Look, TITLE_SIZE, asked, button, chip, main_button, small, tabs_in_words, tick_box,
};
use super::questions::left_open;
use super::together::Picks;
use super::{End, Workspace, session_to_create};
use crate::describe;
use crate::drawn::Named as _;
use crate::menu::Runs;
use crate::places::Place;
use crate::status::{self, Mark};
use crate::task_prompt::{
    self, Named, RenamePrompt, Task as AskedTask, TaskPrompt, Unfinished, WorktreePrompt,
};
use crate::theme::{TITLE_FONT, Words};
use crate::voices::Voices;

/// What the window says or asks, over everything else, until it is answered:
/// with a key, or with a click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// Something that could not be done, and why. Any key closes it.
    Refusal { what: String, why: String },
    /// A worktree is about to be removed, with its tabs: Enter does it, any
    /// other key does not. When something runs there, it is done only once
    /// a box was ticked for it, with a click or with Space.
    Removal {
        repository: String,
        worktree: String,
        /// The sessions that ran when the box was ticked, for which it was.
        /// One that is started meanwhile is not among them, and the box is
        /// then to be ticked again.
        ending: Vec<SessionId>,
        /// Whether what was committed there is merged.
        compared: Compared,
    },
    /// A worktree that came to its end is about to go, with its tabs, once
    /// it is merged: Enter does it, any other key does not. No box has to
    /// be ticked first: it is only asked where no agent works.
    Ending {
        repository: String,
        worktree: String,
        /// The commit it had when it was asked: what the user agrees to.
        head: String,
        /// Its branch goes too: a box that is ticked unless the user
        /// unticks it, with a click or with Space.
        delete_branch: bool,
    },
    /// A repository is about to be forgotten: Enter does it, any other key
    /// does not.
    Forgetting { repository: String },
    /// Worktrees are about to be merged at once: Enter does it, any other
    /// key does not.
    Together(Box<Picks>),
    /// Such a merge is about to be given up, with what an agent did for it:
    /// Enter does it, any other key does not.
    GivingUp { repository: String },
    /// A session whose program still runs is about to be closed: Enter does
    /// it, any other key does not.
    Closing(SessionId),
}

/// What the daemon says of the commits of a worktree next to those of the
/// main working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Compared {
    /// It was asked, and has not answered.
    Asked,
    Told(Comparison),
    /// It could not tell. A daemon older than this window does not know the
    /// question.
    Unknown,
}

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

    /// Says or asks something over the window. The next key answers it, and
    /// is for nothing else.
    pub(super) fn say(&mut self, said: Said, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.menu = None;
        self.said = Some(said);
        // Whatever the key and however it is typed, it is not for the
        // terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Takes the answer to what the window said or asked: what was asked is
    /// done if the user agreed, and nothing is otherwise. Agreeing to what a
    /// box is to be ticked for first is no answer: it is still asked.
    pub(crate) fn answer(&mut self, agreed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if agreed && !self.can_agree() {
            return;
        }
        match self.said.take() {
            Some(Said::Removal {
                repository,
                worktree,
                ..
            }) if agreed => self.remove_worktree(repository, worktree, None, false, window, cx),
            Some(Said::Ending {
                repository,
                worktree,
                head,
                delete_branch,
            }) if agreed => self.end(repository, worktree, head, delete_branch, window, cx),
            Some(Said::Forgetting { repository }) if agreed => {
                self.forget_repository(repository, window, cx);
            }
            Some(Said::Closing(session)) if agreed => self.close(&session, cx),
            Some(Said::Together(picks)) if agreed => self.merge_together(&picks, window, cx),
            Some(Said::GivingUp { repository }) if agreed => {
                self.give_up(repository, window, cx);
            }
            _ => {}
        }
        self.show_selection(window, cx);
    }

    /// Whether what is asked can be agreed to: for a worktree where
    /// something runs, once the box was ticked for all of it.
    pub(crate) fn can_agree(&self) -> bool {
        match &self.said {
            Some(Said::Removal {
                repository,
                worktree,
                ending,
                ..
            }) => {
                let (active, _) = self.inside(repository, worktree);
                active.iter().all(|session| ending.contains(session))
            }
            Some(Said::Together(picks)) => self.can_merge_together(picks),
            _ => true,
        }
    }

    /// Ticks the box of what is asked, or unticks it: that of a removal is
    /// for what runs in the worktree now, that of a worktree that came to
    /// its end for its branch. Returns whether there is such a box.
    pub(crate) fn toggle_box(&mut self, cx: &mut Context<Self>) -> bool {
        if matches!(self.said, Some(Said::Together(_))) {
            self.toggle_pick_shown(cx);
            return true;
        }
        if let Some(Said::Ending {
            repository,
            worktree,
            ..
        }) = &self.said
        {
            let place = Place::new(repository, worktree);
            let there = self.branch_to_delete(&place).is_some();
            if let Some(Said::Ending { delete_branch, .. }) = &mut self.said
                && there
            {
                *delete_branch = !*delete_branch;
                cx.notify();
            }
            return there;
        }
        let Some(Said::Removal {
            repository,
            worktree,
            ..
        }) = &self.said
        else {
            return false;
        };
        let (active, _) = self.inside(repository, worktree);
        if active.is_empty() {
            return false;
        }
        let ticked = self.can_agree();
        if let Some(Said::Removal { ending, .. }) = &mut self.said {
            *ending = if ticked { Vec::new() } else { active };
        }
        cx.notify();
        true
    }

    /// Closes what the window asks, with nothing done.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.answer(false, window, cx);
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
        if let (Some(prompt), Some(name)) = (self.naming.take(), asked) {
            self.new_worktree(prompt.repository, name, &prompt.runs, window, cx);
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

    /// What the window says or asks, in words.
    fn question(&self, said: &Said) -> Question {
        match said {
            // Something that could not be done.
            Said::Refusal { what, why } => Question {
                title: what.clone(),
                first: None,
                text: format!("{why}."),
                agree: None,
                takes_away: false,
                refuse: "Close",
                tick: None,
            },
            Said::Removal {
                repository,
                worktree,
                compared,
                ..
            } => {
                let (active, inactive) = self.inside(repository, worktree);
                let tabs = match (active.len(), inactive.len()) {
                    (0, 0) => String::new(),
                    (active, 0) => tabs_in_words(active, "active"),
                    (0, inactive) => tabs_in_words(inactive, "inactive"),
                    (active, inactive) => format!(
                        "{} and {}",
                        tabs_in_words(active, "active"),
                        tabs_in_words(inactive, "inactive")
                    ),
                };
                let tabs = match active.len() + inactive.len() {
                    0 => tabs,
                    1 => format!("It has {tabs}, which is closed with it. "),
                    _ => format!("It has {tabs}, which are closed with it. "),
                };
                let on_a_branch = match compared {
                    Compared::Told(comparison) => !comparison.branch.is_empty(),
                    _ => self
                        .worktree(&Place::new(repository, worktree))
                        .is_none_or(|listed| !listed.branch.is_empty()),
                };
                let branch = if on_a_branch {
                    "Its branch stays. "
                } else {
                    ""
                };
                Question {
                    title: format!(
                        "Remove {}?",
                        self.heading_of(&Place::new(repository, worktree))
                    ),
                    first: match compared {
                        // Its line is there from the start: what is under
                        // does not move when it is told.
                        Compared::Asked => Some("Looking whether its work is merged…".to_owned()),
                        Compared::Told(comparison) => Some(compared_in_words(comparison)),
                        Compared::Unknown => None,
                    },
                    text: format!(
                        "{tabs}{}{branch}If it holds work that is not committed, nothing is \
                         removed.",
                        self.left_open_in(repository, worktree)
                    ),
                    agree: Some("Remove worktree"),
                    takes_away: true,
                    refuse: "Keep it",
                    tick: match active.len() {
                        0 => None,
                        1 => Some("End what runs in its active tab".to_owned()),
                        count => Some(format!("End what runs in its {count} active tabs")),
                    }
                    .map(|words| Tick {
                        words,
                        ticked: self.can_agree(),
                        needed: true,
                    }),
                }
            }
            Said::Ending {
                repository,
                worktree,
                delete_branch,
                ..
            } => {
                let place = Place::new(repository, worktree);
                let (active, inactive) = self.inside(repository, worktree);
                let terminals = active
                    .iter()
                    .filter_map(|id| self.session(id))
                    .filter(|session| status::mark(session) == Mark::Program)
                    .count();
                let main = self.worktree(&Place::new(repository, ""));
                let base = main.map_or("", |main| &main.branch);
                // It is asked no more once there is no such end.
                let end = self.end_of(&place).unwrap_or(End::Merged);
                let readiness = self
                    .worktree(&place)
                    .and_then(|listed| listed.readiness.as_ref());
                let question = end_question(
                    end,
                    &self.place_label(&place),
                    base,
                    readiness.map_or(0, |readiness| readiness.ahead),
                    active.len() + inactive.len(),
                    terminals,
                    self.branch_to_delete(&place)
                        .map(|branch| (branch, *delete_branch)),
                );
                let is_late = readiness.is_some_and(|readiness| !readiness.is_up_to_date());
                let question = if end == End::Ready && is_late {
                    question.tested_with_main(base)
                } else {
                    question
                };
                let question = match self.to_read(&place) {
                    Some(_) => question.with_words_to_read(),
                    None => question,
                };
                let asks = self.left_open_in(repository, worktree);
                Question {
                    text: format!("{asks}{}", question.text),
                    ..question
                }
            }
            Said::Forgetting { repository } => Question {
                title: format!("Forget {repository}?"),
                first: None,
                text: "Nothing is deleted: its folder, its worktrees and its branches stay, and \
                       what runs there goes on."
                    .to_owned(),
                agree: Some("Forget repository"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            // It has a dialog of its own.
            Said::Together(_) => Question {
                title: String::new(),
                first: None,
                text: String::new(),
                agree: None,
                takes_away: false,
                refuse: "Close",
                tick: None,
            },
            Said::GivingUp { repository } => Question {
                title: "Give up this merge?".to_owned(),
                first: Some("What an agent did to repair it is thrown away.".to_owned()),
                text: format!(
                    "Nothing was merged: the worktrees of {repository} stay as they are."
                ),
                agree: Some("Give it up"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            // A session to close while its program runs, or not.
            Said::Closing(session) => {
                let asks =
                    |known: &gypaete_client::Question| known.session.as_ref() == Some(session);
                let asks = left_open(self.open_questions_where(asks));
                let session = self.session(session);
                let label = session.map_or("", status::label);
                Question {
                    title: format!("Close {label}?"),
                    first: None,
                    text: format!("{asks}{}", session.map_or("", status::before_closing)),
                    agree: Some("Close tab"),
                    takes_away: true,
                    refuse: "Keep it",
                    tick: None,
                }
            }
        }
    }

    /// What is said of the questions asked from a worktree that is about to
    /// go.
    fn left_open_in(&self, repository: &str, worktree: &str) -> String {
        left_open(self.open_questions_where(|known| {
            known.repository == repository && known.worktree == worktree
        }))
    }

    /// The box of what is asked, over a veil on the whole window: a click
    /// outside of it closes it, with nothing done.
    pub(super) fn dialog(
        &self,
        content: Div,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let dialog = div()
            .id("dialog")
            .occlude()
            .w(DIALOG_WIDTH)
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(if look.compact { px(12.) } else { px(22.) })
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .rounded(px(10.))
            .shadow_lg()
            // What is under is not to hear of it.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(content);
        deferred(
            div()
                .id("veil")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(8.))
                .bg(colors.veil)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.dismiss(window, cx);
                        // What is shown keeps the focus it was just given.
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .child(dialog),
        )
    }

    pub(super) fn said_dialog(&self, said: &Said, look: Look, cx: &mut Context<Self>) -> Div {
        let question = self.question(said);
        let can_agree = self.can_agree();
        let keys = match (question.agree, &question.tick) {
            (Some(_), Some(tick)) if tick.needed && !tick.ticked => "Space ticks the box",
            (Some(_), Some(tick)) if !tick.needed => "Enter agrees, Space ticks",
            (Some(_), _) => "Enter agrees, any other key does not",
            (None, _) => "Any key closes this",
        };
        let tick = question.tick.map(|tick| {
            div()
                .id("tick")
                .named(&self.drawn, || "tick".to_owned())
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_box(cx);
                }))
                .child(tick_box(tick.ticked, look))
                .child(SharedString::from(tick.words))
        });
        let agree = question.agree.map(|words| {
            main_button("agree", words, can_agree, question.takes_away, look)
                .named(&self.drawn, || "agree".to_owned())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.answer(true, window, cx);
                }))
        });
        let refuse = button("refuse", question.refuse, false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        // What the agent of a worktree that is ready said of it, and what
        // leads to the rest (ADR 0055).
        let said_by_its_agent = match said {
            Said::Ending {
                repository,
                worktree,
                ..
            } => {
                let place = Place::new(repository, worktree);
                (self.end_of(&place) == Some(End::Ready)).then(|| {
                    let summary = self
                        .worktree(&place)
                        .and_then(|known| known.readiness.as_ref())
                        .map(|readiness| readiness.summary.clone())
                        .filter(|summary| !summary.is_empty());
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().children(summary.map(|summary| {
                            small(format!("Its agent said: {summary}"))
                                .line_clamp(2)
                                .text_color(look.colors.dim)
                        })))
                        .child(self.details(0, &place, look, cx))
                })
            }
            _ => None,
        };
        Self::dialog_content(
            question.title,
            asked(look)
                .children(
                    question
                        .first
                        .map(|first| div().child(SharedString::from(first))),
                )
                .children(said_by_its_agent)
                .child(
                    div()
                        .text_color(look.colors.dim)
                        .child(SharedString::from(question.text)),
                )
                .children(tick),
            keys,
            [Some(refuse), agree],
            look,
        )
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
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let cancel = button("cancel", "Cancel", false, look)
            .named(&self.drawn, || "cancel".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let create = button("create", "Create", true, look)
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
                .child(small(format!("{hint} {opens}")).text_color(look.colors.dim)),
            "Enter creates it, Esc cancels",
            [Some(cancel), Some(create)],
            look,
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

    /// What is in the box: a title, what is said or asked, then what the
    /// keys do next to the buttons that do the same.
    pub(super) fn dialog_content(
        title: String,
        content: Div,
        keys: &'static str,
        buttons: [Option<Stateful<Div>>; 2],
        look: Look,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(if look.compact { px(6.) } else { px(14.) })
            .child(
                div()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(if look.compact { px(17.) } else { TITLE_SIZE })
                    .child(SharedString::from(title)),
            )
            .child(content)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        small(keys)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(look.colors.dim),
                    )
                    .children(buttons.into_iter().flatten()),
            )
    }
}

/// As wide as what is asked can be.
const DIALOG_WIDTH: Pixels = px(460.);

/// How many characters of what is typed for a task fit there.
const PROMPT_CHARACTERS: usize = 44;

/// What the window asks, or says, once it is put in words.
struct Question {
    title: String,
    /// What matters most to answer, before the rest.
    first: Option<String>,
    text: String,
    /// What is done if the user agrees. Nothing for what is only said.
    agree: Option<&'static str>,
    /// Whether it closes or removes something: its button is red, as it is
    /// in the menu.
    takes_away: bool,
    refuse: &'static str,
    tick: Option<Tick>,
}

impl Question {
    /// Says too that what an agent said last goes away unread.
    fn with_words_to_read(mut self) -> Self {
        let first = self.first.get_or_insert_default();
        if !first.is_empty() {
            first.push(' ');
        }
        first.push_str("You have not read what its agent said last.");
        self
    }

    /// Says too that `base`, which moved on since the worktree was ready, is
    /// tested with it before it moves (ADR 0057).
    fn tested_with_main(mut self, base: &str) -> Self {
        let base = if base.is_empty() { "main" } else { base };
        self.text = format!(
            "{base} moved on since, without a conflict: the two are tested together first, and \
             {base} only moves if the tests pass. {}",
            self.text
        );
        // The same words as for several at once.
        self.agree = Some("Check and merge");
        self
    }
}

/// A box of what the window asks.
struct Tick {
    /// What it is ticked for.
    words: String,
    ticked: bool,
    /// Without it the user cannot agree. Otherwise it is a choice.
    needed: bool,
}

/// Whether the work of a worktree is merged. The branch of the main working
/// tree is called by its name, which need not be `main`.
fn compared_in_words(comparison: &Comparison) -> String {
    let Comparison {
        branch,
        base,
        ahead,
    } = comparison;
    let base = if base.is_empty() {
        "the main working tree"
    } else {
        base
    };
    let commits = match ahead {
        1 => "1 commit".to_owned(),
        _ => format!("{ahead} commits"),
    };
    match (branch.is_empty(), ahead) {
        (false, 0) => format!("Everything committed on {branch} is in {base}."),
        (false, _) => format!("{branch} has {commits} that {base} does not have."),
        (true, 0) => format!("It is on no branch. Everything committed there is in {base}."),
        (true, _) => format!(
            "It is on no branch, and has {commits} that {base} does not have: what no \
             branch has would be lost."
        ),
    }
}

/// What the line of a worktree that git does not have any more says: that,
/// then what its agent said last, as the badge of the place has it.
pub(super) fn removed_in_words(badge: Option<&str>) -> Voices {
    let word = End::Removed.word();
    match badge.and_then(|badge| badge.split_once(" · ")) {
        Some((_, detail)) => Voices::ours(word).then_theirs(detail),
        None => Voices::ours(word),
    }
}

/// What is asked before a worktree that came to its end goes. `base` is
/// what the main working tree has checked out, `commits` how many are to be
/// merged into it, `tabs` how many go with the worktree, and `terminals` how
/// many of them run something that is no agent. `branch` is the one that can
/// go too, with whether it does.
fn end_question(
    end: End,
    place: &str,
    base: &str,
    commits: u64,
    tabs: usize,
    terminals: usize,
    branch: Option<(&str, bool)>,
) -> Question {
    let base = if base.is_empty() {
        "the main working tree"
    } else {
        base
    };
    let closes = match tabs {
        0 => "",
        1 => "Its tab closes. ",
        _ => "Its tabs close. ",
    };
    let ends = match terminals {
        0 => "",
        1 => "What runs in its terminal is ended. ",
        _ => "What runs in its terminals is ended. ",
    };
    let (title, first, text, agree) = match end {
        End::Ready => (
            "Well done!",
            format!(
                "{place} is ready: {} to merge into {base}.",
                status::commits_in_words(commits)
            ),
            format!("Nothing is pushed. Once it is merged, its folder is removed. {closes}{ends}"),
            "Merge and remove",
        ),
        End::Merged => (
            "Well done!",
            format!("{place} is finished: everything committed there is in {base}."),
            format!("Its folder is removed. {closes}{ends}"),
            "Remove worktree",
        ),
        End::Removed => (
            "Already removed",
            if tabs == 1 {
                format!("Git does not have {place} any more: only its tab is left.")
            } else {
                format!("Git does not have {place} any more: only its tabs are left.")
            },
            format!("{closes}{ends}Nothing else is touched."),
            if tabs == 1 {
                "Close its tab"
            } else {
                "Close its tabs"
            },
        ),
    };
    Question {
        title: title.to_owned(),
        first: Some(first),
        text: text.trim_end().to_owned(),
        agree: Some(agree),
        takes_away: end != End::Ready,
        refuse: match end {
            End::Ready => "Not yet",
            End::Merged => "Keep it",
            End::Removed if tabs == 1 => "Keep it",
            End::Removed => "Keep them",
        },
        tick: branch.map(|(branch, ticked)| Tick {
            words: format!("Delete the branch {branch} too"),
            ticked,
            needed: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_with_a_finished_worktree_is_said_in_words() {
        let asked = end_question(
            End::Ready,
            "app › fix",
            "main",
            3,
            1,
            0,
            Some(("fix", true)),
        );
        let tick = asked.tick.as_ref().expect("its branch can go");
        assert_eq!(tick.words, "Delete the branch fix too");
        assert!(tick.ticked && !tick.needed);
        assert_eq!(
            asked.first.as_deref(),
            Some("app › fix is ready: 3 commits to merge into main.")
        );
        assert_eq!(
            asked.text,
            "Nothing is pushed. Once it is merged, its folder is removed. Its tab closes."
        );
        assert_eq!(asked.agree, Some("Merge and remove"));
        let asked = end_question(End::Merged, "app › fix", "main", 0, 2, 0, None);
        assert_eq!(asked.title, "Well done!");
        assert_eq!(
            asked.first.as_deref(),
            Some("app › fix is finished: everything committed there is in main.")
        );
        assert_eq!(asked.text, "Its folder is removed. Its tabs close.");
        assert!(asked.tick.is_none());
        assert_eq!(
            asked.with_words_to_read().first.as_deref(),
            Some(
                "app › fix is finished: everything committed there is in main. \
                 You have not read what its agent said last."
            )
        );
        let asked = end_question(End::Merged, "app › fix", "", 0, 0, 0, None);
        assert!(
            asked
                .first
                .is_some_and(|first| first.contains("the main working tree"))
        );
        assert_eq!(asked.text, "Its folder is removed.");
        let asked = end_question(End::Removed, "app › fix", "main", 0, 1, 1, None);
        assert_eq!(
            asked.text,
            "Its tab closes. What runs in its terminal is ended. Nothing else is touched."
        );
        assert_eq!(
            (asked.agree, asked.refuse),
            (Some("Close its tab"), "Keep it")
        );
        let asked = end_question(End::Removed, "app › fix", "main", 0, 2, 0, None);
        assert_eq!(
            (asked.agree, asked.refuse),
            (Some("Close its tabs"), "Keep them")
        );

        assert_eq!(removed_in_words(None), "removed");
        assert_eq!(removed_in_words(Some("idle")), "removed");
        assert_eq!(
            removed_in_words(Some("turn over · Merged · pushed.")),
            "removed · Merged · pushed."
        );
    }

    #[test]
    fn whether_a_worktree_is_merged_is_said_in_words() {
        let words = |branch: &str, base: &str, ahead| {
            compared_in_words(&Comparison {
                branch: branch.to_owned(),
                base: base.to_owned(),
                ahead,
            })
        };
        assert_eq!(
            words("ui", "main", 0),
            "Everything committed on ui is in main."
        );
        assert_eq!(
            words("ui", "main", 1),
            "ui has 1 commit that main does not have."
        );
        assert_eq!(
            words("ui", "", 3),
            "ui has 3 commits that the main working tree does not have."
        );
        assert!(words("", "main", 0).starts_with("It is on no branch. "));
        assert!(words("", "main", 2).ends_with("what no branch has would be lost."));
    }
}
