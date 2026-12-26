//! The pull request of a worktree, a face of its review (ADR 0065): what
//! GitHub would be given, which the user can change before they agree to it;
//! then its checks, with the log of one that failed, and what people say of
//! it, each of which can be sent to the agent of the worktree.
//!
//! What was said of it is only read here, when it is looked at: nothing asks
//! for it by itself.

use std::collections::HashMap;

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, Entity, Focusable as _, FontWeight,
    ScrollHandle, SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use gypaete_client::{
    Check, CheckLog, CheckOutcome, ClientError, Discussion, OpenPullRequest, PullRequest,
    PullRequestDraft,
};

use super::super::super::look::{TITLE_SIZE, Tip, button, small};
use super::words::{READABLE, section};
use super::{Face, ReviewEvent, ReviewView};
use crate::describe;
use crate::drawn::Named as _;
use crate::prose;
use crate::pull_request::{self, Step};
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::{TITLE_FONT, Words as _};
use crate::zoom;

/// The key of what is sent when all that people say is, among [`Pull::sent`].
const ALL: &str = "all";
/// How high the log of a check is at most: the page goes on under it.
const LOG_HEIGHT: f32 = 320.;

/// What the window knows that the page is made of, as of this frame.
#[derive(Clone, Debug)]
pub(crate) struct HeldPull {
    pub(in crate::workspace) pull_request: Option<PullRequest>,
    /// The last commit of the worktree, and its branch.
    pub(in crate::workspace) head: String,
    pub(in crate::workspace) branch: String,
    pub(in crate::workspace) step: Step,
    /// Why what comes next cannot be done now, or what to know before.
    pub(in crate::workspace) hindrance: Option<String>,
    pub(in crate::workspace) note: Option<String>,
}

/// The page of the pull request, and what was asked for it.
#[derive(Default)]
pub(super) struct Pull {
    pub(super) held: Option<HeldPull>,
    /// It is to be the face that is shown, as soon as there is one.
    pub(super) wanted: bool,
    scroll: ScrollHandle,
    draft: Option<PullRequestDraft>,
    /// Asking what is to be shown, then opening it.
    preparing: Option<Task<()>>,
    opening: Option<Task<()>>,
    /// It was opened, and the listing does not say so yet.
    opened: bool,
    refused: Option<String>,
    title: Option<Writing>,
    text: Option<Writing>,
    /// GitHub is asked again about all of it.
    asking: Option<Task<()>>,
    said: Option<Result<Vec<Discussion>, String>>,
    reading: Option<Task<()>>,
    logs: HashMap<String, Log>,
    sent: HashMap<String, Sent>,
}

/// A box that is written in, whose keys are its own while it has them.
struct Writing {
    text: Entity<TextBox>,
    has_keys: bool,
    _subscription: Subscription,
}

enum Log {
    Reading,
    Read(CheckLog, ScrollHandle),
    Refused(String),
}

/// What became of something that was sent to the agent.
enum Sent {
    OnItsWay,
    Taken,
    Refused(String),
}

impl Pull {
    /// The box that has the keys, if one does.
    pub(super) fn typed_into(&self) -> Option<&Entity<TextBox>> {
        let boxes = [&self.title, &self.text].into_iter().flatten();
        let mut typed_into = boxes.filter(|writing| writing.has_keys);
        typed_into.next().map(|writing| &writing.text)
    }
}

/// What a daemon that is older than the window answers is said as elsewhere.
fn told(error: &ClientError) -> String {
    if error.is_unsupported() {
        "the daemon that runs is older than this window: restart it".to_owned()
    } else {
        describe(error)
    }
}

impl ReviewView {
    /// Takes what the window knows of the pull request of the worktree, or
    /// that there is none to show.
    pub(in crate::workspace) fn hold_pull(&mut self, held: Option<HeldPull>) {
        let number = |held: &Option<HeldPull>| {
            let pull_request = held.as_ref()?.pull_request.as_ref()?;
            Some((pull_request.number, pull_request::is_open(pull_request)))
        };
        if number(&self.pull.held) != number(&held) {
            // Another one, or the first: nothing of the one before is its own.
            self.pull.opened = false;
            self.pull.said = None;
            self.pull.reading = None;
            self.pull.logs.clear();
            self.pull.sent.clear();
        }
        self.pull.held = held;
    }

    /// Shows the pull request, once the window says that there is one, and
    /// asks again what people say of it.
    pub(in crate::workspace) fn want_pull(&mut self, cx: &mut Context<Self>) {
        self.pull.wanted = true;
        self.pull.reading = None;
        self.pull.said = None;
        cx.notify();
    }

    /// Asks GitHub again. What is shown stays until the answer.
    pub(super) fn refresh_pull(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.pull.asking.is_some() {
            return;
        }
        self.pull.refused = None;
        self.pull.preparing = None;
        self.pull.draft = None;
        self.pull.reading = None;
        self.pull.said = None;
        let place = self.place.clone();
        let asking = cx.background_spawn(async move {
            client.read_pull_request(&place.repository, &place.worktree)
        });
        self.pull.asking = Some(cx.spawn(async move |this, cx| {
            let asked = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.pull.asking = None;
                // What it answers comes with the worktrees.
                this.pull.refused = asked.err().map(|error| told(&error));
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Asks for what the page has to have, and is not there: what opening
    /// one would send, or what people say of the one that is there.
    pub(super) fn prepare_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for writing in [&mut self.pull.title, &mut self.pull.text]
            .into_iter()
            .flatten()
        {
            writing.has_keys = writing.text.focus_handle(cx).is_focused(window);
        }
        let Some(held) = self.pull.held.clone() else {
            return;
        };
        if held.step == Step::Open {
            let is_of_it = |draft: &PullRequestDraft| draft.head == held.head;
            let is_there = self.pull.draft.as_ref().is_some_and(is_of_it);
            if !is_there && self.pull.refused.is_none() && !self.pull.opened {
                self.prepare_draft(window, cx);
            }
        } else if self.pull.said.is_none() && held.pull_request.is_some() {
            self.read_what_is_said(cx);
        }
    }

    fn prepare_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.pull.preparing.is_some() {
            return;
        }
        let place = self.place.clone();
        let preparing = cx.background_spawn(async move {
            client.prepare_pull_request(&place.repository, &place.worktree)
        });
        self.pull.preparing = Some(cx.spawn_in(window, async move |this, cx| {
            let prepared = preparing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pull.preparing = None;
                match prepared {
                    Ok(draft) => this.take_draft(draft, window, cx),
                    Err(error) => this.pull.refused = Some(told(&error)),
                }
                cx.notify();
            });
        }));
    }

    /// Takes what was prepared. What the user wrote in the place of what
    /// was there before stays.
    fn take_draft(&mut self, draft: PullRequestDraft, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.pull.draft.take();
        let is_theirs = |writing: &Option<Writing>, given: Option<&String>, cx: &Context<Self>| {
            let written = writing
                .as_ref()
                .map(|writing| writing.text.read(cx).text().to_owned());
            written.is_some_and(|written| given != Some(&written))
        };
        if !is_theirs(
            &self.pull.title,
            before.as_ref().map(|draft| &draft.title),
            cx,
        ) {
            let title = self.writing(&draft.title, "Its title", window, cx);
            self.pull.title = Some(title);
        }
        if !is_theirs(
            &self.pull.text,
            before.as_ref().map(|draft| &draft.text),
            cx,
        ) {
            let text = self.writing(
                &draft.text,
                "What it does, for who reads it on GitHub",
                window,
                cx,
            );
            self.pull.text = Some(text);
        }
        self.pull.draft = Some(draft);
    }

    /// A box, whose Enter leaves it: only the button sends something to
    /// GitHub.
    fn writing(
        &self,
        words: &str,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Writing {
        let inks = self.inks();
        let text = cx.new(|cx| TextBox::new(words, hint, inks, cx));
        let subscription =
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                TextBoxEvent::Changed => cx.notify(),
                TextBoxEvent::Done | TextBoxEvent::Cancelled => {
                    window.focus(&this.focus_handle, cx);
                }
            });
        Writing {
            text,
            has_keys: false,
            _subscription: subscription,
        }
    }

    /// The title and the text as they are written now.
    pub(crate) fn pull_as_written(&self, cx: &gpui::App) -> Option<(String, String)> {
        let written = |writing: &Option<Writing>| {
            let writing = writing.as_ref()?;
            Some(writing.text.read(cx).text().trim().to_owned())
        };
        // A title has one line.
        let title = written(&self.pull.title)?;
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        Some((title, written(&self.pull.text)?))
    }

    fn can_open(&self, cx: &gpui::App) -> bool {
        let held = self.pull.held.as_ref();
        held.is_some_and(|held| held.hindrance.is_none())
            && self.pull.draft.is_some()
            && self.pull.opening.is_none()
            && !self.pull.opened
            && self.client.is_some()
            && self
                .pull_as_written(cx)
                .is_some_and(|(title, _)| !title.is_empty())
    }

    /// Opens it, with what is written, at the commit it was prepared for.
    fn open_pull(&mut self, cx: &mut Context<Self>) {
        if !self.can_open(cx) {
            return;
        }
        let (Some(client), Some(draft), Some((title, text))) = (
            self.client.clone(),
            self.pull.draft.as_ref(),
            self.pull_as_written(cx),
        ) else {
            return;
        };
        let open = OpenPullRequest {
            head: draft.head.clone(),
            title,
            text,
            draft: false,
        };
        let place = self.place.clone();
        self.pull.refused = None;
        let opening = cx.background_spawn(async move {
            client.open_pull_request(&place.repository, &place.worktree, open)
        });
        self.pull.opening = Some(cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| {
                this.pull.opening = None;
                match opened {
                    Ok(()) => this.pull.opened = true,
                    Err(error) => this.pull.refused = Some(told(&error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn read_what_is_said(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.pull.reading.is_some() {
            return;
        }
        let place = self.place.clone();
        let reading = cx.background_spawn(async move {
            client.read_discussions(&place.repository, &place.worktree)
        });
        self.pull.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.pull.reading = None;
                this.pull.said = Some(read.map_err(|error| told(&error)));
                cx.notify();
            });
        }));
    }

    /// Shows the log of a check that failed, or puts it away.
    fn toggle_log(&mut self, job: String, cx: &mut Context<Self>) {
        cx.notify();
        let was_there = self.pull.logs.remove(&job);
        if matches!(was_there, Some(Log::Reading | Log::Read(..))) {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.pull.logs.insert(job.clone(), Log::Reading);
        let (place, asked) = (self.place.clone(), job.clone());
        let reading = cx.background_spawn(async move {
            client.read_check_log(&place.repository, &place.worktree, &asked)
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                // It was put away meanwhile.
                if !matches!(this.pull.logs.get(&job), Some(Log::Reading)) {
                    return;
                }
                let log = match read {
                    Ok(log) => {
                        // What went wrong is at the end.
                        let scroll = ScrollHandle::new();
                        scroll.scroll_to_bottom();
                        Log::Read(log, scroll)
                    }
                    Err(error) => Log::Refused(told(&error)),
                };
                this.pull.logs.insert(job, log);
                cx.notify();
            });
        })
        .detach();
    }

    /// Has the agent of the worktree told: that a check failed, or what
    /// people say. `key` is what is shown as sent.
    fn tell(&mut self, key: String, what: ToTell, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if matches!(self.pull.sent.get(&key), Some(Sent::OnItsWay | Sent::Taken)) {
            return;
        }
        self.pull.sent.insert(key.clone(), Sent::OnItsWay);
        let place = self.place.clone();
        let telling = cx.background_spawn(async move {
            let (repository, name) = (&place.repository, &place.worktree);
            match what {
                ToTell::Check(job) => client.tell_check(repository, name, &job),
                ToTell::Said(ids) => client.tell_discussions(repository, name, ids),
            }
        });
        cx.spawn(async move |this, cx| {
            let sent = telling.await;
            let _ = this.update(cx, |this, cx| {
                let sent = sent.map_or_else(|error| Sent::Refused(told(&error)), |()| Sent::Taken);
                this.pull.sent.insert(key, sent);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // --------------------------------------------------------------- Drawing

    pub(super) fn pull_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(held) = self.pull.held.clone() else {
            return div().into_any_element();
        };
        let content = match &held.pull_request {
            Some(pull_request) if held.step != Step::Open => {
                self.pull_followed(pull_request, &held, cx)
            }
            _ => self.pull_to_open(&held, cx),
        };
        let body = div()
            .id("pull")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.pull.scroll)
            .child(
                content
                    .w_full()
                    .px(px(24.))
                    .py(px(18.))
                    .max_w(px(READABLE))
                    .flex()
                    .flex_col()
                    .gap(px(16.)),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .child(self.pull_footer(&held, cx))
            .into_any_element()
    }

    fn pull_title(&self, title: impl Into<SharedString>, under: String) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .named(&self.drawn, || "pull-title".to_owned())
                    .font_family(TITLE_FONT)
                    .text_size(TITLE_SIZE)
                    .child(title.into()),
            )
            .child(small(under).ours().text_color(self.look.colors.dim))
    }

    /// What GitHub would be given.
    fn pull_to_open(&self, held: &HeldPull, cx: &mut Context<Self>) -> Div {
        let look = self.look;
        let colors = look.colors;
        let Some(draft) = &self.pull.draft else {
            let words = match &self.pull.refused {
                Some(why) => format!("No pull request can be opened: {why}."),
                None => "Looking at what is on GitHub…".to_owned(),
            };
            return div()
                .child(self.pull_title("Open a pull request", format!("from {}", held.branch)))
                .child(
                    div()
                        .named(&self.drawn, || "pull-state".to_owned())
                        .ours()
                        .text_color(if self.pull.refused.is_some() {
                            colors.removed
                        } else {
                            colors.dim
                        })
                        .child(words),
                );
        };
        let inks = self.inks();
        let field = |name: &'static str, writing: &Option<Writing>, cx: &mut Context<Self>| {
            writing.as_ref().map(|writing| {
                writing.text.update(cx, |text, _| text.fit(inks));
                div()
                    .id(name)
                    .named(&self.drawn, || name.to_owned())
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.line)
                    .bg(colors.raised)
                    .cursor_text()
                    .child(writing.text.clone())
            })
        };
        let said = pull_request::before_opening(
            &held.branch,
            &draft.repository,
            draft.audience,
            &draft.base,
            draft.besides,
        );
        let before = held.pull_request.as_ref().map(|before| {
            let said = pull_request::in_sentences(before, &held.head, false).join(" ");
            small(format!("#{} was the one before. {said}", before.number))
                .ours()
                .text_color(colors.dim)
        });
        div()
            .child(self.pull_title(
                "Open a pull request",
                format!("from {} into {}", held.branch, draft.base),
            ))
            .children(before)
            .child(section("Title", look).children(field("pull-name", &self.pull.title, cx)))
            .child(
                section("Text", look)
                    .children(field("pull-text", &self.pull.text, cx))
                    .child(
                        small("Shift+Enter starts another line")
                            .ours()
                            .text_color(colors.dim),
                    ),
            )
            .child(
                div()
                    .named(&self.drawn, || "pull-reach".to_owned())
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .ours()
                    .children(said),
            )
    }

    /// The one that is there: how it goes, its checks, and what is said.
    fn pull_followed(
        &self,
        pull_request: &PullRequest,
        held: &HeldPull,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = self.look;
        let colors = look.colors;
        let gold = pull_request::is_for_the_user(pull_request);
        let state = div()
            .named(&self.drawn, || "pull-state".to_owned())
            .relative()
            .flex()
            .flex_col()
            .gap(px(4.))
            .ours()
            .when(gold, |state| {
                state
                    .p(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(colors.gold)
                    .bg(colors.wash)
            })
            .children(pull_request::in_sentences(
                pull_request,
                &held.head,
                held.step == Step::Push,
            ));
        let checks = pull_request
            .checks
            .iter()
            .enumerate()
            .map(|(index, check)| self.check(index, check, pull_request, cx));
        let checks = section("Checks", look).children(checks).when(
            pull_request.checks.is_empty(),
            |section| {
                section.child(
                    div()
                        .ours()
                        .text_color(colors.dim)
                        .child("GitHub runs none on it, so far"),
                )
            },
        );
        div()
            .child(self.pull_title(
                format!("#{} {}", pull_request.number, pull_request.title),
                format!("from {} into {}", held.branch, pull_request.base),
            ))
            .child(state)
            .children(self.pull.refused.as_ref().map(|why| {
                small(format!("GitHub was not asked: {why}."))
                    .ours()
                    .text_color(colors.removed)
            }))
            .child(checks)
            .child(self.what_is_said(cx))
    }

    /// A check: how it went and, where it failed, its log and what sends it
    /// to the agent.
    fn check(
        &self,
        index: usize,
        check: &Check,
        pull_request: &PullRequest,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.look;
        let colors = look.colors;
        // With words: a color is not told apart by everyone.
        let (sign, word, color) = match check.outcome {
            CheckOutcome::Passed => ("✓", "passed", colors.done),
            CheckOutcome::Failed => ("✗", "failed", colors.failed),
            CheckOutcome::Running => ("…", "running", colors.working),
            CheckOutcome::Skipped => ("–", "skipped", colors.dim),
            CheckOutcome::Cancelled => ("–", "cancelled", colors.dim),
            CheckOutcome::Unknown => ("?", "not known", colors.dim),
        };
        let has_failed = check.outcome == CheckOutcome::Failed;
        let job = &check.job;
        let log = self.pull.logs.get(job).filter(|_| !job.is_empty());
        let to_its_log = (has_failed && !job.is_empty()).then(|| {
            let words = if log.is_some() {
                "Hide the log"
            } else {
                "Show the log"
            };
            let job = job.clone();
            button(("check-log", index), words, false, look)
                .named(&self.drawn, || format!("check-log:{index}"))
                .relative()
                .py(px(2.))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_log(job.clone(), cx);
                }))
        });
        let send =
            (has_failed && !job.is_empty() && pull_request::is_open(pull_request)).then(|| {
                self.send_button(
                    ("send-check", index),
                    format!("send-check:{index}"),
                    // Another commit, another failure.
                    format!("{job} {}", pull_request.head),
                    ToTell::Check(job.clone()),
                    "Sends that it failed, with the end of its log, once the agent is at rest"
                        .to_owned(),
                    cx,
                )
            });
        // One that is no job of GitHub's own is only shown there.
        let there = (job.is_empty())
            .then(|| self.on_github(("check-there", index), check.url.clone(), cx))
            .flatten();
        let line = div()
            .named(&self.drawn, || format!("check:{index}"))
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(14.))
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .text_color(color)
                    .child(sign),
            )
            .child(
                div()
                    .min_w_0()
                    .child(SharedString::from(check.name.clone())),
            )
            .child(small(word).ours().text_color(color))
            .when(
                !check.workflow.is_empty() && check.workflow != check.name,
                |line| {
                    line.child(
                        small(check.workflow.clone())
                            .min_w_0()
                            .text_color(colors.dim),
                    )
                },
            )
            .child(div().flex_1())
            .children(there)
            .children(to_its_log)
            .children(send);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(line)
            .children(log.map(|log| self.log(index, log)))
            .into_any_element()
    }

    fn log(&self, index: usize, log: &Log) -> AnyElement {
        let colors = self.look.colors;
        let aside = |words: String| small(words).ours().text_color(colors.dim);
        match log {
            Log::Reading => aside("Reading its log…".to_owned()).into_any_element(),
            Log::Refused(why) => aside(format!("Its log cannot be read: {why}."))
                .text_color(colors.removed)
                .into_any_element(),
            Log::Read(log, scroll) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .when(log.cut, |page| {
                    page.child(aside("The end of its log:".to_owned()))
                })
                .child(
                    div()
                        .id(("log", index))
                        .flex_shrink_0()
                        .named(&self.drawn, || format!("log:{index}"))
                        .max_h(px(LOG_HEIGHT))
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .rounded(px(6.))
                        .border_1()
                        .border_color(colors.line)
                        .bg(colors.raised)
                        .font_family(self.font_family.clone())
                        .text_size(zoom::read(px(12.)))
                        // The room around it is within what scrolls.
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .child(SharedString::from(log.text.trim_end().to_owned())),
                        ),
                )
                .into_any_element(),
        }
    }

    /// What people say of it: what is not resolved, one thing after the
    /// other.
    fn what_is_said(&self, cx: &mut Context<Self>) -> Div {
        let look = self.look;
        let colors = look.colors;
        let aside = |words: String| div().ours().text_color(colors.dim).child(words);
        let page = section("What is said of it", look);
        let said = match &self.pull.said {
            None => return page.child(aside("Reading what is said on GitHub…".to_owned())),
            Some(Err(why)) => {
                let words = format!("What is said on GitHub cannot be read: {why}.");
                return page.child(aside(words).text_color(colors.removed));
            }
            Some(Ok(said)) => said,
        };
        let open: Vec<&Discussion> = said.iter().filter(|one| !one.resolved).collect();
        let resolved = match said.len() - open.len() {
            0 => None,
            1 => Some("1 discussion is resolved".to_owned()),
            count => Some(format!("{count} discussions are resolved")),
        };
        if open.is_empty() {
            return page.child(aside(
                resolved.unwrap_or_else(|| "Nothing, so far".to_owned()),
            ));
        }
        let strangers = open.iter().filter(|one| is_by_a_stranger(one)).count();
        let all = (open.len() > 1).then(|| {
            let ids = open.iter().map(|one| one.id.clone()).collect();
            let besides = match strangers {
                0 => String::new(),
                1 => ", 1 of which is by someone GitHub gives no rights here".to_owned(),
                _ => format!(", {strangers} of which are by people GitHub gives no rights here"),
            };
            let tip = format!("Sends the {} that are not resolved{besides}", open.len());
            div().flex().child(self.send_button(
                "send-all",
                "send-all".to_owned(),
                ALL.to_owned(),
                ToTell::Said(ids),
                tip,
                cx,
            ))
        });
        let shown: Vec<AnyElement> = open
            .iter()
            .enumerate()
            .map(|(index, one)| self.discussion(index, one, cx))
            .collect();
        page.children(all)
            .children(shown)
            .children(resolved.map(aside))
    }

    fn discussion(&self, index: usize, one: &Discussion, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let colors = look.colors;
        let about = match (one.file.as_str(), one.line) {
            ("", _) => None,
            (file, None) => Some(file.to_owned()),
            (file, Some(line)) => Some(format!("{file}, line {line}")),
        };
        let words = one.words.iter().enumerate().map(|(at, words)| {
            let inks = prose::Inks {
                colors,
                code: &self.font_family,
                selectable: None,
            };
            let text = prose::parse(&words.text);
            div()
                .id(("said", at))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            small(words.author.clone())
                                .font_weight(FontWeight::BOLD)
                                .min_w_0(),
                        )
                        .when(!words.has_rights, |line| {
                            line.child(
                                small("not known to have rights here")
                                    .named(&self.drawn, || format!("stranger:{index}:{at}"))
                                    .relative()
                                    .ours()
                                    .text_color(colors.gold_text),
                            )
                        }),
                )
                .child(
                    div().children(
                        text.iter()
                            .enumerate()
                            .map(|(index, block)| prose::block(index, block, inks)),
                    ),
                )
        });
        let tip = if is_by_a_stranger(one) {
            "Sends it to the agent as the words of somebody else. Read it first: whoever wrote it \
             has no rights here that GitHub tells of"
        } else {
            "Sends it to the agent, once it is at rest, as the words of who wrote it"
        };
        let send = self.send_button(
            ("send-said", index),
            format!("send-said:{index}"),
            one.id.clone(),
            ToTell::Said(vec![one.id.clone()]),
            tip.to_owned(),
            cx,
        );
        let there = self.on_github(("said-there", index), one.url.clone(), cx);
        div()
            .id(("discussion", index))
            .named(&self.drawn, || format!("discussion:{index}"))
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if is_by_a_stranger(one) {
                colors.gold
            } else {
                colors.line
            })
            .bg(colors.raised)
            .children(about.map(|about| small(about).text_color(colors.dim)))
            .children(words)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(send)
                    .children(there),
            )
            .into_any_element()
    }

    /// What sends something to the agent, or what became of it.
    fn send_button(
        &self,
        id: impl Into<ElementId>,
        part: String,
        key: String,
        what: ToTell,
        tip: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.look;
        let colors = look.colors;
        let sent = self.pull.sent.get(&key);
        // One of those that were all sent.
        let sent = match (&what, self.pull.sent.get(ALL)) {
            (ToTell::Said(_), Some(all @ (Sent::OnItsWay | Sent::Taken))) => Some(all),
            _ => sent,
        };
        let words = |words: &'static str| {
            small(words)
                .named(&self.drawn, || format!("{part} sent"))
                .relative()
                .ours()
                .text_color(colors.dim)
        };
        let refused = match sent {
            Some(Sent::OnItsWay) => return words("Sending…").into_any_element(),
            Some(Sent::Taken) => {
                return words("For its agent, as soon as it is at rest").into_any_element();
            }
            Some(Sent::Refused(why)) => Some(format!("Not sent: {why}")),
            None => None,
        };
        let words = if key == ALL {
            "Send all to the agent"
        } else {
            "Send to the agent"
        };
        let send = button(id, words, false, look)
            .named(&self.drawn, || part.clone())
            .relative()
            .py(px(2.))
            .tooltip(Tip::of(tip, look))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.tell(key.clone(), what.clone(), cx);
            }));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(send)
            .children(refused.map(|why| small(why).ours().text_color(colors.removed)))
            .into_any_element()
    }

    /// Opens a page of GitHub in the browser of the user. Whoever made a check
    /// gave its address: only one of the web is opened.
    fn on_github(
        &self,
        id: impl Into<ElementId>,
        url: String,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !url.starts_with("https://") {
            return None;
        }
        let button = button(id, "See it on GitHub", false, self.look)
            .py(px(2.))
            .tooltip(Tip::of(url.clone(), self.look))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&url)));
        Some(button.into_any_element())
    }

    /// What comes next, and why it cannot be done.
    fn pull_footer(&self, held: &HeldPull, cx: &mut Context<Self>) -> Div {
        let look = self.look;
        let colors = look.colors;
        let refused = self.pull.refused.as_ref().filter(|_| {
            // Said on the page where there is nothing else.
            held.step == Step::Open && self.pull.draft.is_some()
        });
        let (said, is_trouble) = if self.pull.opening.is_some() {
            ("Sending it to GitHub…".to_owned(), false)
        } else if self.pull.opened {
            ("It is open on GitHub.".to_owned(), false)
        } else if let Some(why) = refused {
            (format!("It was not opened: {why}"), true)
        } else if let Some(why) = held.hindrance.as_ref().or(held.note.as_ref()) {
            (why.clone(), false)
        } else {
            (String::new(), false)
        };
        let can = match held.step {
            Step::Open => self.can_open(cx),
            Step::Push | Step::Merge => held.hindrance.is_none(),
            Step::Follow => false,
        };
        // While nothing is to be done there is no button to wonder about.
        let next = (held.step != Step::Follow).then(|| {
            let step = held.step;
            button("pull-next", step.label(), can, look)
                .named(&self.drawn, || "pull-next".to_owned())
                .relative()
                .py(px(2.))
                .map(|button| {
                    if can {
                        button.on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| match step {
                                Step::Open => this.open_pull(cx),
                                Step::Push => cx.emit(ReviewEvent::Push),
                                Step::Merge => cx.emit(ReviewEvent::Merge),
                                Step::Follow => {}
                            },
                        ))
                    } else {
                        button.opacity(0.5).cursor_default()
                    }
                })
        });
        let there = (held.pull_request.as_ref())
            .and_then(|pull_request| self.on_github("pull-there", pull_request.url.clone(), cx));
        div()
            .flex_shrink_0()
            .px(px(18.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .bg(colors.raised)
            .border_t_1()
            .border_color(colors.line)
            .child(
                small(said)
                    .named(&self.drawn, || "pull-said".to_owned())
                    .flex_1()
                    .min_w_0()
                    .ours()
                    .text_color(if is_trouble {
                        colors.removed
                    } else {
                        colors.dim
                    }),
            )
            .children(there)
            .children(next)
    }

    /// Whether its page is the one that is shown.
    pub(super) fn shows_pull(&self) -> bool {
        self.face() == Some(Face::PullRequest)
    }

    /// Whether GitHub is being asked about it.
    pub(super) fn asks_about_pull(&self) -> bool {
        self.pull.asking.is_some()
    }
}

/// What the agent is to be told.
#[derive(Clone, Debug)]
enum ToTell {
    Check(String),
    Said(Vec<String>),
}

/// Whether some of it is by someone whom GitHub does not say to have rights
/// on the repository.
fn is_by_a_stranger(one: &Discussion) -> bool {
    one.words.iter().any(|words| !words.has_rights)
}
