//! What the review in words of a worktree asks its author (ADR 0059): a point
//! to fix, or a change in the words of the user, handed to it as comments are
//! (ADR 0032), only while it is at rest. A point the user says does not
//! matter is folded, and nothing is sent.

use gpui::{AppContext as _, Context, Task};
use gypaete_client::{SessionId, SessionInfo, Status};

use super::super::{End, Workspace};
use super::send::hindrance;
use super::view::Held;
use crate::places::{self, Place};
use crate::review::is_reviewer;
use crate::{describe, status, too_old};

/// What asks for a point to be fixed, ahead of the point.
const FIX: &str = "I read the review of this working tree. Please fix this point, then say \
                   again with gypaete ready that it is ready:";
/// What asks for a change the user wrote, ahead of it.
const CHANGE: &str = "I read the review of this working tree. Please make this change, then say \
                      again with gypaete ready that it is ready:";

/// What was handed to the author of a worktree from its review last.
pub(super) struct Told {
    place: Place,
    /// The commit that was ready: what is told goes once it is another.
    head: String,
    session: SessionId,
    /// The points, none for what the user wrote alone.
    keys: Vec<String>,
    /// Words of the user went with them.
    with_words: bool,
    answer: Answer,
    _sending: Task<()>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    Awaited,
    /// It is in the terminal of the agent, which may not have started.
    OnTheirWay,
    /// It started on it.
    Taken,
    Refused(String),
}

impl Workspace {
    /// What the review in words of the place that is shown is made of, when
    /// it is ready.
    pub(super) fn held_words(&self) -> Option<Held> {
        let place = &self.place;
        if self.end_of(place) != Some(End::Ready) {
            return None;
        }
        let known = self.worktree(place)?;
        let readiness = known.readiness.clone()?;
        let head = known.head.clone();
        let told = self.reviews.told.as_ref();
        let told = told.filter(|told| told.place == *place && told.head == head);
        let told = told.map(|told| {
            let to = self
                .session(&told.session)
                .map_or("its author", status::label);
            let words = if told.with_words {
                " with your words"
            } else {
                ""
            };
            match &told.answer {
                Answer::Awaited => (told.keys.clone(), "Sending…".to_owned()),
                Answer::OnTheirWay => (
                    told.keys.clone(),
                    format!("Sent to {to}{words}: it has not started on it yet"),
                ),
                Answer::Taken => (
                    told.keys.clone(),
                    format!("Sent to {to}{words} · it works on it"),
                ),
                Answer::Refused(why) => (Vec::new(), format!("Not sent: {why}")),
            }
        });
        Some(Held {
            readiness,
            head,
            review_off: !self.is_reviewed(&place.repository),
            waved: self.reviews.waved.get(place).cloned().unwrap_or_default(),
            told,
            to: self.author_here().map(|tab| status::label(tab).to_owned()),
            next: self.next_step(place),
        })
    }

    /// The agent that what the review asks goes to: the one that said that
    /// the worktree is ready, or else the only one that works here. Or why
    /// there is none now.
    fn author_here(&self) -> Result<&SessionInfo, String> {
        let alive = |tab: &&SessionInfo| {
            !tab.agent.is_empty() && !tab.stopped && tab.exit.is_none() && !is_reviewer(tab)
        };
        let agents: Vec<&SessionInfo> = places::tabs(&self.sessions, &self.place)
            .filter(alive)
            .collect();
        let known = self.worktree(&self.place);
        let said_it = known
            .and_then(|known| known.readiness.as_ref())
            .and_then(|readiness| readiness.session.as_ref());
        let tab = match (
            said_it.and_then(|id| agents.iter().find(|tab| tab.id == *id)),
            &agents[..],
        ) {
            (Some(tab), _) => *tab,
            (None, [tab]) => *tab,
            (None, []) => {
                return Err("No agent runs here to ask: + opens one".to_owned());
            }
            (None, _) => {
                return Err(
                    "Several agents run here: say it in the terminal of the one to ask".to_owned(),
                );
            }
        };
        match hindrance(tab, self.can_be_told(tab)) {
            None => Ok(tab),
            Some(why) => Err(format!("{} {why}", status::label(tab))),
        }
    }

    /// Hands a point of the review, with what the user wrote under it, to its
    /// author.
    pub(super) fn have_it_fixed(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(view) = self.review().cloned() else {
            return;
        };
        let (point, asked) = {
            let view = view.read(cx);
            let page = view.words_page();
            let point = page.and_then(|page| page.to_look_at.iter().find(|point| point.key == key));
            (point.map(|point| point.to_fix.clone()), view.asked(cx))
        };
        let Some(point) = point else {
            return;
        };
        let besides = if asked.is_empty() {
            point
        } else {
            format!("{point}\n\nI add: {asked}")
        };
        let with_words = !asked.is_empty();
        self.tell_author(FIX, besides, vec![key.to_owned()], with_words, cx);
    }

    /// Hands what the user wrote at the bottom of the review to its author.
    pub(super) fn ask_for_a_change(&mut self, text: &str, cx: &mut Context<Self>) {
        self.tell_author(CHANGE, text.to_owned(), Vec::new(), true, cx);
    }

    fn tell_author(
        &mut self,
        words: &'static str,
        besides: String,
        keys: Vec<String>,
        with_words: bool,
        cx: &mut Context<Self>,
    ) {
        let awaited = self.reviews.told.as_ref();
        if awaited.is_some_and(|told| told.answer == Answer::Awaited) {
            return;
        }
        let Ok(tab) = self.author_here() else {
            return;
        };
        let session = tab.id.clone();
        let Some(head) = self.worktree(&self.place).map(|known| known.head.clone()) else {
            return;
        };
        let daemons = self.daemons();
        let to = session.clone();
        let sending = cx.background_spawn(async move { daemons.tell_agent(&to, words, &besides) });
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
                let Some(told) = &mut this.reviews.told else {
                    return;
                };
                if told.answer == Answer::Awaited {
                    told.answer = answer.clone();
                }
                // What the user wrote went with it.
                if answer == Answer::OnTheirWay
                    && let Some((view, ..)) = &this.reviews.last
                {
                    view.clone().update(cx, |view, cx| view.clear_asked(cx));
                }
                cx.notify();
            });
        });
        self.reviews.told = Some(Told {
            place: self.place.clone(),
            head,
            session,
            keys,
            with_words,
            answer: Answer::Awaited,
            _sending: sending,
        });
        cx.notify();
    }

    /// Notes that the author started on what it was handed.
    pub(in crate::workspace) fn note_what_the_author_took(&mut self, info: &SessionInfo) {
        let Some(told) = &mut self.reviews.told else {
            return;
        };
        let works = info.status == Status::Working && !info.is_at_rest();
        if told.session == info.id && works && told.answer == Answer::OnTheirWay {
            told.answer = Answer::Taken;
        }
    }

    /// Notes that the user says a point does not matter, or that it does.
    pub(super) fn wave(&mut self, key: &str, waved: bool, cx: &mut Context<Self>) {
        let keys = self.reviews.waved.entry(self.place.clone()).or_default();
        keys.retain(|known| known != key);
        if waved {
            keys.push(key.to_owned());
        }
        if keys.is_empty() {
            self.reviews.waved.remove(&self.place);
        }
        cx.notify();
    }
}

#[cfg(test)]
impl Workspace {
    /// What the review in words says of what was handed to its author.
    pub(crate) fn told_in_words(&self) -> Option<String> {
        self.held_words()?.told.map(|(_, said)| said)
    }
}

#[cfg(test)]
impl Workspace {
    /// The points of a worktree that the user said do not matter.
    pub(crate) fn waved_here(&self, place: &Place) -> Vec<String> {
        self.reviews.waved.get(place).cloned().unwrap_or_default()
    }
}

impl Workspace {
    /// The points of a worktree that went to its author, and were not
    /// refused, while it is still at the commit they were sent at.
    pub(super) fn sent_points(&self, place: &Place) -> Vec<String> {
        let head = self.worktree(place).map(|known| known.head.as_str());
        let told = self.reviews.told.as_ref();
        told.filter(|told| told.place == *place && Some(told.head.as_str()) == head)
            .filter(|told| !matches!(told.answer, Answer::Refused(_)))
            .map(|told| told.keys.clone())
            .unwrap_or_default()
    }
}
