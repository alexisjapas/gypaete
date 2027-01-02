//! The sessions the agents of the place that is shown propose to start
//! (ADR 0031 and 0038): at the top of the terminal of the agent that
//! proposes it, as wide as it (ADR 0063), where they cover nothing and take
//! no key. What closed sessions proposed is above all the terminals. Only a click starts one: a key could be meant for the
//! terminal. The box of why one is dismissed takes the keys once it is
//! clicked, as any box.

use gpui::{
    Anchor, AnyElement, ClickEvent, Context, Entity, Focusable as _, FontWeight, MouseButton,
    MouseDownEvent, Pixels, SharedString, Subscription, Window, anchored, deferred, div, point,
    prelude::*,
};
use gypaete_client::{AgentChoice, CreateSession, Proposal, SessionInfo};
use gypaete_term::GridSize;

use super::look::{Look, button, small};
use super::menus::menu_box;
use super::questions::box_inks;
use super::{Menu, Said, Workspace, session_to_create};
use crate::choice::{self, Part};
use crate::drawn::Named as _;
use crate::marks;
use crate::places::Place;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::Words as _;
use crate::zoom::{Px, px};
use crate::{describe, settings};

/// How much of what the new agent is asked is shown at first, in
/// characters, and how high all of it can be before it is scrolled.
const FIRST_CHARACTERS: usize = 160;
const WHOLE_HEIGHT: Px = Px(220.);
/// The widest the button that starts one gets: the name of a model can be
/// long.
const START_WIDTH: Px = Px(260.);
/// What a proposal is about has at least this room beside its buttons:
/// with less, they go under it.
const SUMMARY_WIDTH: Px = Px(200.);
/// What is around the menu of what it is started with, from the edges of the
/// window.
const AROUND_THE_MENU: Px = Px(4.);
/// How wide the box is that says why one is dismissed.
const REASON_WIDTH: Px = Px(170.);

/// Why the user dismisses a proposal, as they write it, and what keeps the
/// window listening to it.
pub(crate) struct Reason {
    text: Entity<TextBox>,
    _subscription: Subscription,
}

#[cfg(test)]
impl Reason {
    pub(crate) fn written<'a>(&self, cx: &'a gpui::App) -> &'a str {
        self.text.read(cx).text()
    }
}

/// The beginning of a message, on one line. `None` when that would be all
/// of it.
fn beginning(message: &str) -> Option<String> {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let (end, _) = line.char_indices().nth(FIRST_CHARACTERS)?;
    Some(format!("{}…", line[..end].trim_end()))
}

/// Where a proposal is answered from: the name of the window that tells its
/// computer, a session or a repository, and the size of the terminal it
/// came from, if it is still there.
#[derive(Clone)]
pub(super) struct By {
    name: String,
    size: Option<GridSize>,
}

impl By {
    fn tab(tab: &SessionInfo) -> Self {
        Self {
            name: tab.id.as_str().to_owned(),
            size: Some(tab.size),
        }
    }
}

impl Workspace {
    /// Whether what is proposed in the place that is shown is drawn: not
    /// over the settings, nor where its computer does not answer.
    fn shows_proposals(&self) -> bool {
        !self.in_page() && self.answers(&self.place.repository)
    }

    /// Proposals one under the other, with half of what they are drawn in
    /// at most: beyond, they scroll. `name` is that of the box.
    fn proposals_box(&self, name: String, proposals: Vec<AnyElement>) -> AnyElement {
        div()
            .id(SharedString::from(name.clone()))
            .named(&self.drawn, || name)
            .relative()
            .flex_shrink_0()
            .max_h(gpui::relative(0.5))
            .overflow_y_scroll()
            .children(proposals)
            .into_any_element()
    }

    /// What the agent of a tab proposes, at the top of its terminal and as
    /// wide as it (ADR 0063), in a window that is so high. It has half of
    /// that terminal at most, and scrolls beyond.
    pub(super) fn proposed_by(
        &self,
        tab: &SessionInfo,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_proposals() || tab.proposals.is_empty() {
            return None;
        }
        let by = By::tab(tab);
        let proposals: Vec<AnyElement> = tab
            .proposals
            .iter()
            .map(|proposal| self.proposal(&by, proposal, look, height, cx))
            .collect();
        let name = format!("proposals-of:{}", tab.id);
        Some(self.proposals_box(name, proposals))
    }

    /// What was proposed in the main working tree from sessions closed
    /// since (ADR 0061): no terminal is theirs, so it is between the tabs
    /// and all the terminals.
    pub(super) fn proposed_here(
        &self,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_proposals() {
            return None;
        }
        let by = By {
            name: self.place.repository.clone(),
            size: self.tabs().next().map(|tab| tab.size),
        };
        let proposals: Vec<AnyElement> = self
            .left_proposals(&self.place)
            .iter()
            .map(|proposal| self.proposal(&by, proposal, look, height, cx))
            .collect();
        (!proposals.is_empty()).then(|| self.proposals_box("proposals".to_owned(), proposals))
    }

    /// What the agent of the main working tree proposes, and what sessions
    /// closed since proposed there, in cards on the page of the project:
    /// just over the box where the user writes to it.
    pub(super) fn proposed_on_page(
        &self,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let main = Place::new(self.project_shown()?, "");
        let by_tab = self.main_agent().map(|tab| (By::tab(tab), &*tab.proposals));
        let by_closed = By {
            name: main.repository.clone(),
            size: None,
        };
        let all = by_tab
            .into_iter()
            .chain([(by_closed, self.left_proposals(&main))]);
        let colors = look.colors;
        let mut cards: Vec<AnyElement> = Vec::new();
        for (by, proposals) in all {
            if !self.answers(&by.name) {
                continue;
            }
            for proposal in proposals {
                let card = self.proposal(&by, proposal, look, height, cx);
                let card = div()
                    .when(!cards.is_empty(), |card| card.mt(px(8.)))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(colors.line)
                    .overflow_hidden()
                    // The line under it is for where it has no box.
                    .child(div().mb(px(-1.)).child(card));
                cards.push(card.into_any_element());
            }
        }
        if cards.is_empty() {
            return None;
        }
        // Of the whole conversation: what is over it scrolls, and so do they.
        Some(
            div()
                .id("proposals-on-page")
                .named(&self.drawn, || "proposals-on-page".to_owned())
                .relative()
                .flex_shrink_0()
                .max_h(gpui::relative(0.5))
                .overflow_y_scroll()
                .px(px(20.))
                .pt(px(8.))
                .children(cards)
                .into_any_element(),
        )
    }

    fn proposal(
        &self,
        by: &By,
        proposal: &Proposal,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = proposal.id;
        let (proposed, choice) = (choice::proposed(proposal), self.choice_for(proposal));
        let agent = choice::agent_label(&self.agents, &choice);
        let what = if proposal.worktree.is_empty() {
            let name = &proposal.name;
            format!("Proposed: {agent} in a new worktree, {name}")
        } else {
            let name = &proposal.worktree;
            format!("Proposed: {agent} in the worktree {name}, which has no agent")
        };
        let what = match &*proposal.from_worktree {
            "" => what,
            from => format!("{what}, from {from} (closed)"),
        };
        let what = if choice == proposed {
            what
        } else {
            format!("{what}. You changed it from {}", self.in_words(&proposed))
        };
        let answers = if self.accepted.contains(&id) {
            small("Starting…").ours().text_color(colors.dim)
        } else {
            div()
                .flex()
                // In a narrow terminal they go under each other.
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .child(self.reason_box(id, look, cx))
                .child(
                    button(("dismiss-proposal", id), "Dismiss", false, look)
                        .named(&self.drawn, || "dismiss-proposal".to_owned())
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.dismiss_proposal(id, window, cx);
                        })),
                )
                .child(self.start_button(by, proposal, &choice, look, height, cx))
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
                    // The buttons go under it where there is little room.
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(16.))
                    .gap_y(px(6.))
                    .child(
                        // That room beside the buttons, and all there is on
                        // a line of its own, where it is cut if it must.
                        div()
                            .flex_grow(1.)
                            .flex_shrink(1.)
                            .flex_basis(SUMMARY_WIDTH)
                            .min_w_0()
                            .child(small(what).truncate().text_color(colors.dim))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::BOLD)
                                    .child(SharedString::from(proposal.summary.clone())),
                            ),
                    )
                    .child(answers.max_w_full().ml_auto()),
            )
            .children(self.message_to_an_agent(key, &proposal.message, look, cx))
            .into_any_element()
    }

    /// Where the user says why they dismiss a proposal, if they want to:
    /// until it is clicked, it is only its hint. Then it takes the keys,
    /// Enter dismisses with what is written there, and Escape gives the keys
    /// back to the terminal.
    fn reason_box(&self, id: u64, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let place = div()
            .id(("reason-of-proposal", id))
            .named(&self.drawn, || "reason-of-proposal".to_owned())
            .relative()
            .w(REASON_WIDTH)
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.line)
            .bg(colors.background)
            // What the user writes there is in their words.
            .theirs();
        match self.reasons.get(&id) {
            Some(reason) => {
                reason.text.update(cx, |text, _| text.fit(box_inks(look)));
                place.child(reason.text.clone()).into_any_element()
            }
            None => place
                .cursor_text()
                .hover(move |style| style.border_color(colors.accent))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.write_reason(id, look, window, cx);
                }))
                .text_color(colors.dim)
                .ours()
                .child(SharedString::from("Reason"))
                .into_any_element(),
        }
    }

    /// Opens the box of why a proposal is dismissed, and gives it the keys.
    fn write_reason(&mut self, id: u64, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| TextBox::new("", "", box_inks(look), cx));
        let subscription =
            cx.subscribe_in(
                &text,
                window,
                move |this, _, event, window, cx| match event {
                    TextBoxEvent::Changed => cx.notify(),
                    TextBoxEvent::Done => this.dismiss_proposal(id, window, cx),
                    TextBoxEvent::Cancelled => this.show_selection(window, cx),
                },
            );
        window.focus(&text.focus_handle(cx), cx);
        let reason = Reason {
            text,
            _subscription: subscription,
        };
        self.reasons.insert(id, reason);
        cx.notify();
    }

    /// What a proposal is started with: what the user chose, or else what was
    /// proposed.
    fn choice_for(&self, proposal: &Proposal) -> AgentChoice {
        let chosen = self.chosen.get(&proposal.id).cloned();
        chosen.unwrap_or_else(|| choice::proposed(proposal))
    }

    /// All of what is chosen, in words.
    fn in_words(&self, choice: &AgentChoice) -> String {
        let agent = choice::agent_label(&self.agents, choice);
        match choice::model_and_effort(&self.agents, choice).as_str() {
            "" => agent,
            rest => format!("{agent}, {rest}"),
        }
    }

    /// The button that starts a proposal, which says with what, in the color
    /// of the agent. Beside it is what changes that: the machine will be
    /// chosen there too (milestone 4).
    fn start_button(
        &self,
        by: &By,
        proposal: &Proposal,
        choice: &AgentChoice,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = proposal.id;
        let (ground, ink) = match look.colors.agent(&choice.agent) {
            Some(agent) => (agent.full, agent.on_full),
            None => (look.colors.accent, look.colors.on_accent),
        };
        let words = choice::model_and_effort(&self.agents, choice);
        let words = format!("Start {words}").trim_end().to_owned();
        let (by, wanted) = (by.clone(), proposal.clone());
        let can_be_changed = choice::can_be_changed(&self.agents);
        let is_open = self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.choice == Some(id));
        div()
            .relative()
            .flex()
            .max_w_full()
            .rounded(px(6.))
            .bg(ground)
            .text_color(ink)
            .child(
                div()
                    .id(("start-proposal", id))
                    .named(&self.drawn, || "start-proposal".to_owned())
                    .relative()
                    .min_w_0()
                    .max_w(START_WIDTH)
                    .truncate()
                    .px(px(14.))
                    .py(px(6.))
                    .rounded_l(px(6.))
                    .when(!can_be_changed, |start| start.rounded_r(px(6.)))
                    .cursor_pointer()
                    .hover(move |style| style.bg(ink.opacity(0.12)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.start_proposal(&by, &wanted, window, cx);
                    }))
                    .child(SharedString::from(words)),
            )
            .when(can_be_changed, |start| {
                start.child(
                    div()
                        .id(("change-proposal", id))
                        .named(&self.drawn, || "change-proposal".to_owned())
                        .relative()
                        .flex()
                        .items_center()
                        .px(px(9.))
                        .rounded_r(px(6.))
                        .border_l_1()
                        .border_color(ink.opacity(0.3))
                        .cursor_pointer()
                        .hover(move |style| style.bg(ink.opacity(0.12)))
                        // As the button goes down: that closes the menu, if it is
                        // open, and the click would find it closed.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.change_proposal(id, !is_open, event.position, window, cx);
                                // What was just given the keys keeps them.
                                window.prevent_default();
                                cx.stop_propagation();
                            }),
                        )
                        .child(marks::chevron(ink)),
                )
            })
            .when(is_open, |start| {
                start.child(self.choice_menu(proposal, choice, look, height, cx))
            })
            .into_any_element()
    }

    /// What a proposal can be started with, under its button. It stays open
    /// while things are chosen: a click elsewhere closes it, and any key.
    fn choice_menu(
        &self,
        proposal: &Proposal,
        choice: &AgentChoice,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = proposal.id;
        let proposed = choice::proposed(proposal);
        let line = || div().my(px(4.)).border_t_1().border_color(colors.line);
        let item = |name: String, words: String, then: AgentChoice, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(name.clone()))
                .named(&self.drawn, || name)
                .relative()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(28.))
                .px(px(12.))
                .py(px(3.))
                .rounded(px(5.))
                .cursor_pointer()
                // Only the ground: it is still under the pointer once it is
                // chosen, where words would keep the color they had.
                .hover(move |style| style.bg(colors.accent.opacity(0.14)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.chosen.insert(id, then.clone());
                    cx.notify();
                }))
                .child(SharedString::from(words))
        };
        let mut items = menu_box(look, cx)
            .min_w(px(220.))
            // Not what is written on the button it is under.
            .text_color(colors.text)
            .max_h(height - AROUND_THE_MENU * 2.)
            .overflow_y_scroll();
        for (index, part) in Part::ALL.into_iter().enumerate() {
            if index > 0 {
                items = items.child(line());
            }
            let heading = small(part.label()).px(px(12.)).text_color(colors.dim);
            items = items.child(heading);
            for entry in choice::entries(part, &self.agents, choice, &proposed) {
                let name = format!("choose-{}:{}", part.label(), entry.label);
                let tick = entry.chosen.then_some("✓");
                items = items.child(item(name, entry.label, entry.then, cx).children(tick));
            }
        }
        if *choice != proposed {
            let words = "Back to what was proposed".to_owned();
            items =
                items
                    .child(line())
                    .child(item("choose-proposed".to_owned(), words, proposed, cx));
        }
        let menu = anchored()
            .anchor(Anchor::TopRight)
            .offset(point(px(0.), px(6.)))
            .snap_to_window_with_margin(AROUND_THE_MENU.on_screen())
            .child(items);
        div()
            .absolute()
            .right_0()
            .bottom_0()
            .child(deferred(menu))
            .into_any_element()
    }

    /// Opens the menu of what a proposal is started with, or closes it.
    fn change_proposal(
        &mut self,
        id: u64,
        open: bool,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if open {
            self.menu = Some(Menu {
                at,
                actions: Vec::new(),
                choice: Some(id),
            });
            // The next key closes it, and is not for the terminal.
            window.focus(&self.focus_handle, cx);
        } else {
            self.menu = None;
            self.show_selection(window, cx);
        }
        cx.notify();
    }

    /// Forgets what was chosen for proposals that are gone, and closes the
    /// menu of one: the next key is for the terminal again.
    pub(super) fn forget_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let of_tabs = self.sessions.iter().flat_map(|tab| &tab.proposals);
        let left = self
            .worktrees
            .iter()
            .flat_map(|worktree| &worktree.proposals);
        let there: Vec<u64> = of_tabs.chain(left).map(|proposal| proposal.id).collect();
        self.chosen.retain(|id, _| there.contains(id));
        // Its box goes with it, and the keys it had go back to the terminal.
        let gone = self.reasons.keys().filter(|id| !there.contains(id));
        let gone: Vec<u64> = gone.copied().collect();
        let mut had_the_keys = false;
        for id in gone {
            if let Some(reason) = self.reasons.remove(&id) {
                had_the_keys |= reason.text.focus_handle(cx).is_focused(window);
            }
        }
        if had_the_keys {
            self.show_selection(window, cx);
        }
        let choosing = self.menu.as_ref().and_then(|menu| menu.choice);
        if choosing.is_some_and(|id| !there.contains(&id)) {
            self.menu = None;
            self.show_selection(window, cx);
        }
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
                        .child(small(words).ours().text_color(colors.dim))
                })
                .into_any_element(),
        )
    }

    /// Starts what an agent proposed, away from the UI thread. What is shown
    /// stays: whoever is in the middle of something else goes on with it,
    /// and the new worktree appears in the list.
    fn start_proposal(
        &mut self,
        by: &By,
        proposal: &Proposal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // On the computer of the agent that proposed it, with what that
        // computer offers.
        let computer = self.computer_of(&by.name);
        let daemons = self.daemons();
        if daemons.client(&computer).is_err() {
            return;
        }
        let (id, name) = (proposal.id, proposal.name.clone());
        if !self.accepted.insert(id) {
            return;
        }
        cx.notify();
        let choice = self.choice_for(proposal);
        let agents = self.agents_of(&by.name);
        let agent = agents.iter().find(|agent| agent.name == choice.agent);
        let mut create = CreateSession {
            proposal: id,
            choice: Some(choice.clone()),
            program: agent.map(|agent| agent.program.clone()).unwrap_or_default(),
            conversation: settings::current(cx).conversations
                && agent.is_some_and(|agent| agent.converses),
            // As that of the agent that proposed it, until it is shown.
            size: by.size.unwrap_or_default(),
            ..session_to_create(&[])
        };
        if !computer.is_here() {
            // The directory is that of the proposal, there.
            create.cwd.clear();
        }
        let starting =
            cx.background_spawn(async move { daemons.create_unattended(&computer, create) });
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

    /// Dismisses a proposal, with what is written in its box, which tells
    /// its agent why.
    fn dismiss_proposal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let daemons = self.daemons();
        let reason = self.reasons.get(&id);
        let reason = reason.map(|reason| reason.text.read(cx).text().trim().to_owned());
        let reason = reason.unwrap_or_default();
        let dismissing = cx.background_spawn(async move { daemons.dismiss_proposal(id, &reason) });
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
