//! What the window says or asks over everything else, until it is answered:
//! what cannot be done, and what is about to be removed, merged or closed.

use gpui::{
    ClickEvent, Context, Div, MouseButton, MouseDownEvent, SharedString, Stateful, Window,
    deferred, div, prelude::*,
};
use gypaete_client::{Comparison, Leaks, PullRequestState, ReviewStep, SessionId};

use super::look::{Look, TITLE_SIZE, asked, button, main_button, small, tabs_in_words, tick_box};
use super::project::Several;
use super::questions::left_open;
use super::remains::{Clearing, IGNORED, UNSEEN};
use super::repositories::Removing;
use super::together::Picks;
use super::{End, Workspace};
use crate::computers::computer_of;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::status::{self, Mark};
use crate::theme::TITLE_FONT;
use crate::voices::Voices;
use crate::zoom::{Px, px};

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
    /// A paired computer is about to be forgotten (ADR 0051): Enter does
    /// it, any other key does not.
    ForgettingComputer(String),
    /// A model that writes what is said is about to be taken away: Enter
    /// does it, any other key does not.
    RemovingVoice { name: String, title: String },
    /// All that was learned from what the user corrected is about to be
    /// forgotten: Enter does it, any other key does not.
    ForgettingCorrections,
    /// Worktrees are about to be merged at once: Enter does it, any other
    /// key does not.
    Together(Box<Picks>),
    /// Worktrees that are finished are about to be removed: Enter does it,
    /// any other key does not.
    Clearing(Box<Clearing>),
    /// Agents are about to be started on several topics: Enter does it, any
    /// other key does not.
    Several(Box<Several>),
    /// Such a merge is about to be given up, with what an agent did for it:
    /// Enter does it, any other key does not.
    GivingUp { repository: String },
    /// A branch is about to be pushed with something that should perhaps not
    /// leave this computer, or that could not be looked at. It comes by
    /// itself, long after the click: the keys stay for what they were for,
    /// and only its buttons answer it.
    Pushing { place: Place, leaks: Leaks },
    /// A session whose program still runs is about to be closed: Enter does
    /// it, any other key does not.
    Closing(SessionId),
    /// A page where a program still runs is about to be closed, with all
    /// of its terminals: Enter does it, any other key does not.
    ClosingPage(Vec<SessionId>),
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
    /// Says or asks something over the window. The next key answers it, and
    /// is for nothing else.
    pub(crate) fn say(&mut self, said: Said, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.leave_it_there();
        self.menu = None;
        self.said = Some(said);
        self.looks.goes_on = false;
        self.looks.came_back = false;
        // Whatever the key and however it is typed, it is not for the
        // terminal.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Takes the answer to what the window said or asked: what was asked is
    /// done if the user agreed, and nothing is otherwise. Agreeing to what a
    /// box is to be ticked for first is no answer: it is still asked.
    pub(crate) fn answer(&mut self, agreed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if agreed && (!self.can_agree() || !self.goes_now(cx)) {
            return;
        }
        self.push_is_answered();
        match self.said.take() {
            Some(Said::Removal {
                repository,
                worktree,
                ..
            }) if agreed => {
                self.remove_worktree(repository, worktree, Removing::Asked, false, window, cx);
            }
            Some(Said::Ending {
                repository,
                worktree,
                head,
                delete_branch,
            }) if agreed => self.end(repository, worktree, head, delete_branch, window, cx),
            Some(Said::Forgetting { repository }) if agreed => {
                self.forget_repository(repository, window, cx);
            }
            Some(Said::ForgettingComputer(name)) if agreed => {
                self.forget_other_computer(name, window, cx);
            }
            Some(Said::RemovingVoice { name, .. }) if agreed => self.remove_voice(name, window, cx),
            Some(Said::ForgettingCorrections) if agreed => {
                self.forget_corrections(None, window, cx);
            }
            Some(Said::Closing(session)) if agreed => self.close(&session, cx),
            Some(Said::ClosingPage(tabs)) if agreed => {
                for tab in &tabs {
                    self.close(tab, cx);
                }
            }
            Some(Said::Clearing(clearing)) if agreed => self.clear(&clearing, window, cx),
            Some(Said::Together(picks)) if agreed => self.merge_together(&picks, window, cx),
            Some(Said::Several(several)) if agreed => self.start_several(&several, window, cx),
            Some(Said::Pushing { place, leaks }) if agreed => {
                self.push_anyway(place, &leaks, window, cx);
            }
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
            Some(Said::Clearing(clearing)) => self.can_clear(clearing),
            Some(Said::Several(several)) => self.can_start_several(several),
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
        if matches!(self.said, Some(Said::Clearing(_))) {
            self.toggle_leaving(None, cx);
            return true;
        }
        if matches!(self.said, Some(Said::Several(_))) {
            self.toggle_topic_shown(cx);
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
    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.leave_it_there();
        self.answer(false, window, cx);
    }

    /// The title of what the window says or asks now, as the tests read it.
    #[cfg(test)]
    pub(crate) fn said_title(&self) -> Option<String> {
        self.said.as_ref().map(|said| self.question(said).title)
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
                let by_pull_request = self.pull_request_of(&place).filter(|_| end == End::Ready);
                let question = if let Some(pull_request) = by_pull_request {
                    question.on_github(
                        pull_request.number,
                        pull_request.state == PullRequestState::Merged,
                        &pull_request.base,
                    )
                } else if end == End::Ready && is_late {
                    question.tested_with_main(base)
                } else {
                    question
                };
                let question = match self.to_read(&place) {
                    Some(_) => question.with_words_to_read(),
                    None => question,
                };
                let asks = self.left_open_in(repository, worktree);
                let in_the_way = self.in_the_way_before_merging(&place, end);
                let first = (question.first.as_ref()).map(|first| format!("{first}{in_the_way}"));
                // What a merge cuts short (ADR 0064).
                let reads = self
                    .review_of(&place)
                    .is_some_and(|review| review.step == ReviewStep::Running);
                let stops = if end == End::Ready && reads {
                    "A second agent is still reading this change: merging now stops it, and \
                     what it found so far is lost. "
                } else {
                    ""
                };
                // Nobody said that it was finished.
                let unseen = if end == End::Merged && self.is_merged_by_git(&place) {
                    format!(" {UNSEEN}")
                } else {
                    String::new()
                };
                // Of what is merged, it is said first, by itself.
                let without_answer = if end == End::Ready {
                    self.merged_without_answer(&[place])
                } else {
                    None
                };
                let (title, asks) = match without_answer {
                    Some(_) => (WITHOUT_ANSWER.to_owned(), String::new()),
                    None => (question.title, asks),
                };
                Question {
                    title,
                    text: format!("{stops}{asks}{}{unseen}", question.text),
                    first,
                    agree: question.agree.map(|words| self.agree_in_words(words)),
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
            Said::ForgettingComputer(name) if self.is_a_phone(name) => Question {
                title: format!("Forget {name}?"),
                first: None,
                text: "This phone gets in no more from now on, and its connections end. Only a \
                       new pairing, in front of this computer, brings it back."
                    .to_owned(),
                agree: Some("Forget phone"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            Said::ForgettingComputer(name) => Question {
                title: format!("Forget {name}?"),
                first: None,
                text: format!(
                    "It is refused from now on, and its connections end. Only a new pairing, \
                     in front of both computers, brings it back. {name} still lists this \
                     computer until it forgets it too. To refuse it for a while, disconnect it \
                     instead."
                ),
                agree: Some("Forget computer"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            Said::RemovingVoice { title, .. } => Question {
                title: format!("Remove {title}?"),
                first: None,
                text: "It no longer takes room on this computer. To dictate with it again, it is \
                       downloaded again."
                    .to_owned(),
                agree: Some("Remove model"),
                takes_away: true,
                refuse: "Keep it",
                tick: None,
            },
            Said::ForgettingCorrections => Question {
                title: "Forget all corrections?".to_owned(),
                first: None,
                text: "What was heard wrong is written as it is heard again, until you correct \
                       it."
                .to_owned(),
                agree: Some("Forget them"),
                takes_away: true,
                refuse: "Keep them",
                tick: None,
            },
            // They have a dialog of their own.
            Said::Together(_) | Said::Several(_) => Question {
                title: String::new(),
                first: None,
                text: String::new(),
                agree: None,
                takes_away: false,
                refuse: "Close",
                tick: None,
            },
            Said::Clearing(_) => Question {
                title: "Remove worktrees?".to_owned(),
                first: None,
                text: String::new(),
                agree: Some("Remove"),
                takes_away: true,
                refuse: "Keep them",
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
            Said::Pushing { place, .. } => {
                let remote = (self.worktree(place))
                    .and_then(|known| known.remote.as_ref())
                    .map_or("its remote", |remote| &remote.remote);
                Question {
                    title: format!("Push {}?", self.heading_of(place)),
                    first: None,
                    text: format!(
                        "Nothing was pushed yet. What is on {remote} can have been read by the \
                         time it is taken back."
                    ),
                    agree: Some("Push anyway"),
                    takes_away: false,
                    refuse: "Not yet",
                    tick: None,
                }
            }
            // A session to close while its program runs, or not.
            Said::Closing(session) => {
                let asks =
                    |known: &gypaete_client::Question| known.session.as_ref() == Some(session);
                let asks = left_open(self.open_questions_where(asks));
                let session = self.session(session);
                let label = session.map_or("", status::label);
                // One of another computer ends there, as here: the question
                // says where.
                let title = match session.and_then(|known| computer_of(known.id.as_str())) {
                    Some(computer) => format!("Close {label} on {computer}?"),
                    None => format!("Close {label}?"),
                };
                Question {
                    title,
                    first: None,
                    text: format!("{asks}{}", session.map_or("", status::before_closing)),
                    agree: Some("Close tab"),
                    takes_away: true,
                    refuse: "Keep it",
                    tick: None,
                }
            }
            Said::ClosingPage(tabs) => {
                // What still runs there is named: closing ends each of them.
                let running: Vec<&str> = tabs
                    .iter()
                    .filter_map(|tab| self.session(tab))
                    .filter(|tab| tab.exit.is_none() && !tab.stopped)
                    .map(status::label)
                    .collect();
                Question {
                    title: format!("Close the page of {} terminals?", tabs.len()),
                    first: None,
                    text: format!(
                        "Still running there: {}. Closing the page ends each of them.",
                        running.join(", ")
                    ),
                    agree: Some("Close page"),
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
                        // A click that was for what is under it is no answer
                        // to what came by itself.
                        if !this.leaves_the_keys() {
                            this.dismiss(window, cx);
                        }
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
            _ if self.takes_a_click() => TAKES_A_CLICK,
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
                // As its review in words says it (ADR 0059).
                self.ready_row(&place, look).map(|row| {
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().child(row))
                        .child(self.details(0, &place, look, cx))
                })
            }
            _ => None,
        };
        let without_answer = match said {
            Said::Ending {
                repository,
                worktree,
                ..
            } => {
                let place = Place::new(repository, worktree);
                let is_merged = self.end_of(&place) == Some(End::Ready);
                (is_merged.then(|| self.without_answer_shown(&[place], look, cx))).flatten()
            }
            _ => None,
        };
        let leaks = match said {
            Said::Pushing { leaks, .. } => Some(self.leaks_of_a_push(leaks, look)),
            _ => self.leaks_in_the_question(look),
        };
        Self::dialog_content(
            question.title,
            asked(look)
                .children(without_answer)
                .children(
                    question
                        .first
                        .map(|first| div().child(SharedString::from(first))),
                )
                .children(said_by_its_agent)
                .children(leaks)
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
                    .text_size(if look.compact { Px(17.) } else { TITLE_SIZE })
                    .child(SharedString::from(title)),
            )
            .child(content)
            .child(
                div()
                    .flex()
                    // Zoomed, they may not have the room to be side by side.
                    .flex_wrap()
                    .items_center()
                    .justify_end()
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

/// What asks about a merge while its agent waits for an answer: nothing is
/// done well before it is.
const WITHOUT_ANSWER: &str = "Merge without your answer?";

/// As wide as what is asked can be.
const DIALOG_WIDTH: Px = Px(460.);

/// What the keys do for a question that came by itself.
pub(super) const TAKES_A_CLICK: &str = "Only a click agrees to this";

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

    /// Says instead that GitHub merges it, as pull request `number`, into
    /// `base` (ADR 0065); or that it did, and that this computer takes it in.
    fn on_github(mut self, number: u64, merged: bool, base: &str) -> Self {
        let before = "Nothing is pushed. Once it is merged, its folder is removed.";
        let rest = self.text.strip_prefix(before).unwrap_or(&self.text);
        self.text = if merged {
            format!(
                "GitHub merged it as #{number}. {base} moves here to what GitHub has, and the folder \
                 of this worktree is removed.{rest}"
            )
        } else {
            format!(
                "GitHub merges #{number} into {base}, with a merge commit that keeps those of \
                 its agent, and keeps the branch there. {base} then moves here to what GitHub has, \
                 and the folder of this worktree is removed.{rest}"
            )
        };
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
        ..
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
            format!("Its folder is removed, with {IGNORED}. {closes}{ends}"),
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
    fn a_merge_by_pull_request_says_that_github_makes_it() {
        let asked = |merged| {
            end_question(End::Ready, "app › fix", "main", 2, 1, 0, None)
                .on_github(7, merged, "main")
                .text
        };
        assert_eq!(
            asked(false),
            "GitHub merges #7 into main, with a merge commit that keeps those of its agent, and \
             keeps the branch there. main then moves here to what GitHub has, and the folder of \
             this worktree is removed. Its tab closes."
        );
        assert_eq!(
            asked(true),
            "GitHub merged it as #7. main moves here to what GitHub has, and the folder of this \
             worktree is removed. Its tab closes."
        );
    }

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
        assert_eq!(
            asked.text,
            format!("Its folder is removed, with {IGNORED}. Its tabs close.")
        );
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
        assert_eq!(
            asked.text,
            format!("Its folder is removed, with {IGNORED}.")
        );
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
                ..Comparison::default()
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
