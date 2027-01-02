//! How a conversation is drawn: as a sheet of Gypaete. What the user wrote
//! is in a box, what the agent says is straight on the page, and its steps
//! are one line, which a click unfolds.

use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, Div, Hsla, ListState, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, SharedString, Stateful, Window, div, list, prelude::*, relative,
};
use gypaete_client::{
    AgentChoice, AgentRequest, AskedQuestion, Block, ChangedLine, EntryKind, LineChange,
    NoticeKind, OneStep, RequestAnswer, RequestKind, Step, StepChange, StepKind, StepState, Steps,
    Talker, TurnEnd,
};

use super::super::look::{Look, TEXT_SIZE, Tip, button, chip, main_button, small, tick_box};
use super::super::questions::now_unix_ms;
use super::rows::{self, Row, Shown};
use super::{COMMANDS_SHOWN, Choosing, Output, TalkEvent, TalkView, Whole};
use crate::drawn::Named as _;
use crate::marks;
use crate::prose::{self, Selectable};
use crate::settings;
use crate::status::Mark;
use crate::theme::Words as _;
use crate::zoom::{Px, px};

/// How wide what is read is at most, and what is left on its sides.
const COLUMN: Px = Px(760.);
const SIDES: Px = Px(20.);
const CODE_SIZE: Px = Px(13.);
/// How high what a step gave, what the user wrote and what is being written
/// are at most: they scroll beyond.
const OUTPUT_HEIGHT: Px = Px(320.);
const SAID_HEIGHT: Px = Px(300.);
const WRITTEN_HEIGHT: Px = Px(220.);
/// The same where the box is all there is of the conversation.
const LINE_HEIGHT: Px = Px(84.);
/// How much of an output is laid out at once.
const OUTPUT_SHOWN: usize = 24_000;
/// From how full on what the agent holds is said.
const FILLED: u32 = 50;

/// What is as wide as what is read, in the middle.
fn column(content: impl IntoElement) -> Div {
    div()
        .w_full()
        .px(SIDES)
        .flex()
        .justify_center()
        .child(div().w_full().max_w(COLUMN).child(content))
}

fn boxed(look: Look) -> Div {
    div()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(look.colors.line)
        .bg(look.colors.raised)
}

/// Words that do something when they are clicked.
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

impl Render for TalkView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_news(cx);
        self.keep_counting(cx);
        self.zoom.again_if_zoomed(&self.list);
        let turn = if settings::current(cx).animations {
            self.turn(cx)
        } else {
            0.
        };
        let look = Look::of(window, turn, cx);
        let colors = look.colors;
        let part = window.viewport_size().height * 0.36;
        self.asked_height = part.min(OUTPUT_HEIGHT.on_screen());
        if self.in_a_line {
            return self.line(look, cx).into_any_element();
        }
        let above = self.above.clone().and_then(|above| above(window, cx));
        let page = list(
            self.list.clone(),
            cx.processor(move |this, at: usize, _, cx| this.row(at, look, cx)),
        );
        div()
            .id("conversation")
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.text)
            .text_size(TEXT_SIZE)
            .line_height(relative(1.45))
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .named(&self.drawn, || "talk".to_owned())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(page.size_full()),
            )
            .children(above)
            .child(
                column(self.below(look, cx))
                    .flex_shrink_0()
                    .pt(px(6.))
                    .pb(px(14.)),
            )
            .into_any_element()
    }
}

impl TalkView {
    fn inks<'a>(&'a self, selectable: &'a Selectable, look: Look) -> prose::Inks<'a> {
        prose::Inks {
            colors: look.colors,
            code: &self.font_family,
            selectable: Some((selectable, look.colors.accent.opacity(0.25))),
        }
    }

    fn row(&self, at: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let content = match self.rows.get(at) {
            Some(Row::Older) => self.older(look, cx).into_any_element(),
            Some(Row::Block(shown)) => self.block(shown, look, cx),
            Some(Row::Now) => self.now(look).into_any_element(),
            None => return div().into_any_element(),
        };
        column(content)
            .pt(px(if at == 0 { 24. } else { 12. }))
            .into_any_element()
    }

    // --------------------------------------------------------------- Thread

    fn older(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let words = if self.reading_older {
            "Reading what was before…"
        } else {
            "Show what was before"
        };
        div().flex().justify_center().child(
            link("older", words, look)
                .named(&self.drawn, || "older".to_owned())
                .relative()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.read_older(cx))),
        )
    }

    fn block(&self, shown: &Shown, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let entry = match &shown.block {
            Block::Steps(steps) => return self.steps(shown, steps, look, cx),
            Block::Entry(entry) => entry,
        };
        match &entry.what {
            EntryKind::Said(said) => {
                shown.selectable.begin();
                let inks = self.inks(&shown.selectable, look);
                let text = prose::plain(&said.text);
                let pictures = match said.pictures {
                    0 => None,
                    1 => Some("1 picture".to_owned()),
                    pictures => Some(format!("{pictures} pictures")),
                };
                let text = div()
                    .id(("said", entry.id))
                    .max_h(SAID_HEIGHT)
                    .overflow_y_scroll()
                    .child(prose::words("words", &text, inks));
                let text = self.selects(text, &shown.selectable, cx);
                boxed(look)
                    .named(&self.drawn, || format!("said:{}", entry.id))
                    .relative()
                    .px(px(14.))
                    .py(px(9.))
                    .when(!said.text.is_empty(), |said| said.child(text))
                    .children(pictures.map(|words| small(words).ours().text_color(colors.dim)))
                    .into_any_element()
            }
            EntryKind::Words { .. } => {
                shown.selectable.begin();
                let inks = self.inks(&shown.selectable, look);
                let blocks = shown.prose.iter().enumerate();
                let blocks = blocks.map(|(index, block)| prose::block(index, block, inks));
                let words = div()
                    .id(("words", entry.id))
                    .named(&self.drawn, || format!("words:{}", entry.id))
                    .relative()
                    .w_full()
                    .children(blocks.collect::<Vec<_>>());
                self.selects(words, &shown.selectable, cx)
                    .into_any_element()
            }
            EntryKind::Ended {
                how,
                words,
                took_ms,
            } => {
                let (mark, color) = match how {
                    TurnEnd::Done => (Mark::Done, colors.done),
                    TurnEnd::Interrupted => (Mark::Ended, colors.dim),
                    TurnEnd::Failed => (Mark::Failed, colors.failed),
                };
                div()
                    .child(self.state_line(
                        mark,
                        color,
                        colors.dim,
                        rows::ended(*how, *took_ms),
                        look,
                    ))
                    .when(!words.is_empty(), |ended| {
                        ended.child(
                            div()
                                .pt(px(2.))
                                .text_color(colors.failed)
                                .child(SharedString::from(words.clone())),
                        )
                    })
                    .into_any_element()
            }
            EntryKind::Notice { kind, words } => notice(*kind, words, look).into_any_element(),
            EntryKind::Step(_) | EntryKind::Unknown => div().into_any_element(),
        }
    }

    /// Has what is drawn with `selectable` selected with the mouse.
    fn selects(
        &self,
        content: Stateful<Div>,
        selectable: &Selectable,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (pressed, dragged) = (selectable.clone(), selectable.clone());
        let (released, out) = (selectable.clone(), selectable.clone());
        content
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if let Some(before) = &this.selected {
                        before.clear();
                    }
                    pressed.press(event.position);
                    this.selected = Some(pressed.clone());
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |_, event: &MouseMoveEvent, _, cx| {
                if event.dragging() && dragged.drag(event.position) {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, _| {
                released.release();
            })
            .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, _| {
                out.release()
            })
    }

    /// A mark, and what is said of it in small capitals.
    fn state_line(&self, mark: Mark, color: Hsla, text: Hsla, words: String, look: Look) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_shrink_0().child(marks::mark(
                px(14.),
                mark,
                color,
                look.colors.background,
                look.turn,
            )))
            .child(small(words).ours().text_color(text))
    }

    /// What goes on, at the end of the page.
    fn now(&self, look: Look) -> Div {
        let colors = look.colors;
        let row = div()
            .named(&self.drawn, || "now".to_owned())
            .relative()
            .pb(px(6.));
        if !self.state.over.is_empty() {
            return row.child(
                div()
                    .text_color(colors.failed)
                    .child(SharedString::from(self.state.over.clone())),
            );
        }
        if self.state.turn_unix_ms != 0 && self.state.requests.is_empty() {
            let since = now_unix_ms().saturating_sub(self.state.turn_unix_ms);
            return row.child(self.state_line(
                Mark::Working,
                colors.working,
                colors.working,
                format!("Working · {}", rows::time(since)),
                look,
            ));
        }
        if !self.known || !self.state.ready {
            return row.child(self.state_line(
                Mark::Working,
                colors.dim,
                colors.dim,
                format!("{} is starting", self.agent),
                look,
            ));
        }
        if self.rows.len() <= 1 {
            return row.text_color(colors.dim).child("Nothing was said yet.");
        }
        row
    }

    // ---------------------------------------------------------------- Steps

    fn steps(
        &self,
        shown: &Shown,
        steps: &Steps,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let id = shown.block.id();
        let words = steps.in_words();
        // Nothing was done yet: there is only what goes on to show.
        let unfolded = shown.unfolded || words.is_empty();
        let mut besides = String::new();
        match steps.failed() {
            0 => {}
            1 => besides.push_str(" · 1 failed"),
            failed => besides.push_str(&format!(" · {failed} failed")),
        }
        let took = steps.took_ms().filter(|took| *took >= 1000);
        if let Some(took) = took.filter(|_| !steps.is_under_way()) {
            besides.push_str(&format!(" · {}", rows::time(took)));
        }
        let line = div()
            .id(("steps", id))
            .named(&self.drawn, || format!("steps:{id}"))
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .text_color(colors.dim)
            .hover(move |style| style.text_color(colors.text))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.folds.insert(id, !unfolded);
                this.news(cx);
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .ml(px(1.))
                    .child(marks::fold(!unfolded, colors.dim)),
            )
            .child(small(format!("{words}{besides}")).ours());
        if !unfolded {
            return line.into_any_element();
        }
        let steps = steps.0.iter().enumerate();
        let steps = steps.map(|(index, one)| self.step(index, one, look, cx));
        let steps: Vec<Div> = steps.collect();
        let steps = boxed(look).py(px(5.)).children(steps);
        if words.is_empty() {
            return steps.into_any_element();
        }
        div().child(line).child(steps.mt(px(6.))).into_any_element()
    }

    fn step(&self, index: usize, one: &OneStep, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let id = one.entry.id;
        let Some(step) = one.step() else {
            return div();
        };
        let (mark, color) = match step.state {
            StepState::Running => (Mark::Working, colors.working),
            StepState::Left => (Mark::Over, colors.working),
            StepState::Failed => (Mark::Failed, colors.failed),
            StepState::Refused => (Mark::Ended, colors.dim),
            StepState::Done | StepState::None => (Mark::Done, colors.done),
        };
        let has_more = !step.detail.is_empty() || !step.output.is_empty() || step.change.is_some();
        let is_opened = self.opened.contains(&id) && has_more;
        let line = div()
            .id(("step", id))
            .named(&self.drawn, || format!("step:{id}"))
            .relative()
            .mx(px(5.))
            .px(px(8.))
            .py(px(2.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .gap(px(9.))
            .child(div().flex_shrink_0().child(marks::mark(
                px(12.),
                mark,
                color,
                colors.raised,
                look.turn,
            )))
            .child(
                small(rows::verb(step))
                    .flex_shrink_0()
                    .min_w(px(58.))
                    .ours(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(self.font_family.clone())
                    .text_size(CODE_SIZE)
                    .child(SharedString::from(step.what.clone())),
            )
            .child(self.besides(one, step, look))
            .when(has_more, |line| {
                line.cursor_pointer()
                    .hover(move |style| style.bg(colors.accent.opacity(0.08)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.opened.remove(&id) {
                            this.opened.insert(id);
                        }
                        this.remeasure(id);
                        cx.notify();
                    }))
            });
        div()
            .when(index > 0, |step| step.pt(px(1.)))
            .child(line)
            .when(is_opened, |opened| {
                opened.child(self.opened_step(id, step, look, cx))
            })
    }

    /// What is said of a step at the end of its line.
    fn besides(&self, one: &OneStep, step: &Step, look: Look) -> Div {
        let colors = look.colors;
        let mut words: Vec<String> = Vec::new();
        let state = rows::state(step);
        if !state.is_empty() {
            words.push(state.to_owned());
        }
        let is_read = step.kind == StepKind::Read && step.state == StepState::Done;
        if is_read && !step.output.is_empty() {
            words.push(step.output.clone());
        }
        match one.inside {
            0 => {}
            1 => words.push("1 step".to_owned()),
            inside => words.push(format!("{inside} steps")),
        }
        let ended = match step.state {
            StepState::Running => now_unix_ms(),
            _ => step.ended_unix_ms,
        };
        let took = ended.saturating_sub(one.entry.unix_ms);
        if took >= 1000 && step.state != StepState::Left {
            words.push(rows::time(took));
        }
        let change = step.change.as_ref().map(|change| counts(change, look));
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(change)
            .when(!words.is_empty(), |besides| {
                besides.child(small(words.join(" · ")).ours().text_color(colors.dim))
            })
    }

    /// What a step changed or gave, under its line.
    fn opened_step(&self, id: u64, step: &Step, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let under = div().w_full().pt(px(3.)).pb(px(6.));
        if let Some(change) = &step.change {
            let more = change.more || change.lines.iter().any(|line| line.cut);
            let more = more.then_some("Not all of the change is shown here.");
            return under
                .child(self.changed_lines(change, look))
                .child(
                    div()
                        .px(px(14.))
                        .pt(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .when(self.has_changes, |line| {
                            line.child(
                                link("open-changes", "Open in the changes", look)
                                    .named(&self.drawn, || format!("open-changes:{id}"))
                                    .relative()
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                        cx.emit(TalkEvent::ShowChanges);
                                    })),
                            )
                        })
                        .children(more.map(|words| small(words).text_color(colors.dim))),
                )
                .when(step.state == StepState::Failed, |under| {
                    under.child(self.code("why", &step.output, look))
                });
        }
        let read = self.outputs.get(&id);
        let (output, more) = match read {
            Some(Output::Read { text, cut }) => (text.as_str(), *cut),
            _ => (step.output.as_str(), step.more_output),
        };
        let (shown, left) = cut(output);
        let all = match read {
            Some(Output::Reading) => Some(small("Reading…").ours().into_any_element()),
            None if more => Some(
                link("all-output", "Show all of it", look)
                    .named(&self.drawn, || format!("all-output:{id}"))
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.read_output(id, cx);
                    }))
                    .into_any_element(),
            ),
            _ if left > 0 || more => {
                let words = "There is more than can be shown here.";
                Some(small(words).text_color(colors.dim).into_any_element())
            }
            _ => None,
        };
        under
            .when(!step.detail.is_empty(), |under| {
                under.child(self.code("detail", &step.detail, look))
            })
            .when(!shown.is_empty(), |under| {
                under.child(self.code("output", shown, look))
            })
            .children(all.map(|all| div().px(px(14.)).pt(px(4.)).flex().child(all)))
    }

    /// Something in the font of terminals, which scrolls once it is high.
    fn code(&self, id: &'static str, text: &str, look: Look) -> Div {
        div().w_full().px(px(14.)).pt(px(4.)).child(
            div()
                .id(id)
                .w_full()
                .max_h(OUTPUT_HEIGHT)
                .overflow_y_scroll()
                .rounded(px(6.))
                .bg(look.colors.background)
                .px(px(10.))
                .py(px(6.))
                .font_family(self.font_family.clone())
                .text_size(px(12.5))
                .line_height(relative(1.45))
                .child(SharedString::from(text.trim_end().to_owned())),
        )
    }

    /// All of what the agent asks to do. Only the lines that are seen are
    /// laid out: there can be thousands.
    fn all_that_is_asked(
        &self,
        rows: &Rc<[rows::Asked]>,
        state: &ListState,
        look: Look,
    ) -> AnyElement {
        let colors = look.colors;
        let rows = Rc::clone(rows);
        let lines = list(state.clone(), move |at, _, _| match rows.get(at) {
            Some(rows::Asked::Name(name)) => small(name.clone())
                .px(px(12.))
                .pt(px(5.))
                .text_color(colors.dim)
                .into_any_element(),
            Some(rows::Asked::Text(text)) => div()
                .w_full()
                .px(px(12.))
                // An empty line is as high as another.
                .min_h(px(20.))
                .child(SharedString::from(text.replace('\t', "    ")))
                .into_any_element(),
            Some(rows::Asked::Change(line)) => changed_line(line, look).into_any_element(),
            None => div().into_any_element(),
        });
        div()
            .named(&self.drawn, || "asked-whole".to_owned())
            .relative()
            .w_full()
            .h(self.asked_height)
            .py(px(7.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.wash_line)
            .bg(colors.raised)
            .font_family(self.font_family.clone())
            .text_size(CODE_SIZE)
            .line_height(px(20.))
            .child(lines.size_full())
            .into_any_element()
    }

    /// A change, drawn as on the page of the changes.
    fn changed_lines(&self, change: &StepChange, look: Look) -> Stateful<Div> {
        let colors = look.colors;
        let lines = change.lines.iter().map(|line| changed_line(line, look));
        div()
            .id("change")
            .w_full()
            .max_h(OUTPUT_HEIGHT)
            .overflow_y_scroll()
            .border_y_1()
            .border_color(colors.line)
            .py(px(4.))
            .font_family(self.font_family.clone())
            .text_size(CODE_SIZE)
            .line_height(px(20.))
            .children(lines.collect::<Vec<_>>())
    }

    // ------------------------------------------------------------ Below it

    /// What is under the page: what runs in the background, what was sent
    /// and not read, what the agent asks, and the box.
    fn below(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let now = now_unix_ms();
        let background = self
            .state
            .background
            .iter()
            .enumerate()
            .map(|(index, task)| {
                let since = rows::time(now.saturating_sub(task.started_unix_ms));
                let id = task.id.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(colors.dim)
                    .child(div().flex_shrink_0().child(marks::mark(
                        px(12.),
                        Mark::Over,
                        colors.working,
                        colors.background,
                        0.,
                    )))
                    .child(small("In the background").flex_shrink_0().ours())
                    .child(
                        small(task.what.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.text),
                    )
                    .child(small(since).flex_shrink_0().ours())
                    .child(
                        div().id(("task", index)).child(
                            link("stop-task", "Stop", look)
                                .named(&self.drawn, || format!("stop-task:{index}"))
                                .relative()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let id = id.clone();
                                    let what = "It could not be stopped";
                                    this.ask_for(what, move |talker| talker.stop_task(&id), cx);
                                })),
                        ),
                    )
            });
        let background: Vec<Div> = background.collect();
        let unread: Vec<Div> = self.unread(look, cx);
        let asked = self.state.requests.first();
        let asked = asked.map(|request| self.request(request, look, cx));
        let problem = self.problem.as_ref().map(|problem| {
            div()
                .named(&self.drawn, || "problem".to_owned())
                .relative()
                .text_color(colors.failed)
                .child(small(format!("{problem}.")))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(background)
            .children(unread)
            .children(asked)
            .children(problem)
            .children(self.commands(look, cx))
            .children(self.choices(look, cx))
            .child(self.write_box(look, cx))
    }

    fn unread(&self, look: Look, cx: &mut Context<Self>) -> Vec<Div> {
        let colors = look.colors;
        let when = if self.state.turn_unix_ms != 0 {
            "Sent, read after this step"
        } else {
            "Sent, read once it is there"
        };
        let unread = self.state.unread.iter().enumerate();
        let unread = unread.map(|(index, said)| {
            let (key, text) = (said.key.clone(), said.text.clone());
            let can_be_taken_back = !key.is_empty();
            div()
                .named(&self.drawn, || format!("unread:{index}"))
                .relative()
                .w_full()
                .px(px(14.))
                .py(px(7.))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(colors.line)
                .child(
                    div()
                        .max_h(px(72.))
                        .overflow_hidden()
                        .child(SharedString::from(said.text.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_color(colors.dim)
                        .child(small(when).ours())
                        .when(can_be_taken_back, |line| {
                            line.child(
                                div().id(("unread", index)).child(
                                    link("take-back", "Take back", look)
                                        .named(&self.drawn, || format!("take-back:{index}"))
                                        .relative()
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.take_back(key.clone(), text.clone(), cx);
                                            },
                                        )),
                                ),
                            )
                        }),
                )
        });
        unread.collect()
    }

    // ------------------------------------------------------- What it asks

    /// What the agent cannot go on without, in gold.
    fn request(&self, request: &AgentRequest, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let waiting = self.state.requests.len();
        let why = match &request.what {
            RequestKind::Step(asked) => asked.why.clone(),
            _ => String::new(),
        };
        let why = if waiting > 1 {
            let count = format!("1 of {waiting}");
            let said = [count, why];
            let said: Vec<String> = said.into_iter().filter(|said| !said.is_empty()).collect();
            said.join(" · ")
        } else {
            why
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .child(div().flex_shrink_0().child(marks::mark(
                px(16.),
                Mark::Waiting,
                colors.gold,
                colors.wash,
                0.,
            )))
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(rows::question(&request.what)),
            )
            .child(
                small(why)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_color(colors.gold_text),
            );
        div()
            .named(&self.drawn, || "request".to_owned())
            .relative()
            .w_full()
            .px(px(14.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(colors.wash_line)
            .bg(colors.wash)
            .child(head)
            .children(self.what_is_asked(request, look, cx))
            .child(self.answers(request, look, cx))
    }

    fn what_is_asked(
        &self,
        request: &AgentRequest,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = look.colors;
        let field = |id: &'static str| {
            div()
                .id(id)
                .w_full()
                .max_h(px(260.))
                .overflow_y_scroll()
                .px(px(12.))
                .py(px(7.))
                .rounded(px(6.))
                .border_1()
                .border_color(colors.wash_line)
                .bg(colors.raised)
        };
        match &request.what {
            RequestKind::Step(asked) => {
                // All of it, or that there is more: what is allowed is what
                // is read.
                let change = asked.step.change.as_ref();
                let main = div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(SharedString::from(rows::main(&asked.step))),
                    )
                    .children(change.map(|change| counts(change, look).flex_shrink_0()));
                let whole = self.whole.as_ref().filter(|(id, _)| *id == request.id);
                let whole = whole.map(|(_, whole)| whole);
                if let Some(Whole::Read {
                    rows,
                    list,
                    zoom,
                    left,
                }) = whole
                {
                    zoom.again_if_zoomed(list);
                    let all = self.all_that_is_asked(rows, list, look);
                    let left = (*left > 0).then(|| {
                        let words = small(rows::left(*left)).ours().text_color(colors.gold_text);
                        words.into_any_element()
                    });
                    let file = change.map(|_| {
                        let file = field("asked")
                            .font_family(self.font_family.clone())
                            .text_size(CODE_SIZE)
                            .child(main);
                        file.into_any_element()
                    });
                    return file.into_iter().chain([all]).chain(left).collect();
                }
                let given = asked.given.iter().map(|given| {
                    div()
                        .pt(px(5.))
                        .child(small(given.name.clone()).text_color(colors.dim))
                        .child(SharedString::from(given.value.clone()))
                });
                let words = field("asked")
                    .font_family(self.font_family.clone())
                    .text_size(CODE_SIZE)
                    .child(main)
                    .children(given);
                let change = change.map(|change| {
                    self.changed_lines(change, look)
                        .max_h(self.asked_height)
                        .rounded(px(6.))
                        .bg(colors.raised)
                        .border_1()
                        .border_color(colors.wash_line)
                        .into_any_element()
                });
                let id = request.id.clone();
                let more = (asked.left > 0).then(|| {
                    let all = match whole {
                        Some(_) => small("Reading…").ours().into_any_element(),
                        None => link("all-asked", "Show all of it", look)
                            .text_color(colors.gold_text)
                            .named(&self.drawn, || "all-asked".to_owned())
                            .relative()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.read_asked(id.clone(), cx);
                            }))
                            .into_any_element(),
                    };
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(12.))
                        .text_color(colors.gold_text)
                        .child(small(rows::left(asked.left)).ours())
                        .child(all)
                        .into_any_element()
                });
                std::iter::once(words.into_any_element())
                    .chain(change)
                    .chain(more)
                    .collect()
            }
            RequestKind::Plan(plan) => {
                let inks = prose::Inks {
                    colors,
                    code: &self.font_family,
                    selectable: None,
                };
                let blocks = prose::parse(plan);
                let blocks = blocks.iter().enumerate();
                let blocks = blocks.map(|(index, block)| prose::block(index, block, inks));
                let plan = field("plan").children(blocks.collect::<Vec<_>>());
                vec![plan.into_any_element()]
            }
            RequestKind::Questions(questions) => {
                let questions = questions.iter().enumerate();
                questions
                    .map(|(index, question)| self.question(index, question, look, cx))
                    .collect()
            }
            RequestKind::Unknown => Vec::new(),
        }
    }

    fn question(
        &self,
        index: usize,
        question: &AskedQuestion,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let several = question.several;
        let chosen = self.answers.1.get(index).map(|answer| &answer.chosen);
        let choices = question.choices.iter().enumerate().map(|(at, choice)| {
            let is_chosen = chosen.is_some_and(|chosen| chosen.contains(&choice.label));
            let label = choice.label.clone();
            div()
                .id(("choice", index * 100 + at))
                .named(&self.drawn, || format!("choice:{index}:{at}"))
                .relative()
                .flex()
                .gap(px(10.))
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .border_1()
                .border_color(if is_chosen {
                    colors.accent
                } else {
                    colors.wash_line
                })
                .bg(colors.raised)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.accent))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.choose_answer(index, &label, several);
                    cx.notify();
                }))
                .child(
                    tick_box(is_chosen, look)
                        .mt(px(2.))
                        .when(!several, |tick| tick.rounded_full()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(SharedString::from(choice.label.clone()))
                        .when(!choice.about.is_empty(), |words| {
                            words.child(small(choice.about.clone()).text_color(colors.dim))
                        }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(SharedString::from(question.question.clone()))
            .children(choices.collect::<Vec<_>>())
            .into_any_element()
    }

    /// The buttons. A key typed by mistake allows nothing: only a click does.
    fn answers(&self, request: &AgentRequest, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let act = |name: &'static str,
                   words: String,
                   main: bool,
                   answer: RequestAnswer,
                   cx: &mut Context<Self>| {
            let request = request.clone();
            button(name, words, main, look)
                .named(&self.drawn, || name.to_owned())
                .relative()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.answer(&request, answer.clone(), cx);
                }))
                .into_any_element()
        };
        let refuse = || RequestAnswer::Refused(String::new());
        let allow = |always| RequestAnswer::Allowed { always };
        let (buttons, hint) = match &request.what {
            RequestKind::Step(asked) => {
                let mut buttons = vec![act(
                    "allow",
                    "Allow once".to_owned(),
                    true,
                    allow(false),
                    cx,
                )];
                if !asked.always.is_empty() {
                    let request = request.clone();
                    // What it says of it is not of the window.
                    buttons.push(
                        button("always", "Always allow", false, look)
                            .named(&self.drawn, || "always".to_owned())
                            .relative()
                            .flex()
                            .gap(px(5.))
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .theirs()
                                    .child(SharedString::from(asked.always.clone())),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.answer(&request, allow(true), cx);
                            }))
                            .into_any_element(),
                    );
                }
                buttons.push(act("refuse", "Refuse".to_owned(), false, refuse(), cx));
                (buttons, "What you write below refuses it, and says why")
            }
            RequestKind::Plan(_) => (
                vec![
                    act("allow", "Go on".to_owned(), true, allow(false), cx),
                    act("refuse", "Not yet".to_owned(), false, refuse(), cx),
                ],
                "What you write below has the plan changed",
            ),
            RequestKind::Questions(questions) => {
                let chosen = &self.answers.1;
                let all = chosen.iter().all(|answer| !answer.chosen.is_empty());
                let can_agree = all && !chosen.is_empty();
                let answer = RequestAnswer::Questions(chosen.clone());
                let request = request.clone();
                let send = main_button("answer", "Answer", can_agree, false, look)
                    .named(&self.drawn, || "answer".to_owned())
                    .relative()
                    .when(can_agree, |send| {
                        send.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.answer(&request, answer.clone(), cx);
                        }))
                    });
                let hint = if questions.len() == 1 {
                    "Or write your answer below"
                } else {
                    "What you write below goes in the place of the answers"
                };
                (vec![send.into_any_element()], hint)
            }
            RequestKind::Unknown => (
                vec![act("refuse", "Refuse".to_owned(), false, refuse(), cx)],
                "Its terminal shows it: a later version may, too",
            ),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(buttons)
            .child(
                small(hint)
                    .flex_1()
                    .min_w(px(160.))
                    .text_right()
                    .ours()
                    .text_color(colors.gold_text),
            )
    }

    // -------------------------------------------------------------- The box

    /// What is above the box to be chosen from.
    fn panel(&self, name: &'static str, look: Look) -> Stateful<Div> {
        boxed(look)
            .id(name)
            .named(&self.drawn, || name.to_owned())
            .relative()
            .max_h(px(320.))
            .overflow_y_scroll()
            .p(px(5.))
            .shadow_md()
    }

    fn commands(&self, look: Look, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let colors = look.colors;
        let listed = self.listed(cx);
        if listed.is_empty() {
            return None;
        }
        let shown = listed.len().min(COMMANDS_SHOWN);
        let at = self.command.unwrap_or_default().min(shown - 1);
        let more = listed.len() - shown;
        let rows: Vec<_> = listed[..shown]
            .iter()
            .enumerate()
            .map(|(index, command)| {
                let name = command.name.clone();
                let takes = match command.takes.is_empty() {
                    true => format!("/{name}"),
                    false => format!("/{name} {}", command.takes),
                };
                div()
                    .id(("command", index))
                    .named(&self.drawn, || format!("command:{name}"))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(9.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(index == at, |row| row.bg(colors.accent.opacity(0.14)))
                    .hover(move |style| style.bg(colors.accent.opacity(0.14)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(260.))
                            .truncate()
                            .font_family(self.font_family.clone())
                            .text_size(CODE_SIZE)
                            .child(SharedString::from(takes)),
                    )
                    .child(
                        small(command.about.replace('\n', " "))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.dim),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.take_command(&name, cx);
                        cx.notify();
                    }))
            })
            .collect();
        let more = (more > 0).then(|| {
            small(format!("{more} more: write on to find them"))
                .px(px(9.))
                .text_color(colors.dim)
        });
        Some(self.panel("commands", look).children(rows).children(more))
    }

    /// The models and the efforts, or how far the agent goes by itself.
    fn choices(&self, look: Look, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let colors = look.colors;
        let row = |id: (&'static str, usize), label: String, about: String, chosen: bool| {
            div()
                .id(id)
                .named(&self.drawn, || format!("{}:{}", id.0, id.1))
                .relative()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(9.))
                .py(px(3.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(move |style| style.bg(colors.accent.opacity(0.14)))
                .child(div().flex_shrink_0().w(px(14.)).when(chosen, |mark| {
                    mark.child(marks::mark(
                        px(12.),
                        Mark::Done,
                        colors.accent,
                        colors.raised,
                        0.,
                    ))
                }))
                .child(div().flex_shrink_0().child(SharedString::from(label)))
                .child(
                    small(about)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.dim),
                )
        };
        let now = &self.state.choice;
        match self.choosing? {
            Choosing::Mode => {
                let modes = self.abilities.modes.iter().enumerate();
                let modes = modes.map(|(index, mode)| {
                    let name = mode.name.clone();
                    let is_now = mode.name == self.state.mode;
                    row(
                        ("mode", index),
                        mode.label.clone(),
                        mode.about.clone(),
                        is_now,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.set_mode(name.clone(), cx);
                        },
                    ))
                });
                Some(
                    self.panel("modes", look)
                        .children(modes.collect::<Vec<_>>()),
                )
            }
            Choosing::Model => {
                let models = self.abilities.models.iter().enumerate();
                let models = models.map(|(index, model)| {
                    let choice = AgentChoice {
                        model: model.name.clone(),
                        ..AgentChoice::default()
                    };
                    let is_now = model.name == now.model;
                    row(
                        ("model", index),
                        model.label.clone(),
                        model.about.clone(),
                        is_now,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.set_choice(choice.clone(), cx);
                        },
                    ))
                });
                let models: Vec<_> = models.collect();
                let of_now = self
                    .abilities
                    .models
                    .iter()
                    .find(|model| model.name == now.model);
                let efforts = of_now
                    .map(|model| model.efforts.as_slice())
                    .unwrap_or_default();
                let chips = efforts.iter().enumerate().map(|(index, effort)| {
                    let choice = AgentChoice {
                        effort: effort.clone(),
                        ..AgentChoice::default()
                    };
                    chip(("effort", index), *effort == now.effort, look)
                        .named(&self.drawn, || format!("effort:{effort}"))
                        .relative()
                        .text_size(px(13.))
                        .child(SharedString::from(effort.clone()))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_choice(choice.clone(), cx);
                        }))
                });
                let chips: Vec<_> = chips.collect();
                let efforts = (!chips.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .mt(px(5.))
                        .px(px(9.))
                        .py(px(7.))
                        .border_t_1()
                        .border_color(colors.line)
                        .child(small("Effort").ours().text_color(colors.dim))
                        .children(chips)
                });
                Some(
                    self.panel("models", look)
                        .children(models)
                        .children(efforts),
                )
            }
        }
    }

    /// The box alone, as low as it can be: what is written there is what is
    /// written in the other.
    fn line(&self, look: Look, cx: &mut Context<Self>) -> Stateful<Div> {
        self.fit_box(look, cx);
        let problem = self.problem.as_ref().map(|problem| {
            small(format!("{problem}."))
                .named(&self.drawn, || "problem".to_owned())
                .relative()
                .text_color(look.colors.failed)
        });
        div()
            .id("conversation")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_color(look.colors.text)
            .text_size(TEXT_SIZE)
            .line_height(relative(1.45))
            .capture_key_down(cx.listener(Self::on_key_down))
            .children(problem)
            .children(self.commands(look, cx))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        boxed(look)
                            .id("written")
                            .named(&self.drawn, || "write".to_owned())
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .px(px(12.))
                            .py(px(5.))
                            .max_h(LINE_HEIGHT)
                            .overflow_y_scroll()
                            .child(self.text.clone()),
                    )
                    .child(self.send_button(look, cx)),
            )
    }

    /// Has the box say what is written in it for, in the colors there are.
    fn fit_box(&self, look: Look, cx: &mut Context<Self>) {
        let hint = match self.state.requests.first().map(|request| &request.what) {
            _ if !self.state.over.is_empty() => "Nothing more can be said here".to_owned(),
            Some(RequestKind::Questions(_)) => "Something else".to_owned(),
            Some(_) => "No, and here is what to do instead".to_owned(),
            None => format!("Write to {}", self.agent),
        };
        self.text.update(cx, |text, _| {
            text.fit(super::box_inks(look));
            text.hint(hint);
        });
    }

    fn write_box(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        self.fit_box(look, cx);
        let pictures = self.pictures.iter().enumerate().map(|(index, picture)| {
            chip(("picture", index), false, look)
                .named(&self.drawn, || format!("picture:{index}"))
                .relative()
                .text_size(px(13.))
                .tooltip(Tip::ours("Take it out".to_owned(), look))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if index < this.pictures.len() {
                        this.pictures.remove(index);
                    }
                    cx.notify();
                }))
                .child(SharedString::from(format!("{} ×", picture.name)))
        });
        let pictures: Vec<_> = pictures.collect();
        let text = self.text.clone();
        boxed(look)
            .named(&self.drawn, || "write".to_owned())
            .relative()
            .px(px(14.))
            .pt(px(10.))
            .pb(px(8.))
            .child(
                div()
                    .id("written")
                    .max_h(WRITTEN_HEIGHT)
                    .overflow_y_scroll()
                    .child(text),
            )
            .when(!pictures.is_empty(), |write| {
                write.child(
                    div()
                        .pt(px(8.))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(pictures),
                )
            })
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(7.))
                    .children(self.chips(look, cx))
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .when(self.state.filled >= FILLED, |line| {
                                let words = format!("{} % of its memory used", self.state.filled);
                                line.child(small(words).ours().text_color(colors.dim))
                            })
                            .child(self.send_button(look, cx)),
                    ),
            )
    }

    fn chips(&self, look: Look, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let mut chips = Vec::new();
        let toggles = |this: &mut Self, what: Choosing, cx: &mut Context<Self>| {
            this.choosing = (this.choosing != Some(what)).then_some(what);
            cx.notify();
        };
        let chip = |name: &'static str, words: String, chosen: bool| {
            chip(name, chosen, look)
                .named(&self.drawn, || name.to_owned())
                .relative()
                .text_size(px(13.))
                .child(SharedString::from(words))
        };
        if !self.abilities.models.is_empty() {
            let words = rows::choice(&self.state.choice, &self.abilities);
            let chosen = self.choosing == Some(Choosing::Model);
            chips.push(chip("choose-model", words, chosen).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    toggles(this, Choosing::Model, cx);
                },
            )));
        }
        let modes = &self.abilities.modes;
        if let Some(mode) = modes.iter().find(|mode| mode.name == self.state.mode) {
            let chosen = self.choosing == Some(Choosing::Mode);
            chips.push(
                chip("choose-mode", mode.label.clone(), chosen).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        toggles(this, Choosing::Mode, cx);
                    },
                )),
            );
        }
        let words = if self.elsewhere {
            "+ Picture"
        } else {
            "+ Picture or file"
        };
        chips.push(
            chip("add-file", words.to_owned(), false)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.ask_for_files(cx))),
        );
        chips
    }

    /// Sends what is written; stops the agent while nothing is.
    fn send_button(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let can_send = self.can_send(cx);
        if !can_send && self.state.turn_unix_ms != 0 {
            return button("stop", "Stop", false, look)
                .named(&self.drawn, || "stop".to_owned())
                .relative()
                .tooltip(Tip::ours("Stop what it does (Escape)".to_owned(), look))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.choosing = None;
                    this.ask_for("It could not be stopped", Talker::interrupt, cx);
                }))
                .into_any_element();
        }
        main_button("send", "Send", can_send, false, look)
            .named(&self.drawn, || "send".to_owned())
            .relative()
            .when(can_send, |send| {
                send.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(cx)))
            })
            .into_any_element()
    }
}

/// A line of a change, which goes on under itself when it is long.
fn changed_line(line: &ChangedLine, look: Look) -> Div {
    let colors = look.colors;
    let (sign, color, under) = match line.kind {
        LineChange::Added => ("+", colors.added, Some(colors.added_wash)),
        LineChange::Removed => ("−", colors.removed, Some(colors.removed_wash)),
        LineChange::Context => ("", colors.dim, None),
        LineChange::Hunk | LineChange::Note => ("", colors.dim, Some(colors.background)),
    };
    let is_line = !matches!(line.kind, LineChange::Hunk | LineChange::Note);
    let number = if line.kind == LineChange::Removed {
        line.old
    } else {
        line.new
    };
    let text = match line.kind {
        LineChange::Hunk => format!("⋯ {}", line.text),
        // What is left out of a line is not to pass for its end.
        _ if line.cut => format!("{} […]", line.text.replace('\t', "    ")),
        _ => line.text.replace('\t', "    "),
    };
    div()
        .w_full()
        .flex()
        .when_some(under, |line, under| line.bg(under))
        .child(
            div()
                .flex_shrink_0()
                .w(px(46.))
                .text_right()
                .text_color(color)
                .when(is_line && number > 0, |column| {
                    column.child(SharedString::from(number.to_string()))
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(26.))
                .text_center()
                .text_color(color)
                .child(sign),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pr(px(12.))
                .when(!is_line, |words| words.text_color(colors.dim))
                .child(SharedString::from(text)),
        )
}

/// How many lines came and went.
fn counts(change: &StepChange, look: Look) -> Div {
    let colors = look.colors;
    div()
        .flex()
        .gap(px(5.))
        .text_size(px(12.5))
        .when(change.added > 0, |counts| {
            counts.child(
                div()
                    .text_color(colors.added)
                    .child(SharedString::from(format!("+{}", change.added))),
            )
        })
        .when(change.removed > 0, |counts| {
            counts.child(
                div()
                    .text_color(colors.removed)
                    .child(SharedString::from(format!("−{}", change.removed))),
            )
        })
}

/// What happened to the conversation, across the page.
fn notice(kind: NoticeKind, words: &str, look: Look) -> Div {
    let colors = look.colors;
    let ours = match kind {
        NoticeKind::SummedUp => "What was before is summed up for the agent",
        NoticeKind::Cleared => "The agent has forgotten what was before",
        NoticeKind::InTerminal => {
            "It went on in its terminal: what was said there is not shown here"
        }
        NoticeKind::StartedAgain => "Started again",
        NoticeKind::Other => "",
    };
    if ours.is_empty() {
        return div()
            .text_color(colors.dim)
            .child(SharedString::from(words.to_owned()));
    }
    let rule = || div().flex_1().h(px(1.)).bg(colors.line);
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(rule())
        .child(small(ours).ours().text_color(colors.dim))
        .child(rule())
}

/// What is laid out of a long text, and how much of it is not.
fn cut(text: &str) -> (&str, usize) {
    if text.len() <= OUTPUT_SHOWN {
        return (text, 0);
    }
    let mut end = OUTPUT_SHOWN;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], text.len() - end)
}
