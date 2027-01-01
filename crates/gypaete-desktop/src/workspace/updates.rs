//! The worktrees that were ready and that a merge made late (ADR 0033): the
//! daemon has their agents take in what was merged, one at a time. Here is
//! what the window says of one, on its line and between the tabs and the
//! terminal, and the buttons to help it on or to leave it out.

use gpui::{AnyElement, ClickEvent, Context, FontWeight, SharedString, Window, div, prelude::*};
use gypaete_client::{ClientError, SessionInfo, Update, UpdateStep};

use super::look::{Look, button, small};
use super::{Said, Workspace};
use crate::computers::Daemons;
use crate::describe;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::voices::Voices;
use crate::zoom::px;

/// What the line of a worktree says of its update. `base` is the branch it
/// takes in. Nothing for a step this window does not know.
pub(super) fn on_the_line(update: &Update, base: &str) -> Option<Voices> {
    Some(match &update.step {
        UpdateStep::After(branch) => Voices::ours("to update after ").and_theirs(branch),
        UpdateStep::Held(why) => Voices::ours("to update").then_theirs(why),
        UpdateStep::Asked => Voices::ours("taking in ").and_theirs(base),
        UpdateStep::Blocked(why) => Voices::ours("not updated").then_theirs(why),
        UpdateStep::Kept(why) => Voices::ours("not merged by itself").then_theirs(why),
        UpdateStep::Unknown => return None,
    })
}

/// The same where the worktree is shown, in a sentence.
fn in_a_sentence(update: &Update, base: &str) -> Option<String> {
    Some(match &update.step {
        UpdateStep::After(branch) => {
            format!("Its agent will be asked to take in {base} once {branch} is merged")
        }
        UpdateStep::Held(why) => format!("Its agent is to be asked to take in {base}: {why}"),
        UpdateStep::Asked => format!("Its agent was asked to take in {base}"),
        UpdateStep::Blocked(why) => format!("Not updated: {why}"),
        UpdateStep::Kept(why) => {
            format!("It was not merged by itself with the others: {why}. It is for you to merge")
        }
        UpdateStep::Unknown => return None,
    })
}

/// What the user can do for a worktree whose update is blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Help {
    Start,
    AskAgain,
}

impl Help {
    /// `session` is that of the agent that is asked, if it is there.
    fn of(update: &Update, session: Option<&SessionInfo>) -> Option<Self> {
        match (&update.step, session) {
            (UpdateStep::Blocked(_), Some(session)) if session.stopped => Some(Self::Start),
            (UpdateStep::Blocked(_), Some(_)) => Some(Self::AskAgain),
            _ => None,
        }
    }
}

impl Workspace {
    /// The branch the main working tree of a repository has checked out.
    pub(super) fn base_of(&self, repository: &str) -> String {
        self.worktree(&Place::new(repository, ""))
            .map(|main| main.branch.clone())
            .filter(|branch| !branch.is_empty())
            .unwrap_or_else(|| "the main branch".to_owned())
    }

    /// What the line of a place says of its update, if it is to have one.
    pub(super) fn update_in_words(&self, place: &Place) -> Option<Voices> {
        let update = self.worktree(place)?.update.as_ref()?;
        on_the_line(update, &self.base_of(&place.repository))
    }

    /// What is said of the update of the worktree that is shown.
    pub(super) fn update_shown(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.in_page() || !self.answers(&self.place.repository) {
            return None;
        }
        let worktree = self.worktree(&self.place)?;
        let update = worktree.update.as_ref()?;
        let base = self.base_of(&worktree.repository);
        let words = in_a_sentence(update, &base)?;
        let agent = update.session.as_ref();
        let agent = agent.and_then(|id| self.sessions.iter().find(|known| known.id == *id));
        let help = Help::of(update, agent);
        let has_others = self.worktrees.iter().any(|other| {
            other.repository == worktree.repository
                && other.name != worktree.name
                && other.update.is_some()
        });

        let colors = look.colors;
        let of = (worktree.repository.clone(), worktree.name.clone());
        let mut answers = div().flex().flex_shrink_0().gap(px(8.));
        if has_others && !look.compact {
            let repository = worktree.repository.clone();
            answers = answers.child(
                button("stop-updates", "Stop all", false, look)
                    .named(&self.drawn, || "stop-updates".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.leave_out(repository.clone(), String::new(), window, cx);
                    })),
            );
        }
        let (repository, name) = of.clone();
        answers = answers.child(
            button("leave-out", "Leave out", false, look)
                .named(&self.drawn, || "leave-out".to_owned())
                .relative()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.leave_out(repository.clone(), name.clone(), window, cx);
                })),
        );
        if let (Some(help), Some(agent)) = (help, agent) {
            let agent = agent.id.clone();
            let words = match help {
                Help::Start => "Start its agent",
                Help::AskAgain => "Ask again",
            };
            answers = answers.child(
                button("help-update", words, true, look)
                    .named(&self.drawn, || "help-update".to_owned())
                    .relative()
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| match help {
                            Help::Start => {
                                this.select(agent.clone(), window, cx);
                                this.start_shown(window, cx);
                            }
                            Help::AskAgain => {
                                let (repository, name) = of.clone();
                                this.ask_to_update(repository, name, window, cx);
                            }
                        }),
                    ),
            );
        }
        Some(
            div()
                .flex_shrink_0()
                .px(px(20.))
                .py(px(8.))
                .bg(colors.raised)
                .border_b_1()
                .border_color(colors.line)
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            small(format!("Ready before, and {base} has moved on since"))
                                .truncate()
                                .text_color(colors.dim),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .line_clamp(2)
                                .child(SharedString::from(words)),
                        ),
                )
                .child(answers)
                .into_any_element(),
        )
    }

    /// Has the agent of a late worktree asked to take in what was merged.
    pub(super) fn ask_to_update(
        &mut self,
        repository: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tell_of_update(
            "Its agent was not asked.",
            move |daemons| daemons.update_worktree(&repository, &name),
            window,
            cx,
        );
    }

    /// Leaves a worktree out of the updates, or all those of a repository
    /// when `name` is empty. No agent is interrupted.
    pub(super) fn leave_out(
        &mut self,
        repository: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tell_of_update(
            "The updates were not stopped.",
            move |daemons| daemons.leave_worktree(&repository, &name),
            window,
            cx,
        );
    }

    /// Asks the daemon away from the UI thread. It tells when what is said
    /// of the worktrees changed; a refusal is said here.
    fn tell_of_update(
        &mut self,
        failed: &'static str,
        ask: impl FnOnce(&Daemons) -> Result<(), ClientError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let asking = cx.background_spawn(async move { ask(&daemons) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let refusal = Said::Refusal {
                        what: failed.to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_is_told_in_a_few_words() {
        let line = |step| {
            let update = Update {
                step,
                session: None,
            };
            let sentence = in_a_sentence(&update, "main");
            let line = on_the_line(&update, "main");
            assert_eq!(line.is_some(), sentence.is_some());
            line
        };
        let words = "its agent is at work".to_owned();
        for (step, told) in [
            (UpdateStep::After("tarn".to_owned()), "to update after tarn"),
            (
                UpdateStep::Held(words.clone()),
                "to update · its agent is at work",
            ),
            (UpdateStep::Asked, "taking in main"),
            (
                UpdateStep::Blocked(words),
                "not updated · its agent is at work",
            ),
        ] {
            assert_eq!(line(step).as_deref(), Some(told));
        }
        // From a daemon that knows more.
        assert_eq!(line(UpdateStep::Unknown), None);
    }
}
