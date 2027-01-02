//! The conversation with the agent of the main working tree, on the page of
//! its project: the user leads the project from there, without leaving what
//! they see of it.
//!
//! It is the one of the tab of that agent, and not a copy: the page covers
//! the terminals, so that it is never in both at once, and what is being
//! written, what is unfolded and how far it is scrolled go from one to the
//! other. It is to the right of the page, as wide as the user makes it, or
//! put away. A window that is too narrow for both has a line of it under the
//! page, which opens in its place.
//!
//! Where no agent is in the main working tree, what is written starts one.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, EmptyView, Entity, FocusHandle,
    Focusable as _, MouseButton, Pixels, SharedString, Stateful, Subscription, Window, div,
    prelude::*,
};
use gypaete_client::{AgentInfo, CreateSession, SessionId, SessionInfo};

use crate::dictated::Heard;
use crate::drawn::Named as _;
use crate::marks::{self, EDGE, MARK, PanelSign};
use crate::places::Place;
use crate::status::{self, Mark};
use crate::terminal_view::{Open, TerminalView, ViewEvent};
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::{TITLE_FONT, Words as _};
use crate::workspace::beside::{SideEdge, sign_button};
use crate::workspace::look::{
    DIVIDER_WIDTH, Look, SECTION_TITLE_SIZE, TEXT_SIZE, Tip, button, main_button, small,
};
use crate::workspace::questions::{box_inks, now_unix_ms};
use crate::workspace::talk::Above;
#[cfg(test)]
use crate::workspace::talk::TalkView;
use crate::workspace::voice::dictate_button;
use crate::workspace::{Shown, Workspace, session_to_create};
use crate::zoom::{self, Px, px};

/// The least the page keeps, and the least the conversation has.
const PAGE: Pixels = gpui::px(420.);
const LEAST: Pixels = gpui::px(340.);
/// What the conversation has of the room when nobody chose.
const SHARE: f32 = 0.36;
/// What is on both sides of what is written there.
const SIDES: Px = Px(20.);
/// How high what starts an agent is at most: it scrolls beyond.
const WRITTEN_HEIGHT: Px = Px(220.);
const LINE_HEIGHT: Px = Px(84.);

/// Where the conversation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    /// To the right of the page.
    Beside,
    /// The user put it away.
    Away,
    /// A line under the page, as there is no room for both.
    Line,
    /// In the place of the page, from that line.
    Whole,
}

/// An agent that is being started on what was written.
struct Starting {
    request: String,
    /// What was dictated of it.
    heard: Heard,
    shown: Shown,
}

#[derive(Default)]
pub(in crate::workspace) struct Conversation {
    /// The user put it away, where there is room for it.
    pub(in crate::workspace) away: bool,
    /// What the user gave it of the room. `None` for the standard share.
    pub(in crate::workspace) share: Option<f32>,
    /// It was opened from its line.
    unfolded: bool,
    /// What is typed is for it, and not for the page.
    has_keys: bool,
    /// What is written where there is no agent yet, by project.
    boxes: HashMap<String, (Entity<TextBox>, Subscription)>,
    starting: HashMap<String, Starting>,
    /// Why the last one could not be started.
    problems: HashMap<String, String>,
    /// The agent that leaves its terminal for it.
    switching: Option<SessionId>,
    /// Its agent did something to the topics: a new one is looked at once
    /// the page is told.
    pub(super) looks_for_topics: bool,
    /// One the page was told of since it was opened, and that was not looked
    /// at for that.
    pub(super) added: Option<String>,
    /// Since when the page is open. What was done to the topics before is not
    /// news. An agent that the page starts can do so before it is heard of.
    since_unix_ms: u64,
}

impl Conversation {
    pub(super) fn kept(away: bool, share: Option<f32>) -> Self {
        Self {
            away,
            share: share.filter(|share| (0.0..=1.0).contains(share)),
            ..Self::default()
        }
    }

    /// The page is left, or another one is opened.
    pub(super) fn leave(&mut self) {
        self.unfolded = false;
        self.has_keys = false;
        self.looks_for_topics = false;
        self.added = None;
        self.since_unix_ms = now_unix_ms();
    }

    /// Where it is in so much room, without zoom.
    fn spot(&self, room: Pixels) -> Spot {
        if room < PAGE + LEAST {
            if self.unfolded {
                Spot::Whole
            } else {
                Spot::Line
            }
        } else if self.away {
            Spot::Away
        } else {
            Spot::Beside
        }
    }

    /// How wide it is beside the page in so much room, without zoom.
    fn width(&self, room: Pixels) -> Pixels {
        let wanted = room * self.share.unwrap_or(SHARE);
        wanted.clamp(LEAST, (room - PAGE).max(LEAST)).round()
    }

    fn drag(&mut self, width: Pixels, room: Pixels) {
        if self.spot(room) == Spot::Beside {
            let width = width.clamp(LEAST, (room - PAGE).max(LEAST));
            self.share = Some(width / room);
        }
    }
}

/// What there is to show of the conversation.
enum Talks<'a> {
    /// The view of a session, or of one that is being started.
    View(&'a Entity<TerminalView>),
    /// Its session is there, and its view comes with the next frame.
    Soon,
    Stopped(&'a SessionInfo, Option<String>),
    /// Its agent runs in its terminal.
    InTerminal(&'a SessionInfo),
    /// The computer of the project does not answer.
    Unreachable,
    Nobody,
}

impl Workspace {
    /// Where the conversation is, if the page of a project is shown.
    pub(crate) fn conversation_spot(&self) -> Option<Spot> {
        let is_there = self.project_shown().is_some() && !self.decision_shown();
        let room = zoom::without(self.beside.room());
        is_there.then(|| self.projects.conversation.spot(room))
    }

    /// What the page of a project has of the room, on the screen.
    pub(super) fn room_of_page(&self) -> Pixels {
        let room = self.beside.room();
        match self.conversation_spot() {
            Some(Spot::Beside) => room - self.conversation_width(),
            _ => room,
        }
    }

    fn conversation_width(&self) -> Pixels {
        let room = zoom::without(self.beside.room());
        let width = self.projects.conversation.width(room);
        (width * zoom::factor()).round()
    }

    /// The agent the project is led with: one of its main working tree that
    /// runs. One that is talked to rather than in its terminal, then the one
    /// that was looked at last.
    pub(crate) fn main_agent(&self) -> Option<&SessionInfo> {
        let project = self.project_shown()?;
        let here = Place::new(project, "");
        let shown_as = self.others.shown_as(project);
        let leads = |tab: &&SessionInfo| {
            !tab.agent.is_empty()
                && tab.exit.is_none()
                && !tab.is_reviewer()
                && !Place::of(tab).is_attached()
                && self.others.shown_as(&tab.repository) == shown_as
        };
        let looked_at = |tab: &SessionInfo| self.looked_at.iter().position(|id| *id == tab.id);
        self.sessions.iter().filter(leads).max_by_key(|tab| {
            (
                !tab.stopped,
                tab.conversation,
                self.converses(tab),
                here.holds(tab),
                looked_at(tab),
                tab.created_unix_ms,
            )
        })
    }

    /// The agent that what is written starts where there is none: one that
    /// can be talked to, the preferred one first.
    fn agent_to_talk_to(&self, project: &str) -> Option<&AgentInfo> {
        let agents = self.agents_of(project).iter();
        agents
            .filter(|agent| {
                agent.installed && agent.offered && agent.converses && agent.takes_a_request
            })
            .max_by_key(|agent| agent.preferred)
    }

    fn talks(&self, cx: &App) -> Talks<'_> {
        let Some(project) = self.project_shown() else {
            return Talks::Nobody;
        };
        let conversation = &self.projects.conversation;
        if let Some(starting) = conversation.starting.get(project) {
            return Talks::View(&starting.shown.view);
        }
        let Some(tab) = self.main_agent() else {
            return if self.answers(project) {
                Talks::Nobody
            } else {
                Talks::Unreachable
            };
        };
        let view = self.views.get(&tab.id).map(|shown| &shown.view);
        if tab.stopped {
            let failure = view.and_then(|view| view.read(cx).failure().map(str::to_owned));
            return match view {
                Some(view) if failure.is_none() => Talks::View(view),
                _ => Talks::Stopped(tab, failure),
            };
        }
        if !tab.conversation && conversation.switching.as_ref() != Some(&tab.id) {
            return Talks::InTerminal(tab);
        }
        match view {
            Some(view) => Talks::View(view),
            None if self.answers(tab.id.as_str()) => Talks::Soon,
            None => Talks::Unreachable,
        }
    }

    /// The session whose conversation is read on the page.
    pub(crate) fn talked_to(&self) -> Option<&SessionId> {
        let is_drawn = matches!(self.conversation_spot()?, Spot::Beside | Spot::Whole);
        let tab = self.main_agent().filter(|tab| tab.conversation)?;
        (is_drawn && self.views.contains_key(&tab.id)).then_some(&tab.id)
    }

    /// The conversation of the agent the page talks with.
    #[cfg(test)]
    pub(crate) fn main_talk<'a>(&'a self, cx: &'a App) -> Option<&'a Entity<TalkView>> {
        let view = &self.views.get(&self.main_agent()?.id)?.view;
        view.read(cx).talk()
    }

    /// Opens the view of the agent the page talks with, when it has none yet,
    /// and has where to write without one.
    pub(in crate::workspace) fn attend_main_agent(
        &mut self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.conversation_spot(), Some(spot) if spot != Spot::Away) {
            return;
        }
        self.have_a_box(look, window, cx);
        if matches!(self.talks(cx), Talks::Soon)
            && let Some(session) = self.main_agent().map(|tab| tab.id.clone())
        {
            self.attach(session, window, cx);
        }
    }

    // ---------------------------------------------------------------- Keys

    fn conversation_focus(&self, cx: &App) -> Option<FocusHandle> {
        match self.talks(cx) {
            Talks::View(view) => Some(view.read(cx).focus_handle.clone()),
            Talks::Nobody => {
                let (text, _) = self
                    .projects
                    .conversation
                    .boxes
                    .get(self.project_shown()?)?;
                Some(text.focus_handle(cx))
            }
            _ => None,
        }
    }

    /// Whether what is typed goes to the conversation now.
    pub(in crate::workspace) fn conversation_has_keys(&self, window: &Window, cx: &App) -> bool {
        if !matches!(self.conversation_spot(), Some(spot) if spot != Spot::Away) {
            return false;
        }
        let of_talk = match self.talks(cx) {
            Talks::View(view) => view.read(cx).talk().map(|talk| talk.focus_handle(cx)),
            _ => None,
        };
        let mut handles = self.conversation_focus(cx).into_iter().chain(of_talk);
        handles.any(|handle| handle.is_focused(window))
    }

    /// Notes who has the keys, in this frame: what the window asks takes them
    /// for a while, and gives them back.
    pub(in crate::workspace) fn note_the_keys_of_conversation(
        &mut self,
        window: &Window,
        cx: &App,
    ) {
        if self.conversation_has_keys(window, cx) {
            self.projects.conversation.has_keys = true;
        } else if self.focus_handle.is_focused(window) && !self.is_asking() {
            self.projects.conversation.has_keys = false;
        }
    }

    /// What has the keys on the page of a project, when that is not the page.
    pub(in crate::workspace) fn focus_on_page(&self, cx: &App) -> Option<FocusHandle> {
        let has_keys = self.projects.conversation.has_keys && self.conversation_spot().is_some();
        has_keys.then(|| self.conversation_focus(cx)).flatten()
    }

    /// A key while the page is shown: whether it is for the conversation, or
    /// was for what it is in.
    pub(in crate::workspace) fn conversation_key(
        &mut self,
        key: &str,
        held: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let has_keys = self.conversation_has_keys(window, cx);
        let is_whole = self.conversation_spot() == Some(Spot::Whole);
        if key != "escape" || held.modified() {
            return has_keys && !held.control;
        }
        let is_for_it = match self.talks(cx) {
            Talks::View(view) => {
                let talk = view.read(cx).talk();
                talk.is_some_and(|talk| talk.read(cx).has_a_list_open(cx))
            }
            _ => false,
        };
        // What the agent does goes on: who leaves the box does not mean to
        // stop it, and the button does.
        if has_keys && is_for_it {
            return true;
        }
        if !has_keys && !is_whole {
            return false;
        }
        // The keys go back to the page, and the page to where it was.
        self.projects.conversation.has_keys = false;
        self.projects.conversation.unfolded = false;
        window.focus(&self.focus_handle, cx);
        cx.stop_propagation();
        cx.notify();
        true
    }

    // --------------------------------------------------------------- Doing

    /// Puts the conversation away, or brings it back.
    pub(crate) fn toggle_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conversation = &mut self.projects.conversation;
        conversation.away = !conversation.away;
        conversation.has_keys = false;
        window.focus(&self.focus_handle, cx);
        self.settle_the_page();
        cx.notify();
    }

    /// Opens it from its line, or folds it again.
    fn unfold_conversation(&mut self, unfolded: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.projects.conversation.unfolded = unfolded;
        self.projects.conversation.has_keys = unfolded;
        let focus = self.focus_on_page(cx);
        window.focus(focus.as_ref().unwrap_or(&self.focus_handle), cx);
        cx.notify();
    }

    /// Follows the pointer, which has its edge that far from the right.
    pub(in crate::workspace) fn drag_conversation(&mut self, width: Pixels) {
        let room = zoom::without(self.beside.room());
        let conversation = &mut self.projects.conversation;
        conversation.drag(zoom::without(width), room);
        self.settle_the_page();
    }

    /// What is as wide as the page is laid out again.
    fn settle_the_page(&mut self) {
        let project = self.project_shown().map(str::to_owned);
        if let Some(told) = project.and_then(|project| self.projects.told.get(&project)) {
            told.rows.remeasure();
        }
    }

    /// Starts an agent in the main working tree of the project on what is
    /// written. The page stays: the conversation is in its place on it.
    fn start_main_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_shown().map(str::to_owned) else {
            return;
        };
        let conversation = &self.projects.conversation;
        let text = conversation.boxes.get(&project);
        let request = text.map(|(text, _)| text.read(cx).text().trim().to_owned());
        let request = request.filter(|request| !request.is_empty());
        let main = self.worktree(&Place::new(&project, ""));
        let (Some(request), Some(main), Some(agent)) =
            (request, main, self.agent_to_talk_to(&project))
        else {
            return;
        };
        if conversation.starting.contains_key(&project) || !self.answers(&project) {
            return;
        }
        let (program, cwd) = (agent.program.clone(), main.path.clone());
        let heard = match conversation.boxes.get(&project) {
            Some((text, _)) => text.clone().update(cx, TextBox::take_heard),
            None => Heard::default(),
        };
        // As any message of a conversation: what was corrected is learned
        // from, and the agent is told of what may have been misheard.
        if let Some(heard) = heard.corrected_in(&request) {
            self.learn_from(&heard, &request, Some(cwd.clone()), cx);
        }
        let words = [program, "--".to_owned(), heard.told_in(&request)];
        let create = CreateSession {
            cwd,
            conversation: true,
            ..session_to_create(&words)
        };
        let open = Open::Create(Box::new(create), self.computer_of(&project));
        let shown = self.new_view(open, window, cx);
        window.focus(&shown.view.read(cx).focus_handle.clone(), cx);
        let conversation = &mut self.projects.conversation;
        conversation.problems.remove(&project);
        // The files of the project may have to be trusted first, which a
        // line does not say.
        conversation.unfolded = true;
        conversation.has_keys = true;
        let starting = Starting {
            request,
            heard,
            shown,
        };
        conversation.starting.insert(project, starting);
        cx.notify();
    }

    /// What the view of an agent that is being started from a page says.
    /// Whether it was one.
    pub(in crate::workspace) fn main_agent_began(
        &mut self,
        view: &Entity<TerminalView>,
        event: &ViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let starting = &self.projects.conversation.starting;
        let mut known = starting.iter();
        let Some((project, _)) = known.find(|(_, starting)| starting.shown.view == *view) else {
            return false;
        };
        let project = project.clone();
        let conversation = &mut self.projects.conversation;
        match event {
            ViewEvent::Created(info) => {
                let Some(starting) = conversation.starting.remove(&project) else {
                    return true;
                };
                // Its program ended, and the daemon said so, before this.
                if !self.removed.contains(&info.id) {
                    if self.session(&info.id).is_none() {
                        self.remember(SessionInfo::clone(info));
                    }
                    self.views.insert(info.id.clone(), starting.shown);
                    self.note_who_has_the_answer(info, window, cx);
                }
            }
            ViewEvent::Failed(reason) => {
                // Nothing that was written is lost.
                if let Some(starting) = conversation.starting.remove(&project)
                    && let Some((text, _)) = conversation.boxes.get(&project)
                    && text.read(cx).text().is_empty()
                {
                    text.update(cx, |text, cx| {
                        text.write(&starting.request, cx);
                        text.put_heard(starting.heard);
                    });
                }
                conversation.problems.insert(project, reason.clone());
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The agent of the page did something to the topics, at this time: they
    /// are read again, and a new one is looked at.
    pub(in crate::workspace) fn topics_were_touched(
        &mut self,
        ended_unix_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ended_unix_ms < self.projects.conversation.since_unix_ms {
            return;
        }
        if let Some(project) = self.project_shown().map(str::to_owned) {
            self.projects.conversation.looks_for_topics = true;
            self.read_project(project, window, cx);
        }
    }

    /// Has the agent leave its terminal for the page.
    fn talk_here(&mut self, session: &SessionId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.answers(session.as_str()) {
            return;
        }
        self.projects.conversation.switching = Some(session.clone());
        self.projects.conversation.has_keys = true;
        let open = Open::Switch {
            session: session.clone(),
            conversation: true,
            trusted: false,
        };
        self.show_in_a_new_view(session.clone(), open, window, cx);
    }

    /// It stays in its terminal, or is out of it.
    pub(in crate::workspace) fn was_switched(&mut self) {
        self.projects.conversation.switching = None;
    }

    fn start_again_here(
        &mut self,
        session: &SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.answers(session.as_str()) {
            self.reach_again(session.as_str(), window, cx);
            return;
        }
        self.projects.conversation.has_keys = true;
        let open = Open::Start(session.clone());
        self.show_in_a_new_view(session.clone(), open, window, cx);
    }

    // ------------------------------------------------------------- Drawing

    /// Has the conversations know whether they are drawn on the page of their
    /// project or in their tab: Escape is not for the same thing there. The
    /// page covers the terminals, so that it is the same for all of them.
    pub(in crate::workspace) fn say_where_conversations_are(
        &self,
        on_a_page: bool,
        cx: &mut Context<Self>,
    ) {
        for shown in self.views.values() {
            if let Some(talk) = shown.view.read(cx).talk().cloned() {
                talk.update(cx, |talk, _| talk.draw_on_a_page(on_a_page));
            }
        }
    }

    /// The page of a project, with the conversation where it is.
    pub(in crate::workspace) fn with_conversation(
        &self,
        page: AnyElement,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(spot) = self.conversation_spot().filter(|spot| *spot != Spot::Away) else {
            return page;
        };
        let content = self.conversation(spot, look, window, cx);
        match spot {
            Spot::Away => page,
            Spot::Whole => content,
            Spot::Line => div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(page))
                .child(content)
                .into_any_element(),
            Spot::Beside => div()
                .size_full()
                .flex()
                .child(div().flex_1().min_w_0().h_full().child(page))
                .child(
                    div()
                        .named(&self.drawn, || "conversation-beside".to_owned())
                        .relative()
                        .flex_shrink_0()
                        .w(self.conversation_width())
                        .h_full()
                        .border_l_1()
                        .border_color(look.colors.line)
                        .child(content)
                        .child(self.conversation_edge(look, cx)),
                )
                .into_any_element(),
        }
    }

    fn conversation_edge(&self, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id("conversation-edge")
            .named(&self.drawn, || "conversation-edge".to_owned())
            .absolute()
            .occlude()
            .top_0()
            .left(-(DIVIDER_WIDTH / 2.).round())
            .h_full()
            .w(DIVIDER_WIDTH)
            .cursor_col_resize()
            .hover(move |style| style.bg(colors.accent.opacity(0.35)))
            .on_drag(SideEdge, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.projects.conversation.share = None;
                    this.settle_the_page();
                    cx.notify();
                }
            }))
    }

    fn conversation(
        &self,
        spot: Spot,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The card of what its agent proposes is just over its box, where
        // the eyes are.
        if let Talks::View(view) = self.talks(cx)
            && let Some(talk) = view.read(cx).talk().cloned()
        {
            if spot == Spot::Line {
                talk.update(cx, |talk, _| talk.draw_in_a_line(true));
            } else {
                let workspace = cx.entity().downgrade();
                let above: Above = Rc::new(move |window, cx| {
                    let height = window.viewport_size().height;
                    let drawn = workspace.update(cx, |this, cx| {
                        let look = this.look(window, cx);
                        this.proposed_on_page(look, height, cx)
                    });
                    drawn.ok().flatten()
                });
                talk.update(cx, |talk, _| talk.put_above(above));
            }
        }
        if spot == Spot::Line {
            return self.conversation_line(look, cx);
        }
        let content = self.conversation_content(look, window, cx);
        div()
            .named(&self.drawn, || "conversation-block".to_owned())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.colors.background)
            .text_size(TEXT_SIZE)
            .child(self.conversation_head(spot, look, cx))
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    /// Where something is written for an agent that is not there yet.
    fn have_a_box(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_shown().map(str::to_owned) else {
            return;
        };
        let boxes = &mut self.projects.conversation.boxes;
        let (text, _) = boxes.entry(project).or_insert_with(|| {
            let hint = "Write what you want";
            let text = cx.new(|cx| TextBox::new("", hint, box_inks(look), cx));
            let subscription =
                cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                    TextBoxEvent::Changed => cx.notify(),
                    TextBoxEvent::Done => this.start_main_agent(window, cx),
                    TextBoxEvent::Cancelled => {}
                });
            (text, subscription)
        });
        text.update(cx, |text, _| text.fit(box_inks(look)));
    }

    /// Whose conversation it is, what leads to its tab, and what puts it
    /// away.
    fn conversation_head(&self, spot: Spot, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let tab = self.main_agent();
        let project = self.project_shown().unwrap_or_default();
        let main = self.worktree(&Place::new(project, ""));
        let branch = main.map(|main| main.branch.clone());
        let branch = branch.filter(|branch| !branch.is_empty());
        let agent = tab.and_then(|tab| colors.agent(status::agent(tab)));
        let mark = tab.map(|tab| {
            let mark = self.mark_of_tab(tab);
            let color = match mark {
                Mark::Waiting => colors.gold_text,
                Mark::Working => colors.working,
                Mark::Failed => colors.failed,
                _ => colors.dim,
            };
            self.sized_mark(MARK.on_screen(), mark, color, look)
        });
        let to_tab = tab.map(|tab| {
            let id = tab.id.clone();
            link("open-main-tab", "Open its tab", look)
                .named(&self.drawn, || "open-main-tab".to_owned())
                .relative()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(id.clone(), window, cx);
                }))
        });
        let away =
            if spot == Spot::Whole {
                touchable("fold-conversation", "Back to the page (Escape)", look)
                    .named(&self.drawn, || "fold-conversation".to_owned())
                    .child(marks::chevron(colors.dim))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.unfold_conversation(false, window, cx);
                    }))
            } else {
                sign_button(PanelSign::Close, "Put away", &self.drawn, look).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.toggle_conversation(window, cx),
                ))
            };
        div()
            .relative()
            .flex_shrink_0()
            .pl(SIDES)
            .pr(px(10.))
            .py(px(if look.compact { 3. } else { 9. }))
            .flex()
            .items_center()
            .gap(px(9.))
            .border_b_1()
            .border_color(colors.line)
            .children(agent.map(|agent| {
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(EDGE)
                    .bg(agent.full)
            }))
            .children(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(9.))
                    .children(branch.map(|branch| {
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(TITLE_FONT)
                            .text_size(SECTION_TITLE_SIZE)
                            .child(SharedString::from(branch))
                    }))
                    .child(
                        small("Main working tree")
                            .min_w_0()
                            .truncate()
                            .ours()
                            .text_color(colors.dim),
                    ),
            )
            .children(to_tab)
            .child(away)
    }

    fn conversation_content(
        &self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let height = window.viewport_size().height;
        // A card, over buttons that do something about it.
        let said = |title: &'static str, words: String, buttons: Vec<Stateful<Div>>| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(SIDES)
                .text_center()
                .child(
                    div()
                        .font_family(TITLE_FONT)
                        .text_size(SECTION_TITLE_SIZE)
                        .child(title),
                )
                .child(
                    div()
                        .max_w(px(420.))
                        .text_color(colors.dim)
                        .child(SharedString::from(words)),
                )
                .child(
                    div()
                        .pt(px(4.))
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(8.))
                        .children(buttons),
                )
        };
        let content = match self.talks(cx) {
            // It draws what is proposed itself, over its box.
            Talks::View(view) => return view.clone().into_any_element(),
            Talks::Soon => return div().into_any_element(),
            Talks::Nobody => return self.nobody_yet(look, height, cx),
            Talks::Unreachable => said(
                "Its computer does not answer",
                "The agent there can be talked to once it does.".to_owned(),
                Vec::new(),
            ),
            Talks::Stopped(tab, failure) => {
                let id = tab.id.clone();
                let words = match failure {
                    Some(why) => format!("It could not be started: {why}."),
                    None => "What was said is kept: it goes on from there.".to_owned(),
                };
                let again = button("start-main-again", "Start it again", true, look)
                    .named(&self.drawn, || "start-main-again".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.start_again_here(&id, window, cx);
                    }));
                said("The agent here is stopped", words, vec![again])
            }
            Talks::InTerminal(tab) => {
                let id = tab.id.clone();
                let can = self.to_switch(tab).is_some();
                let here = can.then(|| {
                    button("talk-here", "Talk to it here", true, look)
                        .named(&self.drawn, || "talk-here".to_owned())
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.talk_here(&id, window, cx);
                        }))
                });
                let words = if can {
                    "What it does is in its tab. Here, its terminal closes and the same \
                     conversation goes on."
                } else {
                    "What it does is in its tab: it can only be talked to there."
                };
                let here = here.into_iter().collect();
                said(
                    "The agent here runs in its terminal",
                    words.to_owned(),
                    here,
                )
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(content))
            .children(self.proposed_on_page(look, height, cx))
            .into_any_element()
    }

    /// What is there without an agent: what it would do, and the box that
    /// starts one.
    fn nobody_yet(&self, look: Look, height: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let project = self.project_shown().unwrap_or_default();
        let agent = self.agent_to_talk_to(project);
        let name = crate::computers::bare(project);
        // It is only told of the roadmap where there is one.
        let told = self.projects.told.get(project);
        let no_topics = told.is_some_and(|told| told.topics.are_none());
        let words = what_it_would_do(agent.is_some(), no_topics);
        let problem = self.projects.conversation.problems.get(project);
        let problem = problem.map(|why| {
            small(format!("It was not started: {why}."))
                .named(&self.drawn, || "main-not-started".to_owned())
                .relative()
                .text_color(colors.failed)
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("nobody-yet")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(SIDES)
                    .pt(px(if look.compact { 10. } else { 22. }))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_family(TITLE_FONT)
                            .text_size(SECTION_TITLE_SIZE)
                            .child(SharedString::from(format!("What do you want for {name}?"))),
                    )
                    .child(div().text_color(colors.dim).child(words)),
            )
            .children(self.proposed_on_page(look, height, cx))
            .children(agent.map(|_| {
                div()
                    .flex_shrink_0()
                    .px(SIDES)
                    .pt(px(6.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(problem)
                    .child(
                        written(look)
                            .named(&self.drawn, || "write-to-main".to_owned())
                            .relative()
                            .cursor_text()
                            // All of it is the box, and not only its lines.
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    if let Some(focus) = this.conversation_focus(cx) {
                                        window.focus(&focus, cx);
                                        window.prevent_default();
                                    }
                                }),
                            )
                            .px(px(14.))
                            .pt(px(10.))
                            .pb(px(8.))
                            .child(self.starting_box(WRITTEN_HEIGHT))
                            .child(
                                div()
                                    .pt(px(8.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .children(self.dictate_to_main_button(look, cx))
                                    .child(self.start_main_button(look, cx)),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn starting_box(&self, height: Px) -> Stateful<Div> {
        let boxes = &self.projects.conversation.boxes;
        let text = self.project_shown().and_then(|project| boxes.get(project));
        div()
            .id("written-to-main")
            .max_h(height)
            .overflow_y_scroll()
            .children(text.map(|(text, _)| text.clone()))
    }

    fn start_main_button(&self, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let boxes = &self.projects.conversation.boxes;
        let text = self.project_shown().and_then(|project| boxes.get(project));
        let can = text.is_some_and(|(text, _)| !text.read(cx).text().trim().is_empty());
        main_button("start-main", "Start", can, false, look)
            .named(&self.drawn, || "start-main".to_owned())
            .relative()
            .when(can, |start| {
                start.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_main_agent(window, cx);
                }))
            })
    }

    /// Dictates what an agent is started on, as under the box of any
    /// conversation.
    fn dictate_to_main_button(&self, look: Look, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let boxes = &self.projects.conversation.boxes;
        let (text, _) = boxes.get(self.project_shown()?)?;
        let text = text.clone();
        let button = dictate_button(text.read(cx).is_dictated(), &self.drawn, look);
        Some(
            button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&text.focus_handle(cx), cx);
                this.dictate(Some(text.clone()), None, window, cx);
            })),
        )
    }

    /// What is left of it under a narrow page: where the conversation is, in
    /// one line that opens it, and the box.
    fn conversation_line(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let project = self.project_shown().unwrap_or_default();
        let quiet = |words: &str| (None, words.to_owned());
        let talk = match self.talks(cx) {
            Talks::View(view) => view.read(cx).talk().cloned(),
            _ => None,
        };
        let (mark, words) = match (self.talks(cx), &talk) {
            (Talks::View(_), Some(talk)) => {
                let (mark, words) = talk.update(cx, |talk, cx| talk.now_in_a_line(cx));
                (Some(mark), words)
            }
            (Talks::View(_) | Talks::Soon, _) => (Some(Mark::Working), "Starting".to_owned()),
            (Talks::Stopped(..), _) => quiet("The agent of main is stopped"),
            (Talks::InTerminal(_), _) => quiet("The agent of main runs in its terminal"),
            (Talks::Unreachable, _) => quiet("Its computer does not answer"),
            (Talks::Nobody, _) => {
                let name = crate::computers::bare(project);
                (None, format!("What do you want for {name}?"))
            }
        };
        let is_nobody = matches!(self.talks(cx), Talks::Nobody);
        let proposes = self.main_agent().and_then(status::proposes);
        let waits = mark == Some(Mark::Waiting);
        let color = match mark {
            Some(Mark::Waiting) => colors.gold_text,
            Some(Mark::Working) => colors.working,
            Some(Mark::Failed) => colors.failed,
            _ => colors.dim,
        };
        let opens = div()
            .id("unfold-conversation")
            .named(&self.drawn, || "unfold-conversation".to_owned())
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .text_color(if waits { colors.gold_text } else { colors.text })
            .hover(move |style| style.text_color(colors.accent))
            .tooltip(Tip::ours("Open the conversation".to_owned(), look))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.unfold_conversation(true, window, cx);
            }))
            .children(mark.map(|mark| self.sized_mark(px(14.), mark, color, look)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(words)),
            )
            .children(proposes.map(|proposes| {
                small(proposes)
                    .flex_shrink_0()
                    .ours()
                    .text_color(colors.dim)
            }))
            .child(marks::chevron_up(colors.dim));
        let can_start = is_nobody && self.agent_to_talk_to(project).is_some();
        let starts = can_start.then(|| {
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(
                    written(look)
                        .named(&self.drawn, || "write-to-main".to_owned())
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .px(px(12.))
                        .py(px(5.))
                        .child(self.starting_box(LINE_HEIGHT)),
                )
                .children(self.dictate_to_main_button(look, cx))
                .child(self.start_main_button(look, cx))
        });
        div()
            .named(&self.drawn, || "conversation-line".to_owned())
            .relative()
            .flex_shrink_0()
            .px(px(14.))
            .pt(px(7.))
            .pb(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .bg(colors.background)
            .border_t_1()
            .border_color(colors.line)
            .text_size(TEXT_SIZE)
            .child(opens)
            .children(talk)
            .children(starts)
            .into_any_element()
    }
}

/// What an agent of the main working tree is for, where there is none: no more
/// than what it is told to do there.
fn what_it_would_do(can_start: bool, no_topics: bool) -> &'static str {
    match (can_start, no_topics) {
        (false, _) => {
            "No agent that can be talked to here is installed and offered: the settings say which \
             are."
        }
        (true, false) => {
            "No agent is in the main working tree. What you write starts one there: it adds \
             topics to the roadmap, proposes agents for them and says where things are."
        }
        (true, true) => {
            "No agent is in the main working tree. What you write starts one there: it proposes \
             agents for what you want and says where things are. There is no roadmap yet: \
             \u{201c}Setup\u{201d} has an agent write the first topics, and this one adds to them \
             from then on."
        }
    }
}

/// The box of what is written.
fn written(look: Look) -> Div {
    div()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(look.colors.line)
        .bg(look.colors.raised)
        .text_color(look.colors.text)
}

/// Words that lead somewhere.
fn link(id: &'static str, words: &'static str, look: Look) -> Stateful<Div> {
    let colors = look.colors;
    small(words)
        .id(id)
        .flex_shrink_0()
        .text_color(colors.dim)
        .border_b_1()
        .border_color(colors.line)
        .cursor_pointer()
        .ours()
        .hover(move |style| style.text_color(colors.text).border_color(colors.accent))
}

/// A button that is a sign alone, as those of a page on the side.
fn touchable(id: impl Into<ElementId>, tip: &'static str, look: Look) -> Stateful<Div> {
    let colors = look.colors;
    div()
        .id(id)
        .relative()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(crate::workspace::look::touched(&colors)))
        .tooltip(Tip::of(tip.to_owned(), look))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_promised_of_a_roadmap_that_is_not_there() {
        let adds = |words: &str| words.contains("it adds topics");
        assert!(adds(what_it_would_do(true, false)));
        assert!(!adds(what_it_would_do(true, true)));
        assert!(what_it_would_do(true, true).contains("no roadmap yet"));
        assert!(what_it_would_do(false, true).contains("the settings say which"));
    }

    #[test]
    fn a_narrow_window_has_a_line_of_it_and_a_wide_one_has_it_beside() {
        let mut conversation = Conversation::default();
        let (wide, narrow) = (gpui::px(1_200.), gpui::px(700.));
        assert_eq!(conversation.spot(wide), Spot::Beside);
        assert_eq!(conversation.spot(narrow), Spot::Line);
        conversation.unfolded = true;
        assert_eq!(conversation.spot(narrow), Spot::Whole);
        // Put away, the line stays: it is all there is to open it with.
        conversation.leave();
        conversation.away = true;
        assert_eq!(conversation.spot(wide), Spot::Away);
        assert_eq!(conversation.spot(narrow), Spot::Line);
    }

    #[test]
    fn the_page_and_the_conversation_keep_room_for_what_they_say() {
        let mut conversation = Conversation::default();
        let room = gpui::px(1_000.);
        assert_eq!(conversation.width(room), gpui::px(360.));
        conversation.drag(gpui::px(900.), room);
        assert_eq!(conversation.width(room), room - PAGE);
        conversation.drag(gpui::px(10.), room);
        assert_eq!(conversation.width(room), LEAST);
        // It follows the window that gets wider.
        conversation.drag(gpui::px(500.), room);
        assert_eq!(conversation.width(gpui::px(2_000.)), gpui::px(1_000.));
        assert_eq!(Conversation::kept(false, Some(f32::NAN)).share, None);
    }
}
