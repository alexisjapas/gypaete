//! The review in words of a worktree that is ready (ADR 0059), the first face
//! of its review: what it does for the user, what to look at before merging
//! and who says each thing, with what asks its author for a change and what
//! merges it.

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, FontWeight, Hsla, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*,
};
use gypaete_client::Readiness;

use super::super::super::look::{
    HEADING_SIZE, Look, SMALL_TEXT_SIZE, TITLE_SIZE, Tip, button, chip, small,
};
use super::{HeldPull, ReviewEvent, ReviewView};
use crate::drawn::Named as _;
use crate::marks::{Voucher, voucher};
use crate::review::{self, Facts, GOOD_TO_KNOW, Page, ToLookAt, Who};
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::{TITLE_FONT, Words as _};
use crate::zoom::px;

/// The faces of the review of a worktree that is ready, or that has a pull
/// request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Face {
    /// What it does, in words, and who says it.
    #[default]
    Words,
    /// The changes, line by line (ADR 0032).
    Code,
    /// Its pull request, or what opening one would send (ADR 0065).
    PullRequest,
}

/// What the window knows that the page is made of, as of this frame.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    pub(in crate::workspace) readiness: Readiness,
    /// The commit that is ready.
    pub(in crate::workspace) head: String,
    pub(in crate::workspace) review_off: bool,
    /// The keys of the points the user said do not matter.
    pub(in crate::workspace) waved: Vec<String>,
    /// What was sent last to its author from here: the keys of the points,
    /// and what became of it.
    pub(in crate::workspace) told: Option<(Vec<String>, String)>,
    /// Who what is asked here goes to, or why nothing can go now.
    pub(in crate::workspace) to: Result<String, String>,
    /// What merges it, or what comes in the place of that where its
    /// repository is merged by pull request: what the button says, and why.
    pub(in crate::workspace) next: (&'static str, &'static str),
}

/// The page in words, and what is written in it.
#[derive(Default)]
pub(super) struct Words {
    pub(super) face: Face,
    pub(super) held: Option<Held>,
    /// What the user asks its author, written at the bottom.
    ask: Option<Entity<TextBox>>,
    subscription: Option<Subscription>,
    scroll: ScrollHandle,
    /// All of what is good to know is shown, and the points that were waved.
    more: bool,
    unfolded: Vec<String>,
    /// The pictures of the window, before and after.
    pub(super) shots: super::pictures::Shots,
    /// The page as it was drawn last.
    pub(super) page: Option<Page>,
}

const ASK_HINT_FOR_NO_ONE: &str = "Ask for a change…";
/// How wide the words of the page go at most, to be read.
pub(super) const READABLE: f32 = 760.;

impl Words {
    /// What is written in the field, which goes with a point sent from here.
    pub(super) fn asked(&self, cx: &gpui::App) -> String {
        self.ask
            .as_ref()
            .map(|ask| ask.read(cx).text().trim().to_owned())
            .unwrap_or_default()
    }
}

impl ReviewView {
    /// Takes what the window knows of the worktree: its review when it is
    /// ready, and its pull request where it has one or can have one. Where
    /// there is neither, the page has its code alone.
    pub(in crate::workspace) fn hold(&mut self, held: Option<Held>, pull: Option<HeldPull>) {
        let became_ready = self.words.held.is_none() && held.is_some();
        self.words.held = held;
        self.hold_pull(pull);
        let (words, pull) = (self.words.held.is_some(), self.pull.held.is_some());
        if pull && std::mem::take(&mut self.pull.wanted) {
            self.words.face = Face::PullRequest;
        }
        self.words.face = match self.words.face {
            Face::PullRequest if pull => Face::PullRequest,
            // Its words come first.
            _ if became_ready => Face::Words,
            Face::Words if words => Face::Words,
            Face::PullRequest if words => Face::Words,
            Face::PullRequest | Face::Words | Face::Code => Face::Code,
        };
    }

    /// The face that is shown, when it has several.
    pub(crate) fn face(&self) -> Option<Face> {
        let has_several = self.words.held.is_some() || self.pull.held.is_some();
        has_several.then_some(self.words.face)
    }

    pub(crate) fn show_face(&mut self, face: Face, cx: &mut Context<Self>) {
        let is_there = match face {
            Face::Words => self.words.held.is_some(),
            Face::PullRequest => self.pull.held.is_some(),
            Face::Code => self.face().is_some(),
        };
        if is_there && self.words.face != face {
            self.words.face = face;
            cx.notify();
        }
    }

    /// The page as it was drawn last.
    pub(crate) fn words_page(&self) -> Option<&Page> {
        self.words
            .page
            .as_ref()
            .filter(|_| self.face() == Some(Face::Words))
    }

    /// What is written in the field at the bottom.
    pub(crate) fn asked(&self, cx: &gpui::App) -> String {
        self.words.asked(cx)
    }

    /// Empties the field, once what it had was sent.
    pub(crate) fn clear_asked(&mut self, cx: &mut Context<Self>) {
        if let Some(ask) = self.words.ask.clone() {
            ask.update(cx, |ask, cx| ask.clear(cx));
        }
    }

    /// The field, made the first time it is needed.
    pub(super) fn prepare_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inks = self.inks();
        let hint = match self.words.held.as_ref().map(|held| &held.to) {
            Some(Ok(_)) => SharedString::from(format!("Ask {} for a change…", self.place.worktree)),
            _ => SharedString::from(ASK_HINT_FOR_NO_ONE),
        };
        let ask = self
            .words
            .ask
            .get_or_insert_with(|| cx.new(|cx| TextBox::new("", hint, inks, cx)))
            .clone();
        ask.update(cx, |ask, _| ask.fit(inks));
        if self.words.subscription.is_none() {
            let subscription =
                cx.subscribe_in(&ask, window, |this, ask, event, window, cx| match event {
                    TextBoxEvent::Changed => cx.notify(),
                    TextBoxEvent::Done => {
                        let text = ask.read(cx).text().trim().to_owned();
                        if !text.is_empty() {
                            cx.emit(ReviewEvent::Ask(text));
                        }
                    }
                    TextBoxEvent::Cancelled => window.focus(&this.focus_handle, cx),
                });
            self.words.subscription = Some(subscription);
        }
    }

    /// The faces there are, above them.
    pub(super) fn faces(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let shown = self.face()?;
        let look = self.look;
        let face = |face: Face, words: &'static str, name: &'static str| {
            chip(name, shown == face, look)
                .named(&self.drawn, || name.to_owned())
                .relative()
                .py(px(1.))
                .child(words)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.show_face(face, cx);
                }))
        };
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(
                    (self.words.held.is_some()).then(|| face(Face::Words, "In words", "in-words")),
                )
                .child(face(Face::Code, "The code", "the-code"))
                .children(
                    (self.pull.held.is_some())
                        .then(|| face(Face::PullRequest, "GitHub", "on-github")),
                ),
        )
    }

    /// The page in words.
    pub(super) fn words(&mut self, now_unix_ms: u64, cx: &mut Context<Self>) -> AnyElement {
        let Some(held) = self.words.held.clone() else {
            return div().into_any_element();
        };
        let page = review::page(&Facts {
            worktree: &self.place.worktree,
            head: &held.head,
            readiness: &held.readiness,
            changes: self.answered.then_some(&self.changes.told),
            review_off: held.review_off,
            now_unix_ms,
            waved: &held.waved,
        });
        let look = self.look;
        let colors = look.colors;
        let sent: &[String] = held.told.as_ref().map_or(&[], |(keys, _)| keys);

        let title = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .named(&self.drawn, || "words-title".to_owned())
                    .font_family(TITLE_FONT)
                    .text_size(TITLE_SIZE)
                    .child(page.title.clone()),
            )
            .child(small(page.under.clone()).ours().text_color(colors.dim));

        let chips = page.chips.iter().enumerate().map(|(index, chip)| {
            let open = chip.gold
                && !page.to_look_at.is_empty()
                && page
                    .to_look_at
                    .iter()
                    .filter(|point| !point.waved)
                    .all(|point| sent.contains(&point.key));
            let words = if open {
                match page.points() {
                    1 => "1 point sent".to_owned(),
                    count => format!("{count} points sent"),
                }
            } else {
                chip.said.words.clone()
            };
            let gold = chip.gold && !open;
            let (ground, ink) = if gold {
                (colors.gold, colors.on_gold)
            } else {
                (colors.raised, colors.text)
            };
            div()
                .named(&self.drawn, || format!("words-mark:{index}"))
                .relative()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(2.))
                .rounded_full()
                .border_1()
                .border_color(if gold { colors.gold } else { colors.line })
                .bg(ground)
                .text_color(ink)
                .text_size(SMALL_TEXT_SIZE)
                .child(mark(chip.said.who, ink))
                .child(div().ours().child(words))
        });
        let chips = div().flex().flex_wrap().gap(px(6.)).children(chips);

        let state = page.state.as_ref().map(|state| {
            div()
                .named(&self.drawn, || "words-state".to_owned())
                .relative()
                .flex()
                .gap(px(8.))
                .text_color(colors.dim)
                .child(mark(state.who, colors.dim).mt(px(3.)))
                .child(div().flex_1().min_w_0().ours().child(state.words.clone()))
        });

        let for_you = (!page.for_you.is_empty()).then(|| {
            let lines = page.for_you.iter().enumerate().map(|(index, said_here)| {
                saying(said_here.who, &said_here.words, colors.text, colors.dim)
                    .named(&self.drawn, || format!("for-you:{index}"))
                    .relative()
            });
            section("What changes for you", look).children(lines)
        });

        let pictures = self.pictures(&page, cx);

        let to_look_at = (!page.to_look_at.is_empty()).then(|| {
            let points: Vec<AnyElement> = page
                .to_look_at
                .iter()
                .map(|point| self.point(point, &held, cx))
                .collect();
            section("To look at", look).children(points)
        });

        let shown = if self.words.more {
            page.good_to_know.len()
        } else {
            page.good_to_know.len().min(GOOD_TO_KNOW)
        };
        let folded = page.good_to_know.len() - shown;
        let good = page.good_to_know[..shown]
            .iter()
            .enumerate()
            .map(|(index, said_here)| {
                saying(said_here.who, &said_here.words, colors.text, colors.dim)
                    .named(&self.drawn, || format!("good-to-know:{index}"))
                    .relative()
            });
        let good_to_know = section("Good to know", look)
            .children(good)
            .when(page.good_to_know.is_empty(), |section| {
                section.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_color(colors.dim)
                        .child(mark(Who::Reviewer, colors.dim).mt(px(3.)))
                        .child(div().ours().child("Nothing to watch")),
                )
            })
            .when(folded > 0, |section| {
                section.child(
                    div()
                        .id("good-to-know-more")
                        .named(&self.drawn, || "good-to-know-more".to_owned())
                        .cursor_pointer()
                        .text_color(colors.accent)
                        .ours()
                        .child(format!("{folded} more"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.words.more = true;
                            cx.notify();
                        })),
                )
            });

        let checked = (!page.checked.is_empty()).then(|| {
            let lines = page.checked.iter().map(|line| {
                div()
                    .flex()
                    .gap(px(8.))
                    .text_color(colors.dim)
                    .child(mark(Who::Checked, colors.dim).mt(px(3.)))
                    .child(div().flex_1().min_w_0().ours().child(line.clone()))
            });
            section("Checked by Gypaete", look)
                .named(&self.drawn, || "words-checked".to_owned())
                .relative()
                .children(lines)
        });

        let body = div()
            .id("words")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.words.scroll)
            .child(
                div()
                    .w_full()
                    .px(px(24.))
                    .py(px(18.))
                    .max_w(px(READABLE))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(title)
                    .child(chips)
                    .children(state)
                    .children(for_you)
                    .child(pictures)
                    .children(to_look_at)
                    .child(good_to_know)
                    .children(checked),
            );

        let footer = self.words_footer(&held, cx);
        self.words.page = Some(page);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .child(footer)
            .into_any_element()
    }

    /// A point to look at, in gold, with what is done of it from here.
    fn point(&self, point: &ToLookAt, held: &Held, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let colors = look.colors;
        let key = point.key.clone();
        let name = format!("point:{key}");
        if point.waved && !self.words.unfolded.contains(&key) {
            let unfold = key.clone();
            return div()
                .id(SharedString::from(name.clone()))
                .named(&self.drawn, || name.clone())
                .flex()
                .gap(px(8.))
                .cursor_pointer()
                .text_color(colors.dim)
                .tooltip(Tip::of("Show it again".to_owned(), look))
                .child(mark(Who::Reviewer, colors.dim).mt(px(3.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("You said it does not matter · {}", point.what)),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.words.unfolded.push(unfold.clone());
                    cx.notify();
                }))
                .into_any_element();
        }
        let sent = held
            .told
            .as_ref()
            .filter(|(keys, _)| keys.contains(&key))
            .map(|(_, said)| said.clone());
        let can_go = held.to.is_ok();
        let fix_tip = match &held.to {
            Ok(to) => {
                format!("Sends this point to {to}, with what is written at the bottom if anything")
            }
            Err(why) => why.clone(),
        };
        let fix = button(
            SharedString::from(format!("fix:{key}")),
            "Have it fixed",
            false,
            look,
        )
        .named(&self.drawn, || format!("fix:{key}"))
        .relative()
        .py(px(2.))
        .bg(colors.gold)
        .border_color(colors.gold)
        .text_color(colors.on_gold)
        .tooltip(Tip::of(fix_tip, look))
        .map(|button| {
            let key = key.clone();
            if can_go {
                button.on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.emit(ReviewEvent::Fix(key.clone()));
                }))
            } else {
                button.opacity(0.5).cursor_default()
            }
        });
        let waved = point.waved;
        let wave = button(
            SharedString::from(format!("wave:{key}")),
            if waved {
                "It matters after all"
            } else {
                "It does not matter"
            },
            false,
            look,
        )
        .named(&self.drawn, || format!("wave:{key}"))
        .relative()
        .py(px(2.))
        .tooltip(Tip::of(
            "Nothing is sent: it is folded, and kept so".to_owned(),
            look,
        ))
        .on_click({
            let key = key.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.words.unfolded.retain(|unfolded| *unfolded != key);
                cx.emit(ReviewEvent::Wave(key.clone(), !waved));
            })
        });
        let actions = match sent {
            Some(said) => div().flex().items_center().gap(px(10.)).child(
                small(said)
                    .named(&self.drawn, || format!("sent:{key}"))
                    .relative()
                    .ours()
                    .text_color(colors.gold_text),
            ),
            None => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(fix)
                .child(wave),
        };
        div()
            .named(&self.drawn, || name.clone())
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(colors.gold)
            .bg(colors.wash)
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(mark(Who::Reviewer, colors.gold_text).mt(px(3.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                small("A second agent · look at it before merging")
                                    .ours()
                                    .text_color(colors.gold_text),
                            )
                            .child(div().child(point.what.clone())),
                    ),
            )
            .children(point.answer.as_ref().map(|answer| {
                saying(
                    Who::Author,
                    &format!("Its author answers: {answer}"),
                    colors.text,
                    colors.dim,
                )
            }))
            .child(actions)
            .into_any_element()
    }

    /// The field that asks its author for a change, and what merges it.
    fn words_footer(&self, held: &Held, cx: &mut Context<Self>) -> Div {
        let look = self.look;
        let colors = look.colors;
        let (words, tip) = held.next;
        let merge = button("words-merge", words, true, look)
            .named(&self.drawn, || "words-merge".to_owned())
            .relative()
            .py(px(2.))
            .tooltip(Tip::of(tip.to_owned(), look))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ReviewEvent::Merge)));
        let field = self.words.ask.clone().map(|ask| {
            div()
                .id("words-ask")
                .named(&self.drawn, || "words-ask".to_owned())
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.background)
                .cursor_text()
                .child(ask)
        });
        let why = held.to.as_ref().err().map(|why| {
            small(why.clone())
                .named(&self.drawn, || "words-hindrance".to_owned())
                .relative()
                .ours()
                .text_color(colors.dim)
        });
        let told = held
            .told
            .as_ref()
            .filter(|(keys, _)| keys.is_empty())
            .map(|(_, said)| {
                small(said.clone())
                    .named(&self.drawn, || "words-told".to_owned())
                    .relative()
                    .ours()
                    .text_color(colors.dim)
            });
        div()
            .flex_shrink_0()
            .px(px(18.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .bg(colors.raised)
            .border_t_1()
            .border_color(colors.line)
            .children(told)
            .children(why)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .children(field)
                    .child(merge),
            )
    }
}

/// The heading of what goes together on the page, with it under.
pub(super) fn section(title: &'static str, look: Look) -> Div {
    div().flex().flex_col().gap(px(8.)).child(
        div()
            .text_size(HEADING_SIZE)
            .font_weight(FontWeight::BOLD)
            .text_color(look.colors.text)
            .ours()
            .child(title),
    )
}

pub(in crate::workspace) fn mark(who: Who, color: Hsla) -> Div {
    let of = match who {
        Who::Checked => Voucher::Checked,
        Who::Reviewer => Voucher::Reviewer,
        Who::Author => Voucher::Author,
    };
    div()
        .flex_shrink_0()
        .size(px(14.))
        .child(voucher(of, px(14.), color))
}

/// Words as their voucher says them: those of its author between quotes, in
/// italics.
pub(in crate::workspace) fn said(who: Who, words: String) -> Div {
    match who {
        Who::Author => div().italic().child(format!("“{words}”")),
        Who::Checked | Who::Reviewer => div().child(words),
    }
}

/// A line of the page with its mark before it.
fn saying(who: Who, words: &str, text: Hsla, dim: Hsla) -> Div {
    let ink = if who == Who::Author { dim } else { text };
    div()
        .flex()
        .gap(px(8.))
        .text_color(ink)
        .child(mark(who, dim).mt(px(3.)))
        .child(said(who, words.to_owned()).flex_1().min_w_0())
}
