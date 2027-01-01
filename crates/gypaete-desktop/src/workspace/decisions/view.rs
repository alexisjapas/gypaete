//! How a decision that is written in the files of a project is drawn once it
//! is open: the others beside it, what there is to know, and what answers it.
//! A question of an agent is not drawn here: it opens beside its agent (ADR
//! 0046).

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, SharedString, Stateful, Window, div,
    list, prelude::*, relative,
};
use gypaete_client::{AnswerStep, Decision, DecisionAnswer, DecisionChoice, Question, SessionInfo};

use super::{Open, ToDecide};
use crate::computers::{bare, computer_of};
use crate::drawn::Named as _;
use crate::prose;
use crate::replies::{self, About};
use crate::status;
use crate::theme::{TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::workspace::Workspace;
use crate::workspace::look::{
    ALL_PROJECTS, Look, SECTION_TITLE_SIZE, TITLE_SIZE, face, small, small_said,
};
use crate::workspace::project::{AROUND, WIDE};
use crate::workspace::questions::{TEXT_WIDTH, age, box_inks, now_unix_ms};
use crate::zoom::{Px, px};

/// How wide the room is for the list to be beside the decision.
const SIDE_BY_SIDE: Px = Px(780.);
/// How wide the list is there.
const LIST: Px = Px(320.);
/// How large what is asked is written.
const ASKED: Px = Px(30.);

/// Where something that is written comes from, in a few words.
pub(in crate::workspace) fn from_in_words(decision: &Decision) -> &'static str {
    match (decision.topic.as_str(), decision.worktree.as_str()) {
        ("", "") => "A document nobody has asked you about",
        ("", _) => "A document on a branch, that nobody has asked you about",
        _ => "Written in its topic",
    }
}

/// What there is to know before one decides, by its title: what the asker
/// said, or else what the record says in short, or what the topic is for.
/// Nothing is made up.
fn sections(decision: &Decision) -> Vec<(&'static str, &str)> {
    let mut sections = vec![
        ("What it changes for you", decision.changes.as_str()),
        ("What is recommended", &decision.recommended),
        ("If you refuse", &decision.refused),
    ];
    if decision.changes.is_empty() {
        sections.insert(0, ("In short", &decision.short));
    }
    sections.retain(|(_, words)| !words.is_empty());
    if sections.is_empty() && !decision.purpose.is_empty() {
        sections.push(("What the topic is for", &decision.purpose));
    }
    sections
}

/// Where an answer goes, before it is given.
fn way_in_words(agent: Option<&SessionInfo>, answers: bool) -> String {
    match agent {
        Some(tab) if tab.is_at_rest() => format!(
            "Your answer goes to the agent that is on it, \u{201c}{}\u{201d}, which writes it down \
             and goes on.",
            status::label_without_sign(tab)
        ),
        Some(tab) => format!(
            "Your answer goes to the agent that is on it, \u{201c}{}\u{201d}, once it ends its \
             turn.",
            status::label_without_sign(tab)
        ),
        None if answers => "No agent is on it. You are asked first whether to start one, which \
                            writes your answer down and does what follows from it."
            .to_owned(),
        None => "Its computer does not answer: what you write is kept until it does.".to_owned(),
    }
}

/// Words that lead somewhere.
fn link(name: &'static str, words: impl Into<SharedString>, look: Look) -> Stateful<Div> {
    let colors = look.colors;
    div()
        .id(name)
        .flex_shrink_0()
        .py(px(5.))
        .text_color(colors.title_on_stone)
        .cursor_pointer()
        .hover(move |style| style.text_color(colors.lit))
        .ours()
        .child(words.into())
}

impl Workspace {
    pub(in crate::workspace) fn decision(&self, about: &About) -> Option<&Decision> {
        self.find_decision(about).map(|(_, decision)| decision)
    }

    /// Who asked a question, and when.
    pub(in crate::workspace) fn asked_by_in_words(&self, question: &Question) -> String {
        let session = question.session.as_ref();
        let who = match session.and_then(|session| self.session(session)) {
            Some(_) => "Asked by an agent",
            None => "Asked by an agent whose session is closed",
        };
        match age(question.asked_unix_ms, now_unix_ms()).as_str() {
            "now" => format!("{who}, just now"),
            age => format!("{who}, {age} ago"),
        }
    }

    /// What is said when some files were not looked at, or could not be: a
    /// decision may be in one of them.
    pub(crate) fn not_looked_at_in_words(&self, project: Option<&str>) -> Option<String> {
        let left_out = match self.not_looked_at(project) {
            0 => None,
            1 => Some(
                "1 file or line was not looked at: it may have something to decide.".to_owned(),
            ),
            count => Some(format!(
                "{count} files or lines were not looked at: there may be something to decide in \
                 them."
            )),
        };
        let failed = self.not_read(project).into_iter().map(|(name, why)| {
            let project = bare(name);
            match computer_of(name) {
                None => format!("What is to be decided in {project} could not be read: {why}."),
                Some(computer) => format!(
                    "What is to be decided in {project} on {computer} could not be read: {why}."
                ),
            }
        });
        let said: Vec<String> = left_out.into_iter().chain(failed).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// The decision that is open, in the place of the page it was opened
    /// from.
    pub(in crate::workspace) fn decision_page(
        &self,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.decisions.open.as_ref()?;
        let page = div()
            .id("decision-page")
            .named(&self.drawn, || "decision-page".to_owned())
            .relative()
            .size_full()
            .bg(look.colors.background)
            .line_height(relative(1.35));
        if let Some(reading) = &open.reading {
            if let Some(Ok((_, list))) = &reading.text {
                reading.zoom.again_if_zoomed(list);
            }
            return Some(
                page.flex()
                    .flex_col()
                    .child(self.document_of_decision(open, look, cx))
                    .into_any_element(),
            );
        }
        let around = if look.compact { Px(14.) } else { AROUND };
        let room = (self.beside.room() - around * 2.).min(WIDE.on_screen());
        let back = match &open.within {
            Some(project) => format!("Back to {}", bare(project)),
            None => format!("Back to {}", ALL_PROJECTS.to_lowercase()),
        };
        let back = div().flex().child(
            link("back-to-page", back, look)
                .named(&self.drawn, || "back-to-page".to_owned())
                .relative()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_decision(window, cx);
                })),
        );
        let others = self.others_to_decide(open, look, cx);
        let article = self.decision_article(open, look, window, cx);
        let content = if room >= SIDE_BY_SIDE {
            let side = div()
                .w(LIST)
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(back)
                .children(others);
            div()
                .flex()
                .items_start()
                .gap(px(36.))
                .child(side)
                .child(article.flex_1().min_w_0())
        } else {
            // What was opened comes first.
            div()
                .flex()
                .flex_col()
                .gap(px(if look.compact { 8. } else { 14. }))
                .child(back)
                .child(article)
                .children(others.map(|others| others.pt(px(12.))))
        };
        Some(
            page.overflow_y_scroll()
                .child(
                    div()
                        .p(around)
                        .flex()
                        .justify_center()
                        .child(content.w_full().max_w(WIDE)),
                )
                .into_any_element(),
        )
    }

    /// All that waits to be decided there, with the one that is open.
    fn others_to_decide(&self, open: &Open, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let waits = self.to_decide(open.within.as_deref());
        if waits.is_empty() {
            return None;
        }
        let rows: Vec<AnyElement> = waits
            .into_iter()
            .map(|waits| match waits {
                ToDecide::Asked(question) => {
                    let id = question.id;
                    let name = format!("decide:question:{id}");
                    let title = question.title.clone();
                    self.other_to_decide(name, &question.repository, title, false, open, look)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.go_to_question(id, window, cx);
                        }))
                }
                ToDecide::Written(project, decision) => {
                    let about = About::new(project, decision);
                    let chosen = about == open.about;
                    let name = format!("decide:{}", about.key);
                    let asked = replies::asked(decision);
                    self.other_to_decide(name, project, asked, chosen, open, look)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_decision(about.clone(), window, cx);
                        }))
                }
            })
            .map(IntoElement::into_any_element)
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .font_family(TITLE_FONT)
                        .text_size(TITLE_SIZE)
                        .child("To decide"),
                )
                .children(rows),
        )
    }

    fn other_to_decide(
        &self,
        name: String,
        repository: &str,
        title: String,
        chosen: bool,
        open: &Open,
        look: Look,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let project = open.within.is_none().then(|| {
            small_said(self.name_of_project_in(repository))
                .truncate()
                .text_color(colors.gold_text)
        });
        div()
            .id(ElementId::Name(name.clone().into()))
            .named(&self.drawn, || name)
            .relative()
            .px(px(15.))
            .py(px(if look.compact { 6. } else { 10. }))
            .rounded(px(7.))
            .border_1()
            .cursor_pointer()
            .map(|row| {
                if chosen {
                    row.border_color(colors.gold).bg(colors.wash)
                } else {
                    row.border_color(colors.line)
                        .hover(move |style| style.border_color(colors.gold))
                }
            })
            .children(project)
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(3)
                    .child(SharedString::from(title)),
            )
    }

    /// The decision itself.
    fn decision_article(
        &self,
        open: &Open,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let article = div()
            .named(&self.drawn, || "decision".to_owned())
            .relative()
            .px(px(if look.compact { 14. } else { 30. }))
            .py(px(if look.compact { 10. } else { 26. }))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(colors.wash_line)
            .bg(colors.raised);
        let Some((repository, decision)) = self.find_decision(&open.about) else {
            // It went while it was looked at.
            let words = "It no longer waits for you: it was answered where it is written.";
            return article.child(SharedString::from(words));
        };
        let mut from = self.name_of_project_in(&open.about.project);
        if !decision.topic_title.is_empty() {
            from = from.and_theirs(", ").and_theirs(&decision.topic_title);
        }
        let narrow = self.beside.room() < px(520.);
        let size = if narrow || look.compact {
            TITLE_SIZE
        } else {
            ASKED
        };
        let sections = sections(decision).into_iter().enumerate();
        let sections = sections.map(|(at, (title, words))| {
            let words = prose::inline(words);
            div()
                .mt(px(if look.compact { 8. } else { 16. }))
                .pt(px(if look.compact { 6. } else { 14. }))
                .border_t_1()
                .border_color(colors.line)
                .child(
                    div()
                        .font_family(TITLE_FONT)
                        .text_size(SECTION_TITLE_SIZE)
                        .text_color(colors.gold_text)
                        .child(title),
                )
                .child(div().pt(px(3.)).max_w(TEXT_WIDTH).child(prose::words(
                    ("decision-words", at),
                    &words,
                    self.prose_inks(look),
                )))
        });
        article
            .child(small_said(from).text_color(colors.gold_text))
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(size)
                    .line_height(relative(1.25))
                    .child(SharedString::from(replies::asked(decision))),
            )
            .children(sections)
            .child(self.decision_answer(open, repository, decision, look, window, cx))
    }

    /// What answers it, or what became of the answer.
    fn decision_answer(
        &self,
        open: &Open,
        repository: &str,
        decision: &Decision,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let project = &open.about.project;
        let answer = self.answer_to(project, decision);
        // Its agent is told which document it is: so is the user.
        let document = (!decision.document.is_empty()).then(|| {
            small_said(Voices::theirs(&decision.document))
                .named(&self.drawn, || "document-path".to_owned())
                .relative()
                .text_color(colors.dim)
        });
        let read = (!decision.document.is_empty()).then(|| {
            link("read-decision", "Read the document", look)
                .named(&self.drawn, || "read-decision".to_owned())
                .relative()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.read_its_document(window, cx);
                }))
        });
        let buttons = div().flex().flex_wrap().items_center().gap(px(12.));
        let part = div()
            .pt(px(if look.compact { 12. } else { 26. }))
            .flex()
            .flex_col()
            .gap(px(14.));
        let trouble = |what: &str| {
            open.trouble.as_ref().map(|why| {
                small(format!("{what}: {why}."))
                    .named(&self.drawn, || "answer-trouble".to_owned())
                    .relative()
                    .text_color(colors.failed)
            })
        };
        let out = answer.filter(|_| !self.is_still_to_decide(project, decision));
        if let Some(answer) = out {
            let to = answer.to.clone();
            let its_terminal = self.session(&to).map(|_| {
                link("show-who-has-it", "Show its terminal", look)
                    .named(&self.drawn, || "show-who-has-it".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select(to.clone(), window, cx);
                    }))
            });
            let is_held = matches!(answer.step, AnswerStep::Held(_));
            let take_back = is_held.then(|| {
                self.answer_button("take-back", "Take it back", false, look)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.take_back(window, cx);
                    }))
            });
            return part
                .child(
                    div()
                        .named(&self.drawn, || "answer-given".to_owned())
                        .relative()
                        .child(SharedString::from(self.answered_in_words(answer))),
                )
                .children(trouble("It was not taken back"))
                .child(
                    buttons
                        .children(take_back)
                        .children(its_terminal)
                        .children(read),
                );
        }
        let writes = open.words.as_ref();
        let words = self.decisions.words_for(project, decision, answer);
        let has_words = !words.trim().is_empty();
        let can_accept = replies::can_be_accepted(decision);
        let act = |name: &'static str, words: &'static str, main: bool, choice: DecisionChoice| {
            self.answer_button(name, words, main, look)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.decide(choice, window, cx);
                }))
        };
        let accept =
            can_accept.then(|| act("accept", "Accept", !has_words, DecisionChoice::Accept));
        let refuse = can_accept.then(|| act("refuse", "Refuse", false, DecisionChoice::Refuse));
        let in_words = match writes {
            None => Some(
                self.answer_button("answer-in-words", "Answer in words", !can_accept, look)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.write_words(window, cx);
                    })),
            ),
            Some(_) if has_words => Some(act(
                "send-words",
                "Send my words",
                true,
                DecisionChoice::Words,
            )),
            Some(_) => None,
        };
        // Nothing that would be sent is out of sight.
        let kept = (writes.is_none() && has_words).then(|| {
            small(format!("You wrote: \u{201c}{}\u{201d}", words.trim())).text_color(colors.dim)
        });
        let came_back = answer.and_then(|answer| match &answer.step {
            AnswerStep::Back(why) => Some(
                small(format!("Your last answer is not written down: {why}."))
                    .named(&self.drawn, || "came-back".to_owned())
                    .relative()
                    .max_w(TEXT_WIDTH)
                    .text_color(colors.gold_text),
            ),
            _ => None,
        });
        let written = writes.map(|(words, _)| {
            words.update(cx as &mut App, |words, _| words.fit(box_inks(look)));
            let is_focused = self.writes_an_answer(window, cx);
            let hint = can_accept
                .then(|| small("It goes along with Accept or Refuse too.").text_color(colors.dim));
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .named(&self.drawn, || "decision-in-words".to_owned())
                        .relative()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if is_focused {
                            colors.accent
                        } else {
                            colors.line
                        })
                        .bg(colors.background)
                        .child(words.clone()),
                )
                .children(hint)
        });
        let agent = self.agent_for(project, repository, decision);
        let way = way_in_words(agent, self.answers(repository));
        part.children(came_back)
            .children(written)
            .children(kept)
            .child(
                buttons
                    .children(accept)
                    .children(refuse)
                    .children(in_words)
                    .children(read),
            )
            .children(document)
            .children(trouble("Your answer was not given, and is kept"))
            .child(
                small(way)
                    .named(&self.drawn, || "who-gets-it".to_owned())
                    .relative()
                    .max_w(TEXT_WIDTH)
                    .text_color(colors.dim),
            )
    }

    /// A button of the answer: the main one is gold, as what waits.
    fn answer_button(
        &self,
        name: &'static str,
        words: &'static str,
        main: bool,
        look: Look,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let button = face(name, words, false, look)
            .named(&self.drawn, || name.to_owned())
            .relative()
            .cursor_pointer();
        if main {
            button
                .bg(colors.gold)
                .border_color(colors.gold)
                .text_color(colors.on_gold)
                .hover(move |style| style.bg(colors.gold.opacity(0.85)))
        } else {
            button.hover(move |style| style.border_color(colors.gold))
        }
    }

    fn answered_in_words(&self, answer: &DecisionAnswer) -> String {
        let said = match (answer.choice, answer.words.trim()) {
            (DecisionChoice::Accept, "") => "You accept.".to_owned(),
            (DecisionChoice::Refuse, "") => "You refuse.".to_owned(),
            (DecisionChoice::Accept, words) => {
                format!("You accept, and add: \u{201c}{words}\u{201d}")
            }
            (DecisionChoice::Refuse, words) => {
                format!("You refuse, and add: \u{201c}{words}\u{201d}")
            }
            (DecisionChoice::Words, words) => format!("You answered: \u{201c}{words}\u{201d}"),
        };
        let agent = self.session(&answer.to);
        let who = match agent {
            Some(tab) => format!("\u{201c}{}\u{201d}", status::label_without_sign(tab)),
            None => "Its agent".to_owned(),
        };
        let is_at_work = agent.is_some_and(|tab| !tab.is_at_rest());
        match &answer.step {
            AnswerStep::Held(_) if is_at_work => {
                format!("{said}\n{who} is at work: it is given your answer once it ends its turn.")
            }
            AnswerStep::Held(why) if why.is_empty() => {
                format!("{said}\n{who} is about to be given your answer.")
            }
            AnswerStep::Held(why) => {
                format!("{said}\n{who} is not given your answer yet: {why}.")
            }
            AnswerStep::Written | AnswerStep::Taken => {
                format!("{said}\n{who} has your answer, and is to write it down.")
            }
            AnswerStep::Back(_) => {
                format!("{said}\n{who} is done: what is written now is being read.")
            }
        }
    }

    /// The document, in the place of the decision.
    fn document_of_decision(&self, open: &Open, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let decision = self.decision(&open.about);
        let name = decision.map_or("", |decision| decision.document.as_str());
        let text = open.reading.as_ref().and_then(|it| it.text.as_ref());
        let blocks = text.and_then(|text| text.as_ref().ok());
        let text = match text {
            Some(Ok((blocks, state))) if !blocks.is_empty() => list(
                state.clone(),
                cx.processor(move |this, at: usize, _, _| {
                    let open = this.decisions.open.as_ref();
                    let text = open.and_then(|open| open.reading.as_ref()?.text.as_ref());
                    match text {
                        Some(Ok((blocks, _))) => this.block_of_document(blocks, at, look),
                        _ => div().into_any_element(),
                    }
                }),
            )
            .size_full()
            .into_any_element(),
            text => {
                let words = match text {
                    None => "Reading…".to_owned(),
                    Some(Err(reason)) => format!("It cannot be read: {reason}."),
                    Some(Ok(_)) => "There is nothing in it.".to_owned(),
                };
                div()
                    .p(px(20.))
                    .text_color(colors.dim)
                    .child(SharedString::from(words))
                    .into_any_element()
            }
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(colors.raised)
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(20.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .border_b_1()
                    .border_color(colors.line)
                    .child(
                        link("back-to-decision", "Back to the decision", look)
                            .named(&self.drawn, || "back-to-decision".to_owned())
                            .relative()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_decision(window, cx);
                            })),
                    )
                    .child(
                        small_said(Voices::theirs(name))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.dim),
                    ),
            )
            .child(
                div()
                    .when(blocks.is_some(), |text| {
                        text.named(&self.drawn, || "decision-document".to_owned())
                            .relative()
                    })
                    .flex_1()
                    .min_h_0()
                    .child(text),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_said_is_shown() {
        let titles = |decision: &Decision| -> Vec<&str> {
            sections(decision)
                .into_iter()
                .map(|(title, _)| title)
                .collect()
        };
        let mut decision = Decision {
            purpose: "The harbor at night.".to_owned(),
            ..Decision::default()
        };
        assert_eq!(titles(&decision), ["What the topic is for"]);
        decision.short = "Lights go out.".to_owned();
        assert_eq!(titles(&decision), ["In short"]);
        decision.recommended = "Accept.".to_owned();
        assert_eq!(titles(&decision), ["In short", "What is recommended"]);
        decision.changes = "It is dark.".to_owned();
        decision.refused = "They stay lit.".to_owned();
        assert_eq!(
            titles(&decision),
            [
                "What it changes for you",
                "What is recommended",
                "If you refuse"
            ]
        );
        assert!(titles(&Decision::default()).is_empty());
    }
}
