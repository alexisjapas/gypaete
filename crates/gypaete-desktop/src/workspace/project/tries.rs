//! What a topic that is in trial has the user try, on the page of its
//! project: what to open, what to do and what should happen, with what they
//! found. All that was found of a topic is given at once to the agent that is
//! on it, or to one that they agree to start.

use std::collections::HashMap;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity, Focusable as _,
    SharedString, Subscription, Window, div, prelude::*,
};
use gypaete_client::{AnswerStep, Decision, DecisionAnswer, DecisionChoice};
use gypaete_topics::roadmap::Standing;
use gypaete_topics::{Stage, Try};

use super::{Section, Told};
use crate::drawn::Named as _;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::{TITLE_FONT, Words as _};
use crate::tried::{self, About, Found, Tried};
use crate::workspace::Workspace;
use crate::workspace::look::{HEADING_SIZE, Look, button, small};
use crate::workspace::questions::box_inks;
use crate::zoom::px;

/// What was found, and where the user is saying it.
#[derive(Default)]
pub(in crate::workspace) struct Tries {
    pub(in crate::workspace) tried: Tried,
    writing: Option<(About, Entity<TextBox>, Subscription)>,
}

impl Tries {
    pub(in crate::workspace) fn new(tried: Tried) -> Self {
        Self {
            tried,
            writing: None,
        }
    }
}

/// Whether the user can say what they found: it is in the project.
fn can_be_tried(topic: &Standing) -> bool {
    topic.stage == Some(Stage::Trial) && !topic.topic.tries().is_empty()
}

/// What a topic in trial says under its title.
fn head_in_words(all: usize, tried: usize) -> String {
    let things = if all == 1 { "thing" } else { "things" };
    match tried {
        0 => format!("In the project. {all} {things} for you to try"),
        tried => format!("In the project. {all} {things} for you to try, {tried} tried"),
    }
}

/// The same on its card.
pub(super) fn card_in_words(all: usize, tried: usize) -> String {
    format!("To try \u{b7} {tried} of {all}")
}

impl Workspace {
    /// How many things were tried of each topic that has some to try, by its
    /// name, with how many there are.
    pub(super) fn tried_on_topics(
        &self,
        project: &str,
        topics: &[Standing],
    ) -> HashMap<String, (usize, usize)> {
        let topics = topics.iter().filter(|topic| can_be_tried(topic));
        topics
            .map(|topic| {
                let found = tried::of_topic(
                    &self.projects.tries.tried,
                    project,
                    &topic.name,
                    &topic.topic,
                );
                let counts = (topic.topic.tries().len(), found.len());
                (topic.name.clone(), counts)
            })
            .collect()
    }

    pub(super) fn head_of_tries(&self, project: &str, topic: &Standing) -> Option<String> {
        let found = tried::of_topic(
            &self.projects.tries.tried,
            project,
            &topic.name,
            &topic.topic,
        );
        can_be_tried(topic).then(|| head_in_words(topic.topic.tries().len(), found.len()))
    }

    /// What was found, as the agent that has it was given it. `None` when none
    /// has it.
    fn who_has_what_was_found(&self, project: &str, topic: &str) -> Option<&DecisionAnswer> {
        let mut answers = self.questions.list.decided.iter();
        answers.find(|answer| {
            tried::is_found_by_trying(&answer.decision)
                && answer.decision.topic == topic
                && self.others.shown_as(&answer.repository) == project
                && !matches!(answer.step, AnswerStep::Back(_))
        })
    }

    /// The answers changed: what an agent was given as wrong is to be tried
    /// again once it is done.
    pub(in crate::workspace) fn note_who_has_what_was_found(&mut self) {
        for answer in &self.questions.list.decided {
            if tried::is_found_by_trying(&answer.decision) && answer.step == AnswerStep::Taken {
                let project = self.others.shown_as(&answer.repository);
                let tried = &mut self.projects.tries.tried;
                tried::forget_what_is_wrong(tried, project, &answer.decision.topic);
            }
        }
    }

    /// An agent was started with what was found: it has it, whatever the
    /// daemon says of it by now.
    pub(in crate::workspace) fn note_who_was_started_with_it(
        &mut self,
        project: &str,
        given: &Decision,
    ) {
        if tried::is_found_by_trying(given) {
            let tried = &mut self.projects.tries.tried;
            tried::forget_what_is_wrong(tried, project, &given.topic);
        }
    }

    /// Lets go of what was found of what no file has any more. What the user
    /// wrote is kept as long as its topic is there: a text that changed is
    /// tried again, and nobody was told yet what was wrong with the one before.
    pub(super) fn settle_tries(&mut self, project: &str) {
        let Some(known) = self.projects.told.get(project) else {
            return;
        };
        let Some(there) = known.topics.all_to_try() else {
            return;
        };
        let topics = known.topics.names().unwrap_or_default();
        let tries = there.into_iter();
        let there: Vec<About> = tries
            .map(|(name, what)| About::new(project, name, what))
            .collect();
        let tries = &mut self.projects.tries;
        let is_there = |about: &About| about.project != project || there.contains(about);
        tries.tried.retain(|about, found| {
            let is_written = matches!(found, Found::Wrong(_)) && topics.contains(&about.topic);
            is_there(about) || is_written
        });
        let is_kept = |about: &About| is_there(about) || tries.tried.contains_key(about);
        if tries.writing.as_ref().is_some_and(|(it, ..)| !is_kept(it)) {
            tries.writing = None;
        }
    }

    /// Whether the user is saying what is wrong: the keys are for it.
    pub(in crate::workspace) fn writes_what_is_wrong(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let writing = self.projects.tries.writing.as_ref();
        writing.is_some_and(|(_, words, _)| words.focus_handle(cx).is_focused(window))
    }

    fn remeasure_topic(&mut self, cx: &mut Context<Self>) {
        let project = self.project_open().map(str::to_owned);
        if let Some(told) = project.and_then(|project| self.projects.told.get(&project)) {
            told.remeasure(Section::Topic);
        }
        cx.notify();
    }

    /// Notes what was found, or takes it back.
    fn note_found(&mut self, about: About, found: Option<Found>, cx: &mut Context<Self>) {
        let tries = &mut self.projects.tries;
        if tries.writing.as_ref().is_some_and(|(it, ..)| *it == about) {
            tries.writing = None;
        }
        match found {
            Some(found) => tries.tried.insert(about, found),
            None => tries.tried.remove(&about),
        };
        self.remeasure_topic(cx);
    }

    /// Opens where the user says what is wrong. It counts as found once there
    /// is a word.
    fn say_what_is_wrong(&mut self, about: About, window: &mut Window, cx: &mut Context<Self>) {
        let inks = box_inks(self.look(window, cx));
        let before = match self.projects.tries.tried.get(&about) {
            Some(Found::Wrong(words)) => words.clone(),
            _ => String::new(),
        };
        let words = cx.new(|cx| TextBox::new(&before, "What you did, and what you saw", inks, cx));
        let on = about.clone();
        let subscription =
            cx.subscribe_in(&words, window, move |this, words, event, window, cx| {
                match event {
                    TextBoxEvent::Changed => {
                        let words = words.read(cx).text().to_owned();
                        let tried = &mut this.projects.tries.tried;
                        if words.trim().is_empty() {
                            tried.remove(&on);
                        } else {
                            tried.insert(on.clone(), Found::Wrong(words));
                        }
                    }
                    TextBoxEvent::Done | TextBoxEvent::Cancelled => {
                        this.projects.tries.writing = None;
                        window.focus(&this.focus_handle, cx);
                    }
                }
                this.remeasure_topic(cx);
            });
        window.focus(&words.focus_handle(cx), cx);
        self.projects.tries.writing = Some((about, words, subscription));
        self.remeasure_topic(cx);
    }

    /// Gives all that was found of a topic to the agent that is on it, or to
    /// one that the user is asked to start.
    fn give_what_was_found(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        let Some(told) = self.projects.told.get(&project) else {
            return;
        };
        let Some(topic) = told.topics.shown(name) else {
            return;
        };
        let found = tried::of_topic(&self.projects.tries.tried, &project, name, topic);
        let left = tried::left_of_topic(&self.projects.tries.tried, &project, name, topic);
        if (found.is_empty() && left.is_empty())
            || self.who_has_what_was_found(&project, name).is_some()
        {
            return;
        }
        let decision = tried::as_decision(name, topic.title());
        let words = tried::in_words(&found, left.len());
        let told = tried::told(name, &found, &left);
        self.projects.tries.writing = None;
        self.give_or_start(
            project,
            decision,
            DecisionChoice::Words,
            words,
            told,
            window,
            cx,
        );
        self.remeasure_topic(cx);
    }

    /// What there is to try of a topic, in the order of its file.
    pub(super) fn tries_of(
        &self,
        project: &str,
        topic: &Standing,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let tries = topic.topic.tries();
        let left = tried::left_of_topic(
            &self.projects.tries.tried,
            project,
            &topic.name,
            &topic.topic,
        );
        if tries.is_empty() && left.is_empty() {
            return None;
        }
        let colors = look.colors;
        let can_say = can_be_tried(topic);
        let has_it = self.who_has_what_was_found(project, &topic.name);
        let found = tried::of_topic(
            &self.projects.tries.tried,
            project,
            &topic.name,
            &topic.topic,
        );
        let title = (!can_say && !tries.is_empty()).then(|| {
            div()
                .pt(px(4.))
                .font_family(TITLE_FONT)
                .text_size(HEADING_SIZE)
                .child("To try once it is there")
        });
        let list: Vec<Div> = (tries.iter().enumerate())
            .map(|(nth, what)| {
                let about = About::new(project, &topic.name, what);
                let can_say = can_say && has_it.is_none();
                self.one_to_try(nth, what, about, can_say, look, window, cx)
            })
            .collect();
        let lines = left.iter().enumerate().map(|(nth, (about, _))| {
            let about = About::clone(about);
            self.one_left(nth, about, has_it.is_none(), look, window, cx)
        });
        let lines: Vec<Div> = lines.collect();
        let end = match has_it {
            Some(answer) => {
                let words = match answer.step {
                    AnswerStep::Held(_) => "Its agent is given what you found once it is at rest.",
                    _ => "Its agent has what you found, and is to write it down.",
                };
                Some(
                    small(words)
                        .named(&self.drawn, || "tried-given".to_owned())
                        .relative()
                        .text_color(colors.dim),
                )
            }
            None if (can_say && !found.is_empty()) || !left.is_empty() => {
                let name = topic.name.clone();
                let give = button("tried-give", "Give this to an agent", true, look)
                    .named(&self.drawn, || "tried-give".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.give_what_was_found(&name, window, cx);
                    }));
                Some(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(tried::in_words(&found, left.len()))
                        .child(give),
                )
            }
            None => None,
        };
        let end = end.map(|end| end.pt(px(10.)).border_t_1().border_color(colors.line));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(title)
                .children(list)
                .children(lines)
                .children(end),
        )
    }

    /// What the user wrote of something to try that is no longer there as it
    /// was.
    fn one_left(
        &self,
        nth: usize,
        about: About,
        can_say: bool,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let title = SharedString::from(about.title().to_owned());
        let said = self.words_on(&about, format!("try-left:{nth}"), look, window, cx);
        let undo = can_say.then(|| {
            let id = format!("try-undo-left:{nth}");
            small("Undo")
                .ours()
                .id(ElementId::Name(id.clone().into()))
                .named(&self.drawn, || id)
                .relative()
                .text_color(colors.dim)
                .cursor_pointer()
                .hover(move |style| style.text_color(colors.text))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.note_found(about.clone(), None, cx);
                }))
        });
        div()
            .pt(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .border_t_1()
            .border_color(colors.line)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    )
                    .child(small("Something is wrong").ours().text_color(colors.failed))
                    .children(undo),
            )
            .child(
                small("What there is to try was written again since. What you wrote is kept:")
                    .text_color(colors.dim),
            )
            .children(said)
    }

    /// What the user wrote is wrong, or where they are writing it, under this
    /// name.
    fn words_on(
        &self,
        about: &About,
        name: String,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = look.colors;
        let tries = &self.projects.tries;
        let writing = tries.writing.as_ref().filter(|(it, ..)| it == about);
        let said = match (writing, tries.tried.get(about)) {
            (Some((_, words, _)), _) => {
                words.update(cx as &mut App, |words, _| words.fit(box_inks(look)));
                let is_focused = words.focus_handle(cx).is_focused(window);
                let border = if is_focused {
                    colors.accent
                } else {
                    colors.line
                };
                div().border_color(border).child(words.clone())
            }
            (None, Some(Found::Wrong(words))) => div()
                .border_color(colors.line)
                .child(SharedString::from(words.trim().to_owned())),
            _ => return None,
        };
        Some(
            said.named(&self.drawn, || name)
                .relative()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(6.))
                .border_1()
                .bg(colors.background),
        )
    }

    #[expect(clippy::too_many_arguments, reason = "all that one is drawn with")]
    fn one_to_try(
        &self,
        nth: usize,
        what: &Try,
        about: About,
        can_say: bool,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let tries = &self.projects.tries;
        let found = tries.tried.get(&about);
        let writing = tries.writing.as_ref().filter(|(it, ..)| *it == about);
        let id = |part: &str| format!("try-{part}:{nth}");
        let says = found.map(|found| match found {
            Found::Works => ("It works", colors.done),
            Found::Wrong(_) => ("Something is wrong", colors.failed),
        });
        let undo = (can_say && found.is_some()).then(|| {
            let about = about.clone();
            small("Undo")
                .ours()
                .id(ElementId::Name(id("undo").into()))
                .named(&self.drawn, || id("undo"))
                .relative()
                .text_color(colors.dim)
                .cursor_pointer()
                .hover(move |style| style.text_color(colors.text))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.note_found(about.clone(), None, cx);
                }))
        });
        let head = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(SharedString::from(what.title.clone())),
            )
            .children(says.map(|(words, ink)| small(words).ours().text_color(ink)))
            .children(undo);
        let details = [
            ("Open", &what.open),
            ("Do", &what.act),
            ("Expect", &what.expect),
        ];
        // What works needs no more words.
        let details = details
            .into_iter()
            .filter(|(_, text)| found != Some(&Found::Works) && !text.is_empty())
            .map(|(name, text)| {
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(54.))
                            .flex_shrink_0()
                            .ours()
                            .text_color(colors.dim)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(SharedString::from(text.clone())),
                    )
            });
        let said = self.words_on(
            &about,
            id(if writing.is_some() { "words" } else { "said" }),
            look,
            window,
            cx,
        );
        let buttons = (can_say && found.is_none()).then(|| {
            let (works, wrong) = (about.clone(), about);
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    button(ElementId::Name(id("works").into()), "It works", false, look)
                        .named(&self.drawn, || id("works"))
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.note_found(works.clone(), Some(Found::Works), cx);
                        })),
                )
                .children(writing.is_none().then(|| {
                    button(
                        ElementId::Name(id("wrong").into()),
                        "Something is wrong\u{2026}",
                        false,
                        look,
                    )
                    .named(&self.drawn, || id("wrong"))
                    .relative()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.say_what_is_wrong(wrong.clone(), window, cx);
                        },
                    ))
                }))
        });
        div()
            .pt(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .border_t_1()
            .border_color(colors.line)
            .child(head)
            .children(details)
            .children(said)
            .children(buttons)
    }

    /// Shows what else the file of a topic says, or folds it, when what there
    /// is to try comes first.
    pub(super) fn fold_of_topic(
        &self,
        told: &Told,
        topic: &Standing,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = look.colors;
        if !can_be_tried(topic) {
            return None;
        }
        let words = if told.topics.more {
            "Fold its steps and the rest of its text"
        } else {
            "Show its steps and the rest of its text"
        };
        Some(
            div().flex().child(
                small(words)
                    .ours()
                    .id("topic-more")
                    .named(&self.drawn, || "topic-more".to_owned())
                    .relative()
                    .cursor_pointer()
                    .text_color(colors.dim)
                    .hover(move |style| style.text_color(colors.text))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let project = this.project_open().map(str::to_owned);
                        let told = project.and_then(|it| this.projects.told.get_mut(&it));
                        if let Some(told) = told {
                            told.topics.more = !told.topics.more;
                        }
                        this.remeasure_topic(cx);
                    })),
            ),
        )
    }

    /// Whether the steps and the text of a topic are shown.
    pub(super) fn shows_more_of(told: &Told, topic: &Standing) -> bool {
        told.topics.more || !can_be_tried(topic)
    }

    /// What was found and not given yet, for the tests to see.
    #[cfg(test)]
    pub(crate) fn what_was_found(&self) -> Vec<(String, Found)> {
        let tried = self.projects.tries.tried.iter();
        let mut tried: Vec<_> = tried
            .map(|(about, found)| (about.topic.clone(), found.clone()))
            .collect();
        tried.sort_by_key(|(topic, found)| (topic.clone(), *found != Found::Works));
        tried
    }
}
