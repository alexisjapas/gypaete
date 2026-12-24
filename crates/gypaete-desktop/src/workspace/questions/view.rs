//! How what waits for the user is drawn: the list of all of it, and under
//! it the one that is chosen, with what answers it.

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, MouseButton, MouseDownEvent,
    Pixels, SharedString, Stateful, Window, div, list, prelude::*, px, relative,
};
use gypaete_client::{FollowUp, Question, QuestionChange, QuestionStep};

use super::super::Workspace;
use super::super::look::{
    Ground, Look, TERMINALS, Tip, button, chip, main_button, mark_color, small, small_said,
    tick_box, touched,
};
use super::{Item, Reading, Shown, ShownQuery, Way, Writing, age, box_inks, now_unix_ms};
use super::{drafts, step_in_words};
use crate::drawn::Named as _;
use crate::marks;
use crate::menu::Action;
use crate::prose;
use crate::status::{self, Mark};
use crate::theme::{TITLE_FONT, Words};
use crate::voices::Voices;

const HEADER_HEIGHT: Pixels = px(44.);
/// What the list has at most of the panel: what is chosen is under it.
const LIST_SHARE: f32 = 0.42;
/// What is read is not wider than this, however wide the panel is.
const TEXT_WIDTH: Pixels = px(820.);

/// Words that do something when they are clicked.
fn link(id: impl Into<ElementId>, words: &'static str, look: Look) -> Stateful<Div> {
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

/// A round box, of which one is ticked among several.
fn radio(ticked: bool, look: Look) -> Div {
    let colors = look.colors;
    div()
        .flex_shrink_0()
        .size(px(14.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(if ticked { colors.accent } else { colors.dim })
        .when(ticked, |radio| {
            radio
                .bg(colors.accent)
                .child(div().size(px(6.)).rounded_full().bg(colors.on_accent))
        })
}

impl Workspace {
    fn prose_inks(&self, look: Look) -> prose::Inks<'_> {
        prose::Inks {
            colors: look.colors,
            code: &self.font_family,
        }
    }

    /// The whole panel.
    pub(in crate::workspace) fn questions_page(
        &self,
        look: Look,
        _: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let page = div()
            .id("questions-page")
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .line_height(relative(1.35))
            .track_focus(&self.questions.focus_handle)
            .capture_key_down(cx.listener(Self::on_questions_key_first))
            .on_key_down(cx.listener(Self::on_questions_key))
            .child(self.questions_header(look, cx));
        if let Some(reading) = &self.questions.reading {
            return page
                .child(self.document(reading, look, cx))
                .into_any_element();
        }
        page.child(self.questions_list(look, cx))
            .children(self.chosen(look, cx))
            .into_any_element()
    }

    fn questions_header(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let everywhere = self.questions.everywhere;
        let loose = self.place.repository.is_empty();
        let here = match self.place.repository.as_str() {
            "" => TERMINALS,
            repository => repository,
        };
        let chip = |name: &'static str, words: String, ours: bool, chosen: bool| {
            chip(name, chosen, look)
                .named(&self.drawn, || name.to_owned())
                .relative()
                .min_w_0()
                .truncate()
                .child(
                    small(SharedString::from(words))
                        .truncate()
                        .when(!ours, Words::theirs),
                )
        };
        div()
            .flex_shrink_0()
            .h(HEADER_HEIGHT)
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(colors.raised)
            .border_b_1()
            .border_color(colors.line)
            .child(
                div()
                    .flex_shrink_0()
                    .pr(px(6.))
                    .font_family(TITLE_FONT)
                    .text_size(px(17.))
                    .child("Waiting for you"),
            )
            .child(
                chip("questions-here", here.to_owned(), loose, !everywhere).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.list_everywhere(false, window, cx),
                )),
            )
            .child(
                chip(
                    "questions-everywhere",
                    "All projects".to_owned(),
                    true,
                    everywhere,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.list_everywhere(true, window, cx);
                })),
            )
            .child(div().flex_1())
            .child(self.side_signs("Close the questions (Ctrl+Shift+Q)", look, cx))
    }

    // ---------------------------------------------------------------- List

    fn questions_list(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let now = now_unix_ms();
        let group = |words: SharedString| {
            div()
                .pt(px(8.))
                .pb(px(2.))
                .px(px(10.))
                .flex()
                .items_center()
                .child(
                    small(words)
                        .flex_1()
                        .min_w_0()
                        .text_color(colors.dim)
                        .ours(),
                )
        };
        let pending: Vec<AnyElement> = self
            .pending()
            .map(|question| self.question_row(question, look, cx))
            .collect();
        let points: Vec<AnyElement> = self
            .to_follow()
            .map(|point| self.point_row(point, now, look, cx))
            .collect();
        let over = self.over();
        let unfolded = self.questions.unfolded;
        let rows_over: Vec<AnyElement> = over
            .iter()
            .filter(|_| unfolded)
            .filter_map(|item| match item {
                Item::Question(id) => {
                    Some(self.question_row(self.questions.question(*id)?, look, cx))
                }
                Item::Point(id) => Some(self.point_row(self.questions.point(*id)?, now, look, cx)),
            })
            .collect();
        // About no project, there is nothing to follow.
        let can_add = !self.place.is_loose() && self.questions.adding.is_none();
        let add = can_add.then(|| {
            link("add-point", "Add a point", look)
                .named(&self.drawn, || "add-point".to_owned())
                .relative()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_adding(window, cx);
                }))
        });
        let nothing = pending.is_empty().then(|| {
            let words = match &self.questions.refused {
                Some(reason) => format!("The questions cannot be listed: {reason}."),
                None => "No agent asks you anything.".to_owned(),
            };
            small(words)
                .px(px(10.))
                .pb(px(4.))
                .child(div())
                .into_any_element()
        });
        let fold = (!over.is_empty()).then(|| {
            let words = if unfolded { "Hide" } else { "Show" };
            group(format!("Over · {}", over.len()).into()).child(
                link("show-over", words, look)
                    .named(&self.drawn, || "show-over".to_owned())
                    .relative()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.questions.unfolded = !this.questions.unfolded;
                        this.attend(window, cx);
                        cx.notify();
                    })),
            )
        });
        let is_alone = self.questions.chosen.is_none();
        div()
            .id("questions-list")
            .min_h_0()
            .when(!is_alone, |list| {
                list.flex_shrink_0().max_h(relative(LIST_SHARE))
            })
            .overflow_y_scroll()
            .px(px(10.))
            .pb(px(10.))
            .child(group("To answer".into()))
            .children(nothing)
            .children(pending)
            .child(group("To follow".into()).children(add))
            .children(self.questions.adding.as_ref().map(|adding| {
                div()
                    .px(px(10.))
                    .pb(px(4.))
                    .child(self.box_of(adding, "new-point", look, cx))
            }))
            .children(points)
            .children(fold)
            .children(rows_over)
    }

    /// A line of the list, with nothing on it yet but its ground.
    fn item_row(
        &self,
        item: Item,
        is_over: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let selected = self.questions.chosen == Some(item);
        let ground = Ground::of(selected, false, &colors);
        let (kind, id) = match item {
            Item::Question(id) => ("question", id),
            Item::Point(id) => ("point", id),
        };
        div()
            .id((kind, id))
            .named(&self.drawn, || format!("{kind}:{id}"))
            .relative()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(6.))
            .border_1()
            .border_color(ground.border)
            .when_some(ground.background, |row, color| row.bg(color))
            .text_color(if is_over && !selected {
                colors.dim
            } else {
                ground.text
            })
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(move |style| style.border_color(colors.accent.opacity(0.45)))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose_item(item, window, cx);
            }))
    }

    fn question_row(&self, question: &Question, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let id = question.id;
        let selected = self.questions.chosen == Some(Item::Question(id));
        let dim = if selected {
            colors.dim_on_accent
        } else {
            colors.dim
        };
        let place = self.name_of_origin(&question.repository, &question.worktree);
        let aside = match &question.step {
            QuestionStep::Held(_) | QuestionStep::Written => {
                Voices::ours("sent").then_theirs(place)
            }
            QuestionStep::Open if question.queries.len() > 1 => {
                Voices::ours(format!("{} questions", question.queries.len())).then_theirs(place)
            }
            _ => Voices::theirs(place),
        };
        let mark = match &question.step {
            QuestionStep::PutAway | QuestionStep::Unknown => None,
            QuestionStep::Open => Some(Mark::Waiting),
            _ => Some(Mark::Done),
        };
        let mark = match mark {
            Some(Mark::Waiting) if !question.document.is_empty() => marks::page(if selected {
                colors.on_accent
            } else {
                colors.gold
            })
            .into_any_element(),
            Some(mark) => {
                let color = match mark {
                    Mark::Done if selected => colors.on_accent,
                    mark => mark_color(mark, &colors, dim),
                };
                self.mark(mark, color, look).into_any_element()
            }
            None => div().size(marks::MARK).into_any_element(),
        };
        let actions = match &question.step {
            QuestionStep::PutAway => vec![Action::BringBack(id)],
            step if step.is_over() => Vec::new(),
            _ => vec![Action::PutAway(id)],
        };
        self.item_row(Item::Question(id), question.step.is_over(), look, cx)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, actions.clone(), window, cx);
                }),
            )
            .child(div().flex_shrink_0().child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(question.title.clone())),
            )
            .child(
                small_said(aside)
                    .max_w(relative(0.45))
                    .truncate()
                    .text_color(dim),
            )
            .into_any_element()
    }

    fn point_row(
        &self,
        point: &FollowUp,
        now: u64,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = point.id;
        let done = point.done_unix_ms.is_some();
        let selected = self.questions.chosen == Some(Item::Point(id));
        let dim = if selected {
            colors.dim_on_accent
        } else {
            colors.dim
        };
        let when = age(point.done_unix_ms.unwrap_or(point.created_unix_ms), now);
        let aside = if self.questions.everywhere {
            Voices::ours(when).then_theirs(&point.repository)
        } else {
            Voices::ours(when)
        };
        self.item_row(Item::Point(id), done, look, cx)
            .child(
                div()
                    .id("tick-point")
                    .named(&self.drawn, || format!("tick:{id}"))
                    .relative()
                    .flex_shrink_0()
                    .rounded(px(4.))
                    // Seen on the line that is chosen too.
                    .when(selected, |tick| tick.bg(colors.on_accent))
                    .hover(move |style| style.bg(touched(&colors)))
                    .tooltip(Tip::of(
                        if done {
                            "Follow it again"
                        } else {
                            "It is done"
                        }
                        .to_owned(),
                        look,
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        // The line under it is not what was clicked.
                        cx.stop_propagation();
                        this.tick(id, !done, window, cx);
                    }))
                    .child(tick_box(done, look)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(point.text.replace('\n', " "))),
            )
            .child(small_said(aside).flex_shrink_0().text_color(dim))
            .into_any_element()
    }

    // ------------------------------------------------------ What is chosen

    fn chosen(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, content, footer) = match self.questions.chosen? {
            Item::Question(id) => {
                let question = self.questions.question(id)?;
                let shown = self.questions.shown.as_ref()?;
                (
                    ("detail-of-question", id),
                    self.question_detail(question, shown, look, cx),
                    self.question_footer(question, look, cx),
                )
            }
            Item::Point(id) => {
                let point = self.questions.point(id)?;
                (
                    ("detail-of-point", id),
                    self.point_detail(point, look, cx),
                    self.point_footer(point, look, cx),
                )
            }
        };
        let colors = look.colors;
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(colors.raised)
                .border_t_1()
                .border_color(colors.line)
                .child(
                    div()
                        .named(&self.drawn, || "detail".to_owned())
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id(id)
                                .size_full()
                                .overflow_y_scroll()
                                .px(px(20.))
                                .py(px(14.))
                                .child(content.max_w(TEXT_WIDTH)),
                        ),
                )
                .child(
                    footer
                        .flex_shrink_0()
                        .px(px(20.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(colors.line),
                )
                .into_any_element(),
        )
    }

    /// Who something comes from, and when, with what leads to its terminal.
    fn origin(
        &self,
        place: String,
        agent: &str,
        session: Option<&gypaete_client::SessionId>,
        when: u64,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let when = age(when, now_unix_ms());
        let words = if place.is_empty() {
            Voices::ours(when)
        } else {
            Voices::theirs(place).and_ours(" · ").and_ours(when)
        };
        let to_it = session
            .filter(|session| self.session(session).is_some())
            .cloned()
            .map(|session| {
                link("show-its-terminal", "Show its terminal", look)
                    .named(&self.drawn, || "show-its-terminal".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select(session.clone(), window, cx);
                    }))
            });
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(
                colors
                    .agent(agent)
                    .map(|agent| div().flex_shrink_0().w(px(4.)).h(px(14.)).bg(agent.edge[1])),
            )
            .child(
                small_said(words)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.dim),
            )
            .children(to_it)
    }

    fn question_detail(
        &self,
        question: &Question,
        shown: &Shown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let id = question.id;
        let inks = self.prose_inks(look);
        let place = self.name_of_origin(&question.repository, &question.worktree);
        let context = shown.context.iter().enumerate();
        let context = context.map(|(index, block)| prose::block(index, block, inks));
        let document = (!question.document.is_empty()).then(|| {
            div()
                .id("read-document")
                .named(&self.drawn, || "read-document".to_owned())
                .relative()
                .mt(px(12.))
                .px(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.background)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.accent))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.read_document(id, window, cx);
                }))
                .child(marks::page(colors.dim))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(question.document.clone())),
                )
                .child(
                    small("Read it")
                        .flex_shrink_0()
                        .text_color(colors.dim)
                        .ours(),
                )
        });
        let answers = self.answers_of(question);
        let queries: Vec<Div> = shown
            .queries
            .iter()
            .enumerate()
            .map(|(index, query)| {
                let answer = answers.get(index).cloned().unwrap_or_default();
                self.query(
                    question,
                    index,
                    query,
                    &answer,
                    shown.notes.get(index),
                    look,
                    cx,
                )
            })
            .collect();
        let in_terminal = match &question.step {
            QuestionStep::InTerminal(answer) => Some(answer.clone()),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .child(self.origin(
                place,
                &question.agent,
                question.session.as_ref(),
                question.asked_unix_ms,
                look,
                cx,
            ))
            .child(
                div()
                    .pt(px(2.))
                    .pb(px(8.))
                    .font_family(TITLE_FONT)
                    .text_size(px(21.))
                    .line_height(relative(1.25))
                    .child(SharedString::from(question.title.clone())),
            )
            .child(div().id("context").children(context))
            .children(document)
            .children(in_terminal.map(|answer| {
                div()
                    .mt(px(14.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.line)
                    .child(small("Your answer").text_color(colors.dim).ours())
                    .child(SharedString::from(answer))
            }))
            .children(queries)
    }

    /// One question, its choices, and the box for other words.
    #[expect(clippy::too_many_arguments, reason = "all of it is what is drawn")]
    fn query(
        &self,
        question: &Question,
        index: usize,
        query: &ShownQuery,
        answer: &gypaete_client::QueryAnswer,
        note: Option<&Writing>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let (id, is_open) = (question.id, question.is_open());
        let inks = self.prose_inks(look);
        let recommended = question
            .queries
            .get(index)
            .and_then(|query| query.recommended);
        let why = query.why.iter().enumerate();
        let why = why.map(|(at, block)| prose::block(at, block, inks));
        let choices = query.choices.iter().enumerate().map(|(choice, words)| {
            let ticked = answer.choice == Some(choice);
            div()
                .id(("choice", choice))
                .named(&self.drawn, || format!("choice:{index}:{choice}"))
                .relative()
                .px(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(if ticked { colors.accent } else { colors.line })
                .when(ticked, |row| {
                    row.bg(colors.accent.opacity(0.08))
                        .font_weight(FontWeight::BOLD)
                })
                .when(!is_open && !ticked, |row| row.text_color(colors.dim))
                .when(is_open, |row| {
                    row.cursor_pointer()
                        .hover(move |style| style.border_color(colors.accent))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.pick(id, index, choice, cx);
                        }))
                })
                .child(radio(ticked, look))
                .child(div().flex_1().min_w_0().child(prose::words(
                    ("choice-words", choice),
                    words,
                    inks,
                )))
                .when(recommended == Some(choice), |row| {
                    row.child(
                        small("recommended")
                            .ours()
                            .flex_shrink_0()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(colors.gold_text),
                    )
                })
        });
        let choices: Vec<_> = choices.collect();
        let noted = answer.note.trim();
        let written = match note {
            Some(note) => {
                let name = format!("note:{index}");
                Some(self.box_of(note, &name, look, cx).into_any_element())
            }
            None if noted.is_empty() => None,
            None => Some(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.accent)
                    .child(SharedString::from(noted.to_owned()))
                    .into_any_element(),
            ),
        };
        div()
            .pt(px(18.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!query.text.text.is_empty(), |detail| {
                detail.child(div().font_weight(FontWeight::BOLD).child(prose::words(
                    ("query", index),
                    &query.text,
                    inks,
                )))
            })
            .when(!query.why.is_empty(), |detail| {
                detail.child(div().id(("why", index)).children(why))
            })
            .child(
                div()
                    .id(("choices", index))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(choices)
                    .children(written),
            )
    }

    /// A box to write in. `name` is what the tests call it.
    fn box_of(&self, writing: &Writing, name: &str, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        writing.text.update(cx, |text, _| text.fit(box_inks(look)));
        div()
            .named(&self.drawn, || name.to_owned())
            .relative()
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.line)
            .bg(colors.background)
            .child(writing.text.clone())
    }

    /// What is said under what is chosen, before its buttons.
    fn footer_words(words: impl Into<Voices>, look: Look) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .child(
                small_said(words.into())
                    .flex_1()
                    .min_w(px(110.))
                    .text_color(look.colors.dim),
            )
    }

    /// What can be done with a question, as far as it is.
    fn question_footer(&self, question: &Question, look: Look, cx: &mut Context<Self>) -> Div {
        let id = question.id;
        let is_busy = self.questions.sending.contains(&Item::Question(id));
        let act = |name: &'static str, words: &'static str, main: bool| {
            button(name, words, main, look)
                .named(&self.drawn, || name.to_owned())
                .relative()
        };
        let change = |name: &'static str, words: &'static str, change: QuestionChange| {
            act(name, words, false).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.change_question(id, change, window, cx)
                },
            ))
        };
        let copy = |main: bool, can: bool| {
            main_or_not("copy-answer", "Copy the answer", main, can, look)
                .named(&self.drawn, || "copy-answer".to_owned())
                .relative()
                .when(can, |button| {
                    button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.copy_answer(id, window, cx);
                    }))
                })
        };
        // Whom else it can be given to: they are chosen in a menu.
        let others: Vec<Action> = self
            .others(question)
            .into_iter()
            .map(|session| Action::GiveAnswer {
                question: id,
                session: session.id.clone(),
                label: format!(
                    "{} · {}",
                    self.name_of_origin(&session.repository, &session.worktree),
                    status::label_without_sign(session)
                ),
            })
            .collect();
        let give = |can: bool| {
            let others = others.clone();
            (!others.is_empty()).then(|| {
                main_or_not("give-answer", "Choose an agent", true, can, look)
                    .named(&self.drawn, || "give-answer".to_owned())
                    .relative()
                    .when(can, |button| {
                        button.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.open_menu(event.position(), others.clone(), window, cx);
                        }))
                    })
            })
        };
        let way = self.way_to(question);
        match &question.step {
            QuestionStep::Open => {
                let (answered, asked) = (
                    drafts::answered(&self.answers_of(question)),
                    question.queries.len(),
                );
                let can = answered == asked && !is_busy;
                let progress = match asked {
                    1 => String::new(),
                    _ => format!("{answered} of {asked} answered, sent together"),
                };
                let progress = Voices::ours(progress);
                match way {
                    Way::Agent(agent) => {
                        let to = agent.id.clone();
                        let words = if asked == 1 {
                            "Send the answer".to_owned()
                        } else {
                            format!("Send {asked} answers")
                        };
                        let words = SharedString::from(words);
                        Self::footer_words(progress, look).child(
                            main_or_not("send-answer", words, true, can, look)
                                .named(&self.drawn, || "send-answer".to_owned())
                                .relative()
                                .when(can, |button| {
                                    button
                                        .tooltip(Tip::ours("Ctrl+Enter".to_owned(), look))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                let to = Some(to.clone());
                                                this.send_answer(id, to, window, cx);
                                            },
                                        ))
                                }),
                        )
                    }
                    Way::Unable => {
                        let words = "Its agent cannot be written to: give it the answer yourself.";
                        Self::footer_words(words, look).child(copy(true, can))
                    }
                    Way::Gone => {
                        let is_main = others.is_empty();
                        let words = if is_main {
                            "Its session is closed."
                        } else {
                            "Its session is closed: another agent can have the answer."
                        };
                        Self::footer_words(words, look)
                            .child(copy(is_main, can))
                            .children(give(can))
                    }
                }
            }
            step @ (QuestionStep::Held(_) | QuestionStep::Written) => {
                let is_held = matches!(step, QuestionStep::Held(_));
                let footer = Self::footer_words(step_in_words(step), look);
                let footer = if is_held {
                    footer.child(change("take-back", "Take back", QuestionChange::TakeBack))
                } else {
                    footer
                };
                match way {
                    Way::Agent(agent) if agent.stopped => {
                        let session = agent.id.clone();
                        footer.child(act("start-its-agent", "Start its agent", true).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.select(session.clone(), window, cx);
                                this.start_shown(window, cx);
                            }),
                        ))
                    }
                    Way::Agent(agent) if !is_held => {
                        let to = agent.id.clone();
                        footer.child(act("give-again", "Give it again", false).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.send_answer(id, Some(to.clone()), window, cx);
                            }),
                        ))
                    }
                    Way::Agent(_) => footer,
                    Way::Unable | Way::Gone => {
                        footer.child(copy(false, !is_busy)).children(give(!is_busy))
                    }
                }
            }
            step => {
                let footer = Self::footer_words(step_in_words(step), look);
                if *step == QuestionStep::PutAway {
                    footer.child(change(
                        "bring-back",
                        "Bring it back",
                        QuestionChange::BringBack,
                    ))
                } else {
                    footer
                }
            }
        }
    }

    fn point_detail(&self, point: &FollowUp, look: Look, cx: &mut Context<Self>) -> Div {
        let place = match &point.session {
            Some(_) => self.name_of_origin(&point.repository, &point.worktree),
            None if self.questions.everywhere => point.repository.clone(),
            None => String::new(),
        };
        let inks = self.prose_inks(look);
        let blocks = prose::parse(&point.text);
        let blocks = blocks.iter().enumerate();
        let blocks: Vec<AnyElement> = blocks
            .map(|(index, block)| prose::block(index, block, inks))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.origin(
                place,
                "",
                point.session.as_ref(),
                point.created_unix_ms,
                look,
                cx,
            ))
            .child(div().id("point").children(blocks))
    }

    fn point_footer(&self, point: &FollowUp, look: Look, cx: &mut Context<Self>) -> Div {
        let (id, done) = (point.id, point.done_unix_ms.is_some());
        let words = if done { "Done." } else { "" };
        Self::footer_words(words, look).child(
            button(
                "point-done",
                if done { "Follow it again" } else { "Done" },
                !done,
                look,
            )
            .named(&self.drawn, || "point-done".to_owned())
            .relative()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.tick(id, !done, window, cx);
            })),
        )
    }

    // ------------------------------------------------------------ Document

    /// The document of a question, in the place of the list.
    fn document(&self, reading: &Reading, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let said = |words: String| {
            div()
                .p(px(20.))
                .text_color(colors.dim)
                .child(SharedString::from(words))
                .into_any_element()
        };
        let text = match &reading.text {
            None => said("Reading…".to_owned()),
            Some(Err(reason)) => said(format!("It cannot be read: {reason}.")),
            Some(Ok((blocks, _))) if blocks.is_empty() => {
                said("There is nothing in it.".to_owned())
            }
            Some(Ok((_, state))) => list(
                state.clone(),
                cx.processor(move |this, at: usize, _, _| this.document_block(at, look)),
            )
            .size_full()
            .into_any_element(),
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
                    .py(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(colors.line)
                    .child(
                        link("back-to-question", "Back to the question", look)
                            .named(&self.drawn, || "back-to-question".to_owned())
                            .relative()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.questions.reading = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        small(reading.name.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.dim),
                    ),
            )
            .child(div().flex_1().min_h_0().child(text))
    }

    fn document_block(&self, at: usize, look: Look) -> AnyElement {
        let reading = self.questions.reading.as_ref();
        let Some(Ok((blocks, _))) = reading.and_then(|reading| reading.text.as_ref()) else {
            return div().into_any_element();
        };
        let Some(block) = blocks.get(at) else {
            return div().into_any_element();
        };
        div()
            .w_full()
            .px(px(20.))
            .when(at == 0, |row| row.pt(px(14.)))
            .when(at + 1 == blocks.len(), |row| row.pb(px(24.)))
            .child(
                div()
                    .max_w(TEXT_WIDTH)
                    .child(prose::block(at, block, self.prose_inks(look))),
            )
            .into_any_element()
    }
}

/// A button that stands back until it can be clicked, whether it is the main
/// one or not.
fn main_or_not(
    id: &'static str,
    words: impl Into<SharedString>,
    main: bool,
    can: bool,
    look: Look,
) -> Stateful<Div> {
    if main {
        main_button(id, words, can, false, look)
    } else if can {
        button(id, words, false, look)
    } else {
        button(id, words, false, look).opacity(0.5).cursor_default()
    }
}
