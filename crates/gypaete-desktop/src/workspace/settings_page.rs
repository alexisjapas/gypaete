//! The settings, which are shown in the place of a terminal: how the window
//! is drawn, and which agents are offered and which one is started first.

use gpui::{AnyElement, ClickEvent, Context, Div, Point, SharedString, Window, div, prelude::*};
use gypaete_client::AgentInfo;

use super::look::{Look, SECTION_TITLE_SIZE, button, chip, small, small_said, tick_box};
use super::{Said, Workspace};
use crate::describe;
use crate::drawn::Named as _;
use crate::settings::{self, Frame};
use crate::theme::{PAGE_TITLE_SIZE, TITLE_FONT, Words};
use crate::voices::Voices;
use crate::zoom::px;

impl Workspace {
    pub(crate) fn list_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.listing_agents {
            self.listing_agents_again = true;
            return;
        }
        self.listing_agents = true;
        let path = self.connector.agents_path.clone().unwrap_or_else(|| {
            crate::environment::for_a_session()
                .into_iter()
                .find(|(name, _)| name == "PATH")
                .map(|(_, path)| path)
                .unwrap_or_default()
        });
        let listing = cx.background_spawn(async move { client.list_agents(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing_agents = false;
                match listed {
                    Ok(agents) => {
                        this.agents = agents;
                        this.agents_unknown = None;
                    }
                    // A daemon older than this window, for one: no agent
                    // is offered, and a terminal still is. Why is said
                    // where the agents are chosen.
                    Err(error) => {
                        let reason = describe(&error);
                        log::warn!("cannot list the agents: {reason}");
                        this.agents.clear();
                        this.agents_unknown = Some(reason);
                    }
                }
                if std::mem::take(&mut this.listing_agents_again) {
                    this.list_agents(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the agents in the place of the terminal, for the user to
    /// choose among them, and asks the daemon for them again: one may have
    /// been installed since.
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        self.in_settings = true;
        self.others.shown = false;
        self.list_agents(window, cx);
        self.read_leak_settings(cx);
        self.list_voice_models(cx);
        self.voice.scroll.set_offset(Point::default());
        // What is typed is not for the terminal that is hidden.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Offers an agent where something is started, or no longer does. One
    /// that is no longer offered is no longer the one that is preferred.
    pub(crate) fn offer_agent(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut offered = self.offered();
        let mut preferred = self.preferred();
        match offered.iter().position(|known| known == name) {
            Some(index) => {
                offered.remove(index);
                if preferred == name {
                    preferred.clear();
                }
            }
            None => offered.push(name.to_owned()),
        }
        self.set_agents(offered, preferred, window, cx);
    }

    /// Makes an agent the one that is started where no choice is given,
    /// which it is offered for; asked of the one that is already, none is.
    pub(crate) fn prefer_agent(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut offered = self.offered();
        let preferred = if self.preferred() == name {
            String::new()
        } else {
            if !offered.iter().any(|known| known == name) {
                offered.push(name.to_owned());
            }
            name.to_owned()
        };
        self.set_agents(offered, preferred, window, cx);
    }

    /// The names of the agents that are offered.
    fn offered(&self) -> Vec<String> {
        let offered = self.agents.iter().filter(|agent| agent.offered);
        offered.map(|agent| agent.name.clone()).collect()
    }

    /// The name of the agent that is preferred, or nothing.
    fn preferred(&self) -> String {
        let preferred = self.agents.iter().find(|agent| agent.preferred);
        preferred
            .map(|agent| agent.name.clone())
            .unwrap_or_default()
    }

    /// Has the daemon keep a choice of agents, away from the UI thread. It
    /// tells every window when it has: the list is asked for again then. A
    /// refusal is said.
    fn set_agents(
        &mut self,
        offered: Vec<String>,
        preferred: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let setting = cx.background_spawn(async move { client.set_agents(&offered, &preferred) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = setting.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let refusal = Said::Refusal {
                        what: "The choice of agents cannot be kept".to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }

    /// Closes the choice of agents: what it took the place of is shown.
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.in_settings = false;
        self.show_selection(window, cx);
    }

    /// The settings, in the place of the terminal. They all have one shape:
    /// a group is a title and a box, and a setting is a line of it, with what
    /// it is called and what it does on the left, and what chooses on the
    /// right. An agent is a line as any other.
    pub(super) fn settings_page(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let mut agents: Vec<AnyElement> = self
            .agents
            .iter()
            .enumerate()
            .map(|(index, agent)| self.agent_setting(index, agent, look, cx))
            .collect();
        if let Some(reason) = &self.agents_unknown {
            let words = format!("The agents cannot be listed: {reason}");
            agents.push(
                setting(words, "", look)
                    .text_color(colors.failed)
                    .into_any_element(),
            );
        } else if agents.is_empty() {
            let words = "The daemon listed none.";
            agents.push(
                setting(words, "", look)
                    .text_color(colors.dim)
                    .into_any_element(),
            );
        }
        if self.agents.iter().any(|agent| agent.converses) {
            agents.push(self.conversations_setting(look, cx));
        }
        let window = vec![
            self.frame_setting(look, cx),
            self.animations_setting(look, cx),
            self.fetches_setting(look, cx),
        ];
        let done = button("settings-done", "Done", true, look).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.close_settings(window, cx)),
        );
        let page = div()
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .gap(if look.compact { px(12.) } else { px(22.) })
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(PAGE_TITLE_SIZE)
                    .child("Settings"),
            )
            .child(settings_group("Window", None, window, look))
            .child(settings_group(
                "Agents",
                Some(
                    "Those that are ticked are offered where a tab is opened. The preferred \
                     one is started by the + of a repository, in a new worktree.",
                ),
                agents,
                look,
            ))
            .child(self.voice_settings(look, cx))
            .children(self.leak_settings(look, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(done)
                    .child(small("Esc closes this too").text_color(colors.dim)),
            )
            .child(div().flex().child(self.version_line(look, cx)));
        div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.voice.scroll)
            .flex()
            .flex_col()
            .items_center()
            .p(if look.compact { px(14.) } else { px(32.) })
            .child(page)
            .into_any_element()
    }

    /// Who draws the title and the buttons of the window: one of three.
    fn frame_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let chosen = settings::current(cx).frame;
        let does = match chosen {
            // The desktop has the last word.
            Frame::Desktop if look.around.ours => {
                "This desktop draws none: the window has its own."
            }
            Frame::Desktop => "Those the desktop gives every window.",
            Frame::Own => {
                "At the end of the tabs. The window is moved by what is empty beside them."
            }
            Frame::Bare => {
                "None. The keys of the desktop close the window, or its menu: a right click \
                 beside the tabs."
            }
        };
        let choices = Frame::ALL.into_iter().enumerate().map(|(index, frame)| {
            let words = match frame {
                Frame::Desktop => "Native",
                Frame::Own => "Gypaete's own",
                Frame::Bare => "None",
            };
            chip(("frame", index), frame == chosen, look)
                .named(&self.drawn, || format!("frame:{index}"))
                .py(px(1.))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set(|settings| settings.frame = frame, window, cx);
                }))
                .child(small(words).ours())
        });
        setting("Title and buttons", does, look)
            .child(chooses().children(choices))
            .into_any_element()
    }

    fn animations_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        ticked_by_a_click(
            setting(
                "Animations",
                "The mark of an agent that works turns, and a vulture comes for a worktree that goes.",
                look,
            ),
            look,
        )
        .id("animations")
        .named(&self.drawn, || "animations".to_owned())
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.set(
                |settings| settings.animations = !settings.animations,
                window,
                cx,
            );
        }))
        .child(chooses().child(tick_box(look.moves, look)))
        .into_any_element()
    }

    fn conversations_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let can = self.agents.iter().filter(|agent| agent.converses);
        let can: Vec<&str> = can.map(|agent| agent.label.as_str()).collect();
        let about = format!(
            "On trial. {} starts without its terminal, and Gypaete draws what it says and does. A \
             button shows its terminal.",
            can.join(", ")
        );
        ticked_by_a_click(setting("Draw the conversation", about, look), look)
            .id("conversations")
            .named(&self.drawn, || "conversations".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.set(
                    |settings| settings.conversations = !settings.conversations,
                    window,
                    cx,
                );
            }))
            .child(chooses().child(tick_box(settings::current(cx).conversations, look)))
            .into_any_element()
    }

    fn fetches_setting(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let fetches = settings::current(cx).fetches;
        ticked_by_a_click(
            setting(
                "Fetch from remotes",
                "Every five minutes, so that what others pushed is known. Nothing is pulled.",
                look,
            ),
            look,
        )
        .id("fetches")
        .named(&self.drawn, || "fetches".to_owned())
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.set(|settings| settings.fetches = !settings.fetches, window, cx);
        }))
        .child(chooses().child(tick_box(fetches, look)))
        .into_any_element()
    }

    /// An agent: whether it is offered, and whether it is the one that is
    /// preferred.
    fn agent_setting(
        &self,
        index: usize,
        agent: &AgentInfo,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (to_offer, to_prefer) = (agent.name.clone(), agent.name.clone());
        let status = if agent.reports_status {
            "Reports its status"
        } else {
            "Status not shown"
        };
        let does = if agent.installed {
            Voices::ours(status).then_theirs(&agent.program)
        } else {
            Voices::ours("Not installed")
        };
        let prefers = agent.installed.then(|| {
            chip(("prefer-agent", index), agent.preferred, look)
                .named(&self.drawn, || format!("prefer:{}", agent.name))
                .py(px(1.))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    // The line under it is for something else.
                    cx.stop_propagation();
                    this.prefer_agent(&to_prefer, window, cx);
                }))
                .child(small(if agent.preferred {
                    "preferred"
                } else {
                    "prefer"
                }))
        });
        let line = setting(agent.label.clone(), does, look);
        let tick =
            tick_box(agent.offered, look).named(&self.drawn, || format!("offer:{}", agent.name));
        let line = line.child(chooses().children(prefers).child(tick));
        // One that is no longer installed can still be taken away.
        if !agent.installed && !agent.offered {
            return line.opacity(0.55).into_any_element();
        }
        ticked_by_a_click(line, look)
            .id(("offer-agent", index))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.offer_agent(&to_offer, window, cx);
            }))
            .into_any_element()
    }
}

/// Settings that go together: a title, what there is to know of them all,
/// and a box where each is a line.
pub(super) fn settings_group(
    title: &'static str,
    about: Option<&'static str>,
    lines: Vec<AnyElement>,
    look: Look,
) -> Div {
    let colors = look.colors;
    let lines = lines.into_iter().enumerate().map(|(index, line)| {
        div()
            .when(index > 0, |line| {
                line.border_t_1().border_color(colors.line)
            })
            .child(line)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .font_family(TITLE_FONT)
                .text_size(SECTION_TITLE_SIZE)
                .child(title),
        )
        .children(about.map(|about| small(about).text_color(colors.dim)))
        .child(
            div()
                .mt(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.raised)
                .children(lines),
        )
}

/// A line of the settings: what it is called and, under it, what it does.
/// What chooses comes after, at the end of the line, or under the words when
/// both do not fit.
pub(super) fn setting(name: impl Into<SharedString>, does: impl Into<Voices>, look: Look) -> Div {
    let does = does.into();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(6.))
        .px(px(14.))
        .py(px(9.))
        .child(
            div()
                .flex_grow(1.)
                .flex_basis(px(150.))
                .min_w_0()
                .child(div().ours().child(name.into()))
                .when(!does.is_empty(), |words| {
                    words.child(small_said(does).text_color(look.colors.dim))
                }),
        )
}

/// What chooses, at the end of a line of the settings.
pub(super) fn chooses() -> Div {
    div()
        .flex_shrink_0()
        .ml_auto()
        .flex()
        .items_center()
        .gap(px(8.))
}

/// A line of the settings that a click anywhere on it ticks.
pub(super) fn ticked_by_a_click(line: Div, look: Look) -> Div {
    line.cursor_pointer()
        .hover(move |style| style.text_color(look.colors.title_on_stone))
}
