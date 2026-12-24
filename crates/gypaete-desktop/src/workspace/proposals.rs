//! The sessions the agents of the place that is shown propose to start
//! (ADR 0031 and 0038): between the tabs and the terminal, where they cover nothing
//! and take no key. Only a click starts one: a key could be meant for the
//! terminal.

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, SharedString, Window, div, prelude::*, px,
};
use gypaete_client::{CreateSession, Proposal, SessionInfo};

use super::look::{Look, button, small};
use super::{Said, Workspace, session_to_create};
use crate::describe;
use crate::drawn::Named as _;

/// How much of what the new agent is asked is shown at first, in
/// characters, and how high all of it can be before it is scrolled.
const FIRST_CHARACTERS: usize = 160;
const WHOLE_HEIGHT: gpui::Pixels = px(220.);

/// The beginning of a message, on one line. `None` when that would be all
/// of it.
fn beginning(message: &str) -> Option<String> {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let (end, _) = line.char_indices().nth(FIRST_CHARACTERS)?;
    Some(format!("{}…", line[..end].trim_end()))
}

impl Workspace {
    /// What is proposed in the place that is shown, if anything is.
    pub(super) fn proposed(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.in_settings || self.client.is_none() {
            return None;
        }
        let proposals: Vec<AnyElement> = self
            .tabs()
            .flat_map(|tab| tab.proposals.iter().map(move |proposal| (tab, proposal)))
            .map(|(tab, proposal)| self.proposal(tab, proposal, look, cx))
            .collect();
        (!proposals.is_empty()).then(|| {
            div()
                .id("proposals")
                .flex_shrink_0()
                .max_h(gpui::relative(0.5))
                .overflow_y_scroll()
                .children(proposals)
                .into_any_element()
        })
    }

    fn proposal(
        &self,
        tab: &SessionInfo,
        proposal: &Proposal,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = proposal.id;
        let agent = self
            .agents
            .iter()
            .find(|agent| agent.name == proposal.agent);
        let agent = agent.map_or(&proposal.agent, |agent| &agent.label);
        let model = match proposal.model.as_str() {
            "" => String::new(),
            model => format!(", {model}"),
        };
        let what = if proposal.worktree.is_empty() {
            let name = &proposal.name;
            format!("Proposed: {agent}{model} in a new worktree, {name}")
        } else {
            let name = &proposal.worktree;
            format!("Proposed: {agent}{model} in the worktree {name}, which has no agent")
        };
        let answers = if self.accepted.contains(&id) {
            small("Starting…").text_color(colors.dim)
        } else {
            let (tab, wanted) = (tab.clone(), proposal.clone());
            div()
                .flex()
                .gap(px(8.))
                .child(
                    button(("dismiss-proposal", id), "Dismiss", false, look)
                        .named(&self.drawn, || "dismiss-proposal".to_owned())
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.dismiss_proposal(id, window, cx);
                        })),
                )
                .child(
                    button(("start-proposal", id), "Start", true, look)
                        .named(&self.drawn, || "start-proposal".to_owned())
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.start_proposal(&tab, &wanted, window, cx);
                        })),
                )
        };
        let key = ("message-of-proposal", id);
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
                            .child(small(what).truncate().text_color(colors.dim))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::BOLD)
                                    .child(SharedString::from(proposal.summary.clone())),
                            ),
                    )
                    .child(answers.flex_shrink_0()),
            )
            .children(self.message_to_an_agent(key, &proposal.message, look, cx))
            .into_any_element()
    }

    /// What an agent is asked: its beginning, and all of it on a click. All
    /// that it is told can be read before it is. `key` tells it from the
    /// others. `None` where there is no room for it, unless it was asked for.
    pub(super) fn message_to_an_agent(
        &self,
        key: (&'static str, u64),
        message: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        let whole = self.unfolded.contains(&key);
        if look.compact && !whole {
            return None;
        }
        let beginning = beginning(message);
        let is_cut = beginning.is_some();
        let shown = match beginning {
            Some(beginning) if !whole => beginning,
            _ => message.to_owned(),
        };
        let words = if whole {
            "Show less"
        } else {
            "Show the whole message"
        };
        Some(
            div()
                .id(key)
                .named(&self.drawn, || key.0.to_owned())
                .relative()
                .max_h(WHOLE_HEIGHT)
                .overflow_y_scroll()
                .child(small(shown))
                .when(is_cut, |shown| {
                    shown
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.unfolded.remove(&key) {
                                this.unfolded.insert(key);
                            }
                            cx.notify();
                        }))
                        .child(small(words).text_color(colors.dim))
                })
                .into_any_element(),
        )
    }

    /// Starts what an agent proposed, away from the UI thread. What is shown
    /// stays: whoever is in the middle of something else goes on with it,
    /// and the new worktree appears in the list.
    fn start_proposal(
        &mut self,
        by: &SessionInfo,
        proposal: &Proposal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let (id, name) = (proposal.id, proposal.name.clone());
        if !self.accepted.insert(id) {
            return;
        }
        cx.notify();
        let agent = self
            .agents
            .iter()
            .find(|agent| agent.name == proposal.agent);
        let create = CreateSession {
            proposal: id,
            program: agent.map(|agent| agent.program.clone()).unwrap_or_default(),
            // As that of the agent that proposed it, until it is shown.
            size: by.size,
            ..session_to_create(&[])
        };
        let starting = cx.background_spawn(async move { client.create_session(create) });
        cx.spawn_in(window, async move |this, cx| {
            let started = starting.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.accepted.remove(&id);
                // The daemon tells of the new session, and that the proposal
                // is gone.
                if let Err(error) = started {
                    let refusal = Said::Refusal {
                        what: format!("{name} was not started"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn dismiss_proposal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let dismissing = cx.background_spawn(async move { client.dismiss_proposal(id) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = dismissing.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let refusal = Said::Refusal {
                        what: "The proposal is still there".to_owned(),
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
    fn a_long_message_is_cut_and_says_so() {
        assert_eq!(beginning("Do it.\nThen wait."), None);
        let cut = beginning(&"é\n".repeat(FIRST_CHARACTERS)).expect("it is cut");
        assert!(cut.ends_with("é…") && !cut.contains('\n'), "{cut}");
    }
}
