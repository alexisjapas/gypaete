//! The comments of a place go to one of its agents, all at once, as one
//! message in its terminal (ADR 0032): only while it is at rest, and they
//! are let go of only once it is seen to have started on them.

use gpui::{AnyElement, ClickEvent, Context, SharedString, Task, div, prelude::*};
use gypaete_client::{SessionId, SessionInfo, Status};

use super::super::Workspace;
use super::super::look::{Look, Tip, button, mark_color, small};
use crate::comments::{self, Comment};
use crate::drawn::Named as _;
use crate::places::{self, Place};
use crate::zoom::px;
use crate::{describe, status, too_old};

/// Comments that were handed to an agent.
pub(super) struct Sent {
    place: Place,
    session: SessionId,
    comments: Vec<Comment>,
    answer: Answer,
    _sending: Task<()>,
}

/// What became of them, for as long as the agent has not started.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    /// The daemon has not answered.
    Awaited,
    /// They are in the terminal of the agent.
    OnTheirWay,
    Refused(String),
}

/// Why comments cannot go to an agent now. `None` when they can.
pub(super) fn hindrance(tab: &SessionInfo, can_be_told: bool) -> Option<&'static str> {
    if !can_be_told {
        return Some("cannot be sent comments yet");
    }
    match tab.status {
        // Also with tasks in the background: it takes them meanwhile.
        _ if tab.is_at_rest() => None,
        Status::Idle | Status::Done | Status::Working => {
            Some("is at work: they can be sent once it is done")
        }
        Status::Waiting => Some("waits for an answer: they can be sent once it has it"),
        Status::None => Some("has not said yet that it is there"),
    }
}

impl Workspace {
    /// Takes the comments as they are in the page of the changes.
    pub(super) fn note_comments(&mut self, cx: &Context<Self>) {
        let Some((view, place, _)) = &self.reviews.last else {
            return;
        };
        let comments = view.read(cx).changes.in_order();
        if comments.is_empty() {
            self.reviews.comments.remove(place);
        } else {
            self.reviews.comments.insert(place.clone(), comments);
        }
    }

    /// Whether the agent of a session can be written to, once it is at rest.
    pub(in crate::workspace) fn can_be_told(&self, tab: &SessionInfo) -> bool {
        let mut agents = self.agents.iter();
        tab.exit.is_none() && agents.any(|agent| agent.name == tab.agent && agent.can_be_told)
    }

    /// The agents that run in the place that is shown, with why each cannot
    /// be sent comments now.
    fn agents_here(&self) -> Vec<(&SessionInfo, Option<&'static str>)> {
        places::tabs(&self.sessions, &self.place)
            .filter(|tab| !tab.agent.is_empty() && !tab.stopped && tab.exit.is_none())
            .map(|tab| (tab, hindrance(tab, self.can_be_told(tab))))
            .collect()
    }

    /// Sends the comments where there is no choice to make.
    pub(super) fn send_to_the_only_one(&mut self, cx: &mut Context<Self>) {
        if let [(tab, None)] = self.agents_here()[..] {
            let session = tab.id.clone();
            self.send_comments(&session, cx);
        }
    }

    /// Hands the comments on the changes that are shown to an agent.
    pub(crate) fn send_comments(&mut self, session: &SessionId, cx: &mut Context<Self>) {
        let Some(view) = self.review().cloned() else {
            return;
        };
        let daemons = self.daemons();
        let awaited = self.reviews.sent.as_ref();
        if awaited.is_some_and(|sent| sent.answer == Answer::Awaited) {
            return;
        }
        // One that is still being written goes with the others.
        view.update(cx, |view, cx| view.keep(cx));
        self.note_comments(cx);
        let Some(comments) = self.reviews.comments.get(&self.place).cloned() else {
            return;
        };
        let message = comments::message(&comments);
        let to = session.clone();
        let sending = cx
            .background_spawn(async move { daemons.tell_agent(&to, comments::REQUEST, &message) });
        let sending = cx.spawn(async move |this, cx| {
            let answer = match sending.await {
                Ok(()) => Answer::OnTheirWay,
                Err(error) if error.is_unsupported() => Answer::Refused(too_old(
                    &error,
                    "the daemon that runs is older than this window: restart it",
                )),
                Err(error) => Answer::Refused(describe(&error)),
            };
            let _ = this.update(cx, |this, cx| {
                // It is gone when the agent was heard first.
                if let Some(sent) = &mut this.reviews.sent {
                    sent.answer = answer;
                }
                cx.notify();
            });
        });
        self.reviews.sent = Some(Sent {
            place: self.place.clone(),
            session: session.clone(),
            comments,
            answer: Answer::Awaited,
            _sending: sending,
        });
        cx.notify();
    }

    /// Lets go of the comments an agent was handed once it works: it was at
    /// rest, if only between two turns, and has started on them. What was
    /// changed since is kept.
    pub(crate) fn note_what_was_taken(&mut self, info: &SessionInfo, cx: &mut Context<Self>) {
        let is_over = |sent: &mut Sent| {
            let is_refused = matches!(sent.answer, Answer::Refused(_));
            let works = info.status == Status::Working && !info.is_at_rest();
            sent.session == info.id && (is_refused || works)
        };
        let Some(sent) = self.reviews.sent.take_if(is_over) else {
            return;
        };
        // Why it refused may hold no more: what it does now is said instead.
        if matches!(sent.answer, Answer::Refused(_)) {
            return;
        }
        let Some(comments) = self.reviews.comments.get_mut(&sent.place) else {
            return;
        };
        comments.retain(|comment| !sent.comments.contains(comment));
        let left = comments.clone();
        if left.is_empty() {
            self.reviews.comments.remove(&sent.place);
        }
        if let Some((view, place, _)) = &self.reviews.last
            && *place == sent.place
        {
            let view = view.clone();
            view.update(cx, |view, cx| view.let_go_of(&sent.comments, cx));
        }
    }

    #[cfg(test)]
    pub(crate) fn reviews_are_on_their_way(&self) -> bool {
        let sent = self.reviews.sent.as_ref();
        sent.is_some_and(|sent| sent.answer == Answer::OnTheirWay)
    }

    // --------------------------------------------------------------- Drawing

    /// How many comments there are, and which agents they can go to.
    pub(super) fn comments_bar(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = self.reviews.comments.get(&self.place)?.len();
        let colors = look.colors;
        let agents = self.agents_here();
        let sent = self.reviews.sent.as_ref();
        let sent = sent.filter(|sent| sent.place == self.place);
        let is_awaited = sent.is_some_and(|sent| sent.answer == Answer::Awaited);
        let called = |session: &SessionId| {
            let tab = agents.iter().find(|(tab, _)| tab.id == *session);
            tab.map_or("the agent", |(tab, _)| status::label(tab))
        };
        let said = match (sent, &agents[..]) {
            (Some(sent), _) => match &sent.answer {
                Answer::Awaited => "Sending…".to_owned(),
                Answer::OnTheirWay => format!(
                    "In the terminal of {}, which has not started on them: look at it",
                    called(&sent.session)
                ),
                Answer::Refused(reason) => format!("Not sent: {reason}"),
            },
            (None, []) => "No agent runs here to send them to: + opens one".to_owned(),
            (None, [(tab, Some(why))]) => format!("{} {why}", status::label(tab)),
            (None, [_]) => String::new(),
            (None, _) => "Choose the agent to send to".to_owned(),
        };
        let only_one = agents.len() == 1;
        let is_there = sent.is_some_and(|sent| sent.answer == Answer::OnTheirWay);
        let to = agents.iter().enumerate().map(|(index, (tab, why))| {
            let session = tab.id.clone();
            let words = match (only_one, is_there) {
                (true, false) => "Send to the agent",
                (true, true) => "Send again",
                (false, _) => status::label(tab),
            };
            let can_go = why.is_none() && !is_awaited;
            let main = only_one && can_go && !is_there;
            let mark = status::mark(tab);
            // Several can have the same name: what they do tells them apart.
            let mark =
                (!only_one).then(|| self.mark(mark, mark_color(mark, &colors, colors.dim), look));
            let words = SharedString::from(words.to_owned());
            button(("send-comments", index), words, main, look)
                .max_w(px(250.))
                .truncate()
                .when_some(mark, |button, mark| {
                    button.flex().items_center().gap(px(8.)).child(mark)
                })
                .named(&self.drawn, || format!("send-comments:{}", tab.id))
                .relative()
                .py(px(2.))
                .when_some(why.as_ref(), |button, why| {
                    button.tooltip(Tip::of(format!("{} {why}", status::label(tab)), look))
                })
                .map(|button| {
                    if can_go {
                        button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.send_comments(&session, cx);
                        }))
                    } else {
                        button.opacity(0.5).cursor_default()
                    }
                })
        });
        let to: Vec<_> = to.collect();
        Some(
            div()
                .flex_shrink_0()
                .px(px(18.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .bg(colors.raised)
                .border_t_1()
                .border_color(colors.line)
                .child(div().flex_shrink_0().child(comments::in_words(count)))
                .child(
                    small(said)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.dim),
                )
                .children(to)
                .into_any_element(),
        )
    }
}
