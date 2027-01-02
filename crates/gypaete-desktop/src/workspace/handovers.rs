//! The requests that an agent passed on to that of another place (ADR
//! 0038), between the tabs and the terminal: where one comes from, what
//! became of it, until the user has seen it, and where it goes, for as long
//! as it waits there. Nothing asks for an answer: the daemon writes it to
//! the agent by itself, and the user can take it back before.

use gpui::{AnyElement, ClickEvent, Context, FontWeight, SharedString, Window, div, prelude::*};
use gypaete_client::{Handover, HandoverStep, SessionId};

use super::look::{Look, button, small};
use super::{Said, Workspace};
use crate::describe;
use crate::drawn::Named as _;
use crate::places::{self, Place};
use crate::zoom::px;

/// What is said of a request where it comes from, given what the place it
/// goes to is called. Nothing for a step this window does not know.
fn where_it_comes_from(step: &HandoverStep, to: &str) -> Option<String> {
    Some(match step {
        HandoverStep::Held(why) => format!("To be handed over to {to}: {why}"),
        HandoverStep::Given => format!("Handed over to {to}"),
        HandoverStep::Lost(why) => format!("Not handed over to {to}: {why}"),
        HandoverStep::Unknown => return None,
    })
}

/// The same where it goes, given what the place it comes from is called.
/// Once it is written the terminal shows it, but for one that was given in the
/// middle of its work.
fn where_it_goes(step: &HandoverStep, at_once: bool, from: &str) -> Option<String> {
    match step {
        HandoverStep::Held(why) => {
            Some(format!("Handed over from {from}, and not given yet: {why}"))
        }
        HandoverStep::Given if at_once => Some(format!("Its agent was told at once, from {from}")),
        _ => None,
    }
}

impl Workspace {
    /// The requests that are passed on from the place that is shown, or to
    /// it, if there are any.
    pub(super) fn handed_over(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.in_page() || !self.answers(&self.place.repository) {
            return None;
        }
        let is_here = |id: &SessionId| self.tabs().any(|tab| tab.id == *id);
        let mut seen = Vec::new();
        let mut cards = Vec::new();
        for one in self.tabs().flat_map(|tab| &tab.handovers) {
            // Between two tabs of this place it is told of by both.
            if seen.contains(&one.id) {
                continue;
            }
            seen.push(one.id);
            let words = if is_here(&one.from) {
                where_it_comes_from(&one.step, &self.name_of(&one.to, &one.to_worktree))
            } else {
                where_it_goes(
                    &one.step,
                    one.at_once,
                    &self.name_of(&one.from, &one.from_worktree),
                )
            };
            if let Some(words) = words {
                cards.push(self.handover(one, words, look, cx));
            }
        }
        (!cards.is_empty()).then(|| {
            div()
                .id("handovers")
                .flex_shrink_0()
                .max_h(gpui::relative(0.5))
                .overflow_y_scroll()
                .children(cards)
                .into_any_element()
        })
    }

    /// What the place of a session is called in the list, or, once the
    /// session is gone, the `worktree` it was in.
    fn name_of(&self, session: &SessionId, worktree: &str) -> String {
        let known = self.sessions.iter().find(|known| known.id == *session);
        match known {
            Some(known) => {
                let place = Place::new(&known.repository, &known.worktree);
                places::name(&place, self.worktree(&place))
            }
            None if worktree.is_empty() => "the main working tree".to_owned(),
            None => worktree.to_owned(),
        }
    }

    fn handover(
        &self,
        one: &Handover,
        words: String,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = one.id;
        let is_held = matches!(one.step, HandoverStep::Held(_));
        let to = self.sessions.iter().find(|known| known.id == one.to);
        let mut answers = div().flex().flex_shrink_0().gap(px(8.)).child(
            button(
                ("end-handover", id),
                if is_held { "Withdraw" } else { "Dismiss" },
                false,
                look,
            )
            .named(&self.drawn, || "end-handover".to_owned())
            .relative()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.end_handover(id, is_held, window, cx);
            })),
        );
        let is_shown = self.selected() == Some(&one.to);
        if let Some(to) = to.filter(|to| to.stopped || !is_shown) {
            let (to, starts) = (to.id.clone(), to.stopped && is_held);
            let words = if starts { "Start its agent" } else { "Show" };
            answers = answers.child(
                button(("show-handover", id), words, starts, look)
                    .named(&self.drawn, || "show-handover".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select(to.clone(), window, cx);
                        if starts {
                            this.start_shown(window, cx);
                        }
                    })),
            );
        }
        let key = ("message-of-handover", id);
        div()
            .px(px(20.))
            .py(px(8.))
            .bg(colors.raised)
            .border_b_1()
            .border_color(colors.line)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(small(words).truncate().text_color(colors.dim))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::BOLD)
                                    .child(SharedString::from(one.summary.clone())),
                            ),
                    )
                    .child(answers),
            )
            .children(self.message_to_an_agent(key, &one.message, look, cx))
            .into_any_element()
    }

    /// Takes back what was not written, or puts away what is over.
    fn end_handover(
        &mut self,
        id: u64,
        withdraw: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let ending = cx.background_spawn(async move { daemons.end_handover(id, withdraw) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = ending.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let what = if withdraw {
                        "The request was not withdrawn"
                    } else {
                        "The request is still there"
                    };
                    let refusal = Said::Refusal {
                        what: what.to_owned(),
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
    fn each_side_is_told_what_concerns_it() {
        let held = HandoverStep::Held("its agent is at work".to_owned());
        assert_eq!(
            where_it_comes_from(&held, "bones").as_deref(),
            Some("To be handed over to bones: its agent is at work")
        );
        assert_eq!(
            where_it_goes(&held, false, "main").as_deref(),
            Some("Handed over from main, and not given yet: its agent is at work")
        );
        let given = HandoverStep::Given;
        assert!(where_it_comes_from(&given, "bones").is_some());
        assert_eq!(where_it_goes(&given, false, "main"), None);
        assert!(where_it_goes(&given, true, "main").is_some());
        assert_eq!(where_it_comes_from(&HandoverStep::Unknown, "bones"), None);
    }
}
