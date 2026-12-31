//! How what waits for the user is drawn: the question of an agent, beside
//! its terminal, and the list of all that waits, under the pill at the top
//! of the list (ADR 0046).

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, ElementId, FontWeight, MouseButton,
    MouseDownEvent, Pixels, SharedString, Stateful, Window, anchored, canvas, deferred, div, list,
    point, prelude::*, px, relative,
};
use gypaete_client::{
    Decision, FollowUp, Question, QuestionChange, QuestionStep, SessionInfo, Sheet,
};

use super::super::Workspace;
use super::super::decisions::{ToDecide, from_in_words};
use super::super::look::{
    Look, Tip, button, main_button, mark_color, small, small_said, tick_box, touched,
};
use super::{Item, Reading, Shown, ShownQuery, Way, Writing, age, box_inks, now_unix_ms};
use super::{drafts, step_in_words};
use crate::drawn::Named as _;
use crate::marks;
use crate::menu::Action;
use crate::prose;
use crate::replies::{self, About};
use crate::status::{self, Mark};
use crate::theme::{TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::zoom;

pub(in crate::workspace) const HEADER_HEIGHT: Pixels = px(44.);

/// Where something comes from, as git has it, then what Gypaete says of it.
fn aside_in_voices(place: String, ours: impl IntoIterator<Item = String>) -> Voices {
    ours.into_iter()
        .fold(Voices::theirs(place), |said, part| match said.is_empty() {
            true => Voices::ours(part),
            false => said.and_ours(" · ").and_ours(part),
        })
}
/// What is read is not wider than this, however wide the panel is.
pub(in crate::workspace) const TEXT_WIDTH: Pixels = px(820.);
/// How wide the list of all that waits is, and how far from the pill.
const OVERVIEW_WIDTH: Pixels = px(400.);
const UNDER_THE_PILL: Pixels = px(6.);
/// What it has of the height of the window at most.
const OVERVIEW_SHARE: f32 = 0.7;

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

/// Lays over an element, of its size, what takes note of where it is drawn.
fn measured<E: ParentElement>(
    element: E,
    at: &std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
) -> E {
    let at = at.clone();
    element.child(
        canvas(move |bounds, _, _| at.set(Some(bounds)), |_, (), _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
    )
}

impl Workspace {
    pub(in crate::workspace) fn prose_inks(&self, look: Look) -> prose::Inks<'_> {
        prose::Inks {
            colors: look.colors,
            code: &self.font_family,
            selectable: None,
        }
    }

    // ---------------------------------------------------------------- Pill

    /// Whether there is a pill at the top of the list: something waits for
    /// the user, or there are points they follow.
    pub(in crate::workspace) fn has_pill(&self) -> bool {
        self.pill_in_words().is_some()
    }

    /// What the pill says, and whether something waits for the user: then it
    /// is gold.
    pub(crate) fn pill_in_words(&self) -> Option<(String, bool)> {
        self.client.as_ref()?;
        let decisions = self.to_decide(None).len();
        if decisions > 0 {
            return Some((format!("{decisions} to decide"), true));
        }
        let stopped = self.blocked().count();
        if stopped > 0 {
            return Some((format!("{stopped} stopped"), true));
        }
        let followed = self.to_follow().count();
        (followed > 0).then(|| (format!("{followed} to follow"), false))
    }

    /// How many decisions wait for the user, in gold, or else how many agents
    /// cannot go on; without either, how many points they follow, without
    /// gold. A click unfolds all of it.
    pub(in crate::workspace) fn pill(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (words, waits) = self.pill_in_words()?;
        let colors = look.colors;
        let pill = small(words)
            .ours()
            .id("waiting")
            .named(&self.drawn, || "waiting".to_owned())
            .relative()
            .flex_shrink_0()
            .px(px(10.))
            .py(px(3.))
            .rounded_full()
            .font_weight(FontWeight::BOLD)
            .cursor_pointer()
            .tooltip(Tip::of(
                "All that waits for you (Ctrl+Shift+Q)".to_owned(),
                look,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_overview(window, cx);
            }));
        let pill = if waits {
            pill.bg(colors.gold)
                .text_color(colors.on_gold)
                .hover(move |style| style.bg(colors.gold.opacity(0.85)))
        } else {
            pill.border_1()
                .border_color(colors.wash_line)
                .text_color(colors.gold_text)
                .hover(move |style| style.bg(touched(&colors)))
        };
        Some(measured(pill, &self.questions.pill))
    }

    // ------------------------------------------------------------ Overview

    /// The list of all that waits, under the pill, while it is unfolded.
    pub(in crate::workspace) fn overview_box(
        &self,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.questions.overview || self.client.is_none() {
            return None;
        }
        let colors = look.colors;
        let pill = self.questions.pill.get();
        let at = pill.map_or(point(px(8.), HEADER_HEIGHT), |pill| {
            point(pill.left(), pill.bottom() + UNDER_THE_PILL)
        });
        let height = window.viewport_size().height * OVERVIEW_SHARE;
        let content = div()
            .id("overview")
            .named(&self.drawn, || "overview".to_owned())
            .occlude()
            .w(OVERVIEW_WIDTH)
            .max_h(height)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(6.))
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .rounded(px(10.))
            .shadow_lg()
            .line_height(relative(1.3))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                // The pill folds it by itself.
                let on_pill = this.questions.pill.get();
                if on_pill.is_some_and(|pill| pill.contains(&event.position)) {
                    return;
                }
                this.fold_overview(window, cx);
            }))
            .children(self.overview_rows(look, cx));
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(content),
            )
            .into_any_element(),
        )
    }

    fn overview_rows(&self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = look.colors;
        let now = now_unix_ms();
        let group = |words: SharedString| {
            div()
                .pt(px(8.))
                .pb(px(2.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    small(words)
                        .flex_1()
                        .min_w_0()
                        .text_color(colors.dim)
                        .ours(),
                )
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        let blocked: Vec<AnyElement> = self
            .blocked()
            .map(|session| self.blocked_row(session, look, cx))
            .collect();
        let decisions: Vec<AnyElement> = self
            .to_decide(None)
            .into_iter()
            .map(|waits| match waits {
                ToDecide::Asked(question) => self.question_row(question, look, cx),
                ToDecide::Written(project, decision) => {
                    self.written_row(project, decision, look, cx)
                }
            })
            .collect();
        // Those that are answered, and that their agent does not have yet.
        let sent: Vec<AnyElement> = self
            .pending()
            .filter(|question| !question.is_open())
            .map(|question| self.question_row(question, look, cx))
            .collect();
        if let Some(reason) = &self.questions.refused {
            let words = format!("The questions cannot be listed: {reason}.");
            rows.push(
                small(words)
                    .px(px(10.))
                    .py(px(6.))
                    .text_color(colors.dim)
                    .into_any_element(),
            );
        } else if decisions.is_empty() && blocked.is_empty() && sent.is_empty() {
            rows.push(
                small("Nothing waits for you.")
                    .px(px(10.))
                    .py(px(6.))
                    .text_color(colors.dim)
                    .into_any_element(),
            );
        }
        for (title, theirs) in [
            ("To decide", decisions),
            ("Stopped", blocked),
            ("Answered, not taken yet", sent),
        ] {
            if !theirs.is_empty() {
                let count = theirs.len();
                rows.push(group(format!("{title} · {count}").into()).into_any_element());
                rows.extend(theirs);
            }
        }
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
        let points: Vec<AnyElement> = self
            .to_follow()
            .map(|point| self.point_row(point, now, look, cx))
            .collect();
        let followed = match points.len() {
            0 => "To follow".to_owned(),
            count => format!("To follow · {count}"),
        };
        rows.push(group(followed.into()).children(add).into_any_element());
        if let Some(adding) = &self.questions.adding {
            rows.push(
                div()
                    .px(px(10.))
                    .pb(px(4.))
                    .child(self.box_of(adding, "new-point", look, cx))
                    .into_any_element(),
            );
        }
        rows.extend(points);
        let over = self.over();
        if !over.is_empty() {
            let unfolded = self.questions.unfolded;
            let words = if unfolded { "Hide" } else { "Show" };
            rows.push(
                group(format!("Answered and put away · {}", over.len()).into())
                    .mt(px(4.))
                    .border_t_1()
                    .border_color(colors.line)
                    .child(
                        link("show-over", words, look)
                            .named(&self.drawn, || "show-over".to_owned())
                            .relative()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.questions.unfolded = !this.questions.unfolded;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            if unfolded {
                rows.extend(over.iter().filter_map(|item| match item {
                    Item::Question(id) => {
                        Some(self.question_row(self.questions.question(*id)?, look, cx))
                    }
                    Item::Point(id) => {
                        Some(self.point_row(self.questions.point(*id)?, now, look, cx))
                    }
                }));
            }
        }
        // What agents whose session is closed wrote for the user to read.
        let mut left: Vec<&Sheet> = self.sheets_left().collect();
        if !left.is_empty() {
            left.reverse();
            let unfolded = self.sheets.unfolded;
            let words = if unfolded { "Hide" } else { "Show" };
            rows.push(
                group(format!("Sheets · {}", left.len()).into())
                    .mt(px(4.))
                    .border_t_1()
                    .border_color(colors.line)
                    .child(
                        link("show-sheets", words, look)
                            .named(&self.drawn, || "show-sheets".to_owned())
                            .relative()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.sheets.unfolded = !this.sheets.unfolded;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            if unfolded {
                rows.extend(
                    left.into_iter()
                        .map(|sheet| self.sheet_row(sheet, now, look, cx)),
                );
            }
        }
        rows
    }

    /// A sheet whose session is closed: the line opens it beside what is
    /// shown.
    fn sheet_row(&self, sheet: &Sheet, now: u64, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let id = sheet.id;
        let place = self.name_of_origin(&sheet.repository, &sheet.worktree, true);
        self.item_row(("sheet-row", id).into(), format!("sheet:{id}"), true, look)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.go_to_sheet(id, window, cx);
            }))
            .child(div().flex_shrink_0().child(marks::page(colors.dim)))
            .child(Self::item_words(
                Voices::theirs(sheet.title.as_str()),
                aside_in_voices(place, [age(sheet.told_unix_ms, now)]),
                false,
                look,
            ))
            .into_any_element()
    }

    /// A line of the list, with nothing on it yet but its ground: what it
    /// is about, under what it is.
    fn item_row(&self, id: ElementId, name: String, is_over: bool, look: Look) -> Stateful<Div> {
        let colors = look.colors;
        div()
            .id(id)
            .named(&self.drawn, || name)
            .relative()
            .px(px(10.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(is_over, |row| row.text_color(colors.dim))
            .cursor_pointer()
            .hover(move |style| style.border_color(colors.accent.opacity(0.45)))
    }

    /// Two lines: what it is, and where it comes from.
    fn item_words(title: Voices, aside: Voices, gold: bool, look: Look) -> Div {
        let colors = look.colors;
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .when(gold, |title| title.font_weight(FontWeight::BOLD))
                    .child(title),
            )
            .child(small_said(aside).truncate().text_color(if gold {
                colors.gold_text
            } else {
                colors.dim
            }))
    }

    /// An agent that cannot go on: the line leads to its terminal.
    pub(in crate::workspace) fn blocked_row(
        &self,
        session: &SessionInfo,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = session.id.clone();
        let place = self.name_of_origin(&session.repository, &session.worktree, true);
        let words = status::label_without_sign(session);
        let detail = Voices::ours("waiting").then_theirs(&session.status_detail);
        self.item_row(
            ElementId::Name(format!("blocked:{id}").into()),
            format!("blocked:{id}"),
            false,
            look,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.go_to_session(id.clone(), window, cx);
        }))
        .child(div().flex_shrink_0().child(self.mark(
            Mark::Waiting,
            mark_color(Mark::Waiting, &colors, colors.dim),
            look,
        )))
        .child(Self::item_words(
            detail,
            Voices::theirs(place).then_theirs(words),
            true,
            look,
        ))
        .into_any_element()
    }

    pub(in crate::workspace) fn question_row(
        &self,
        question: &Question,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = question.id;
        let place = self.name_of_origin(&question.repository, &question.worktree, true);
        let gone = question
            .session
            .as_ref()
            .is_none_or(|session| self.session(session).is_none());
        let mut aside = Vec::new();
        match &question.step {
            QuestionStep::Held(_) | QuestionStep::Written => aside.push("sent".to_owned()),
            QuestionStep::Replaced(by) => aside.push(format!("replaced by {by}")),
            QuestionStep::Withdrawn(_) => aside.push("taken back".to_owned()),
            QuestionStep::Open if question.queries.len() > 1 => {
                aside.push(format!("{} questions", question.queries.len()));
            }
            _ => {}
        }
        if gone && question.is_open() {
            aside.push("its session is closed".to_owned());
        }
        aside.push(age(question.asked_unix_ms, now_unix_ms()));
        let mark = match &question.step {
            QuestionStep::PutAway
            | QuestionStep::Unknown
            | QuestionStep::Withdrawn(_)
            | QuestionStep::Replaced(_) => None,
            QuestionStep::Open => Some(Mark::Waiting),
            _ => Some(Mark::Done),
        };
        let mark = match mark {
            Some(Mark::Waiting) if !question.document.is_empty() => {
                marks::page(colors.gold).into_any_element()
            }
            Some(mark) => {
                let color = mark_color(mark, &colors, colors.dim);
                self.mark(mark, color, look).into_any_element()
            }
            None => div().size(marks::MARK).into_any_element(),
        };
        let actions = match &question.step {
            QuestionStep::PutAway => vec![Action::BringBack(id)],
            step if step.is_over() => Vec::new(),
            _ => vec![Action::PutAway(id)],
        };
        let is_over = question.step.is_over();
        self.item_row(
            ("question", id).into(),
            format!("question:{id}"),
            is_over,
            look,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.go_to_question(id, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_menu(event.position, actions.clone(), window, cx);
            }),
        )
        .child(div().flex_shrink_0().child(mark))
        .child(Self::item_words(
            Voices::theirs(question.title.as_str()),
            aside_in_voices(place, aside),
            question.is_open(),
            look,
        ))
        .into_any_element()
    }

    /// A decision that is written in the files of a project: the line opens
    /// it.
    fn written_row(
        &self,
        project: &str,
        decision: &Decision,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let about = About::new(project, decision);
        let name = format!("written:{}", about.key);
        self.item_row(ElementId::Name(name.clone().into()), name, false, look)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_decision(about.clone(), window, cx);
            }))
            .child(div().flex_shrink_0().child(marks::page(look.colors.gold)))
            .child(Self::item_words(
                Voices::theirs(replies::asked(decision)),
                aside_in_voices(project.to_owned(), [from_in_words(decision).to_owned()]),
                true,
                look,
            ))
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
        let when = age(point.done_unix_ms.unwrap_or(point.created_unix_ms), now);
        let place = match &point.session {
            Some(_) => self.name_of_origin(&point.repository, &point.worktree, true),
            None => point.repository.clone(),
        };
        let aside = aside_in_voices(place, [when]);
        let tip = if done {
            "Follow it again"
        } else {
            "It is done"
        };
        self.item_row(("point", id).into(), format!("point:{id}"), done, look)
            .cursor_default()
            .child(
                div()
                    .id("tick-point")
                    .named(&self.drawn, || format!("tick:{id}"))
                    .relative()
                    .flex_shrink_0()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |style| style.bg(touched(&colors)))
                    .tooltip(Tip::of(tip.to_owned(), look))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.tick(id, !done, window, cx);
                    }))
                    .child(tick_box(done, look)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(SharedString::from(point.text.clone()))
                    .child(small_said(aside).truncate().text_color(colors.dim)),
            )
            .into_any_element()
    }

    // ---------------------------------------------------------------- Panel

    /// The panel: the question that is shown, and what answers it.
    pub(in crate::workspace) fn questions_page(
        &self,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        if let Some(reading) = &self.questions.reading
            && let Some(Ok((_, list))) = &reading.text
        {
            reading.zoom.again_if_zoomed(list, window);
        }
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
        page.children(self.chosen(look, cx)).into_any_element()
    }

    /// Who asks, which of its questions this is, and what closes it.
    fn questions_header(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let question = self
            .questions
            .panel
            .and_then(|id| self.questions.question(id));
        let words = question.map_or_else(String::new, |question| {
            let name = self.name_of_origin(&question.repository, &question.worktree, false);
            let asks = if question.is_open() { "asks" } else { "asked" };
            format!("{name} {asks}")
        });
        let mark = question.map(|question| {
            let color = if question.is_open() {
                colors.gold
            } else {
                colors.dim
            };
            div()
                .flex_shrink_0()
                .child(self.mark(Mark::Waiting, color, look))
        });
        // Of the questions of the same agent, which one.
        let of = question
            .and_then(|question| question.session.as_ref())
            .map(|session| {
                let ids: Vec<u64> = self.to_show_of(session).map(|known| known.id).collect();
                let at = ids.iter().position(|id| Some(*id) == self.questions.panel);
                (at, ids.len())
            });
        let steps = match of {
            Some((Some(at), count)) => self.one_of(
                ["previous-question", "next-question"],
                at,
                count,
                Self::step_question,
                look,
                cx,
            ),
            _ => None,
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
            .children(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(zoom::read(px(17.)))
                    .child(SharedString::from(words)),
            )
            .children(steps)
            .child(self.side_signs("Close the question (Ctrl+Shift+Q)", look, cx))
    }

    /// "2 of 3", between what leads to the one before and to the one after:
    /// nothing when there is only one.
    pub(in crate::workspace) fn one_of(
        &self,
        names: [&'static str; 2],
        at: usize,
        count: usize,
        step: fn(&mut Self, isize, &mut Window, &mut Context<Self>),
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if count < 2 {
            return None;
        }
        let colors = look.colors;
        let button = |name: &'static str, words: &'static str, by: isize, can: bool| {
            small(words)
                .id(name)
                .named(&self.drawn, || name.to_owned())
                .relative()
                .px(px(6.))
                .rounded(px(4.))
                .text_color(if can { colors.text } else { colors.line })
                .when(can, |button| {
                    button
                        .cursor_pointer()
                        .hover(move |style| style.bg(touched(&colors)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            step(this, by, window, cx);
                        }))
                })
        };
        let previous = button(names[0], "‹", -1, at > 0);
        let next = button(names[1], "›", 1, at + 1 < count);
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(previous)
                .child(
                    small(format!("{} of {count}", at + 1))
                        .ours()
                        .text_color(colors.dim),
                )
                .child(next),
        )
    }

    // ------------------------------------------------------ What is chosen

    fn chosen(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.questions.panel?;
        let question = self.questions.question(id)?;
        let shown = self.questions.shown.as_ref()?;
        let content = self.question_detail(question, shown, look, cx);
        let footer = self.question_footer(question, look, cx);
        let colors = look.colors;
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(colors.raised)
                .child(
                    div()
                        .named(&self.drawn, || "detail".to_owned())
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id(("detail-of-question", id))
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

    /// Who something comes from, and when, with what leads to its terminal
    /// when it is not beside it.
    /// The line under the tabs that says which question its agent took back
    /// while the user was answering it, and why (ADR 0054). What they wrote
    /// stays with it, and is read there.
    pub(in crate::workspace) fn question_gone(
        &self,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.in_page() {
            return None;
        }
        let question = self.questions.question(self.questions.gone?)?;
        if question.session.as_ref() != self.selected() {
            return None;
        }
        let QuestionStep::Withdrawn(why) = &question.step else {
            return None;
        };
        let colors = look.colors;
        let id = question.id;
        let words = format!("Question {id}, which you were answering, was taken back by its agent");
        Some(
            div()
                .id("question-gone")
                .named(&self.drawn, || "question-gone".to_owned())
                .px(px(20.))
                .py(px(8.))
                .bg(colors.raised)
                .border_b_1()
                .border_color(colors.line)
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(small(words).truncate().text_color(colors.dim).ours())
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(SharedString::from(question.title.clone())),
                        )
                        .child(
                            small_said(Voices::theirs(why.as_str()))
                                .truncate()
                                .text_color(colors.dim),
                        ),
                )
                .child(
                    button("show-gone", "Show it", false, look)
                        .named(&self.drawn, || "show-gone".to_owned())
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.questions.gone = None;
                            this.show_question(id, window, cx);
                        })),
                )
                .child(
                    button("dismiss-gone", "Dismiss", false, look)
                        .named(&self.drawn, || "dismiss-gone".to_owned())
                        .relative()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.questions.gone = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(in crate::workspace) fn origin(
        &self,
        place: String,
        agent: &str,
        session: Option<&gypaete_client::SessionId>,
        when: u64,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let words = aside_in_voices(place, [age(when, now_unix_ms())]);
        let is_beside = |session: &&gypaete_client::SessionId| {
            self.selected() == Some(*session) && !self.is_side_whole()
        };
        let to_it = session
            .filter(|session| self.session(session).is_some() && !is_beside(session))
            .cloned()
            .map(|session| {
                link("show-its-terminal", "Show its terminal", look)
                    .named(&self.drawn, || "show-its-terminal".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        // In the place of its terminal, it leaves it there.
                        if this.selected() == Some(&session) {
                            this.dismiss_question(window, cx);
                        } else {
                            this.select(session.clone(), window, cx);
                        }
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

    /// Above a question that took the place of another, while it is open:
    /// which one, in plain ink, since nothing more waits (ADR 0054). What
    /// the user had begun stays with the one before, and is read there.
    fn replaces(&self, question: &Question, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let old = question.replaces.filter(|_| question.is_open())?;
        let colors = look.colors;
        let before = self.questions.question(old);
        let has_draft = self
            .questions
            .drafts
            .get(&old)
            .is_some_and(|draft| drafts::answered(draft) > 0);
        let mut words = Voices::ours(format!("Replaces question {old}"));
        if let Some(before) = before {
            words = words.then_theirs(&before.title);
        }
        Some(
            div()
                .named(&self.drawn, || "replaces".to_owned())
                .relative()
                .mb(px(10.))
                .px(px(10.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_l_3()
                .border_color(colors.line)
                .bg(colors.background)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(small_said(words).truncate())
                        .when(has_draft, |text| {
                            text.child(
                                small("What you had begun stays with it.")
                                    .text_color(colors.dim)
                                    .ours(),
                            )
                        }),
                )
                .children(before.map(|_| {
                    link("read-replaced", "Read it", look)
                        .named(&self.drawn, || "read-replaced".to_owned())
                        .relative()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.show_question(old, window, cx);
                        }))
                })),
        )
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
        let place = self.name_of_origin(&question.repository, &question.worktree, true);
        let context = shown.context.iter().enumerate();
        let context = context.map(|(index, block)| prose::block(index, block, inks));
        // Its file changed since it was asked (ADR 0054): what is read is
        // the text that was asked, and the card says so, in the wash of what
        // waits.
        let changed = question.document_changed && question.is_open();
        let (card, card_line) = if changed {
            (colors.wash, colors.wash_line)
        } else {
            (colors.background, colors.line)
        };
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
                .border_color(card_line)
                .bg(card)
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
                        .child(
                            div()
                                .truncate()
                                .child(SharedString::from(question.document.clone())),
                        )
                        .when(changed, |name| {
                            name.child(
                                small("Changed since it was asked. You read the text it had then.")
                                    .named(&self.drawn, || "document-changed".to_owned())
                                    .relative()
                                    .text_color(colors.gold_text)
                                    .ours(),
                            )
                        }),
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
            .children(self.replaces(question, look, cx))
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
                    .text_size(zoom::read(px(21.)))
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
                    self.name_of_origin(&session.repository, &session.worktree, false),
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
            step @ QuestionStep::Replaced(by) => {
                let by = *by;
                let footer = Self::footer_words(step_in_words(step), look);
                footer.children(self.questions.question(by).map(|_| {
                    act("show-replacing", "Show it", false).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.show_question(by, window, cx);
                        },
                    ))
                }))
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
        match reading.and_then(|reading| reading.text.as_ref()) {
            Some(Ok((blocks, _))) => self.block_of_document(blocks, at, look),
            _ => div().into_any_element(),
        }
    }

    pub(in crate::workspace) fn block_of_document(
        &self,
        blocks: &[prose::Block],
        at: usize,
        look: Look,
    ) -> AnyElement {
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
