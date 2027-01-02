//! The tabs of the place that is shown, above its terminals: one for each
//! of its pages (ADR 0063). How they are drawn, dragged, put in another
//! order, and kept in sight when they are too many for the room; and what
//! a tab or a terminal dragged over them does.

use std::time::Duration;

use gpui::{
    Bounds, ClickEvent, Context, Div, DragMoveEvent, FontWeight, MouseButton, MouseDownEvent,
    Pixels, Point, SharedString, Window, div, prelude::*, relative,
};
use gypaete_client::SessionId;

use super::beside::Side;
use super::look::{Dragged, Ground, HEADING_SIZE, Look, TERMINALS, Tip, button, plus, small};
use super::panes::DraggedTab;
use super::project::Spot;
use super::{End, Selection, Workspace};
use crate::drawn::Named as _;
use crate::marks::{self, EDGE, MARK};
use crate::places::Place;
use crate::split::{Layout, Room, Zone};
use crate::status::{self, Mark, READY_BUT_ANSWERED, READY_BUT_WAITS};
use crate::theme::{TITLE_FONT, Words};
use crate::voices::Voices;
use crate::zoom::{Px, px};
use crate::{menu, places, settings};

/// Tabs that have less room than this next to the list keep it for
/// themselves: what the list says already is not said again above them.
const NARROW_TABS: Px = Px(480.);

/// The widest a tab gets: the title a program sets can be long.
pub(super) const TAB_WIDTH: Px = Px(210.);
const TAB_RADIUS: Px = Px(6.);

/// The room on both sides of what is written on a tab.
fn beside_name(narrow: bool) -> Pixels {
    px(if narrow { 5. } else { 11. })
}

/// What is drawn of a tab: a card on the stone, as a place is in the list.
pub(super) fn tab_face(ground: &Ground, narrow: bool, look: Look) -> Div {
    div()
        .h(if look.compact { px(26.) } else { px(34.) })
        .min_w_0()
        .overflow_hidden()
        .px(beside_name(narrow))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(TAB_RADIUS)
        .border_1()
        .border_color(ground.border)
        .when_some(ground.background, |face, color| face.bg(color))
        .text_color(ground.text)
}

/// What a tab is called. It is as wide as when it is bold whether it is or
/// not: the tabs beside it do not move when another one is shown.
pub(super) fn tab_label(label: Voices, bold: bool) -> Div {
    let line = |weight| div().truncate().font_weight(weight).child(label.clone());
    div()
        .min_w_0()
        .child(line(FontWeight::BOLD).h(px(0.)))
        .child(line(if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        }))
}

impl Workspace {
    /// Brings the tab that is shown into sight when another one is, or when
    /// the `room` of the tabs changes: they are left where the user scrolled
    /// them otherwise.
    pub(super) fn follow_the_tab(&mut self, room: Pixels) {
        // The changes have the first tab, where there are any to show, and
        // the questions the next one.
        let sides = self.side_tabs();
        let before = sides.len();
        let whole = self.side().filter(|_| self.is_side_whole());
        let at = match &self.selection {
            _ if whole.is_some() => sides.iter().position(|side| Some(*side) == whole),
            // A worktree that is being made has no other tab.
            Selection::Starting(_, Some(_)) => Some(0),
            // The one that starts on a page of its own is the last.
            Selection::Starting(..) if self.starting_beside.is_none() => {
                Some(before + self.pages.of(&self.place).len())
            }
            _ => self.shown_page().and_then(|shown| {
                let pages = self.pages.of(&self.place);
                let at = pages.iter().position(|page| std::ptr::eq(page, shown))?;
                Some(before + at)
            }),
        };
        if self.tab_followed == (at, room) {
            return;
        }
        if let Some(at) = at {
            self.tabs_scroll.scroll_to_item(at);
        }
        self.tab_followed = (at, room);
    }

    /// What can be opened on the side from where the window is.
    fn side_tabs(&self) -> Vec<Side> {
        let changes = self.has_changes_tab().then_some(Side::Changes);
        let sheet = self.has_sheet_tab().then_some(Side::Sheet);
        let questions = self.question_behind().map(|_| Side::Questions);
        changes.into_iter().chain(sheet).chain(questions).collect()
    }

    /// What is said of a worktree that is ready while its agent has not had
    /// an answer, with the question.
    fn ready_but(&self, place: &Place, end: End) -> Option<(&'static str, u64)> {
        if end != End::Ready {
            return None;
        }
        let unanswered = self.unanswered_in(place);
        let open = unanswered.iter().find(|question| question.is_open());
        match open {
            Some(question) => Some((READY_BUT_WAITS, question.id)),
            None => Some((READY_BUT_ANSWERED, unanswered.first()?.id)),
        }
    }

    /// What is above the terminal: where the tabs are, the tabs of that
    /// place, and what opens another. It is there before a session is, so
    /// that the terminal has its size from the start.
    pub(super) fn tab_bar(
        &self,
        room: Pixels,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        // The page of all projects is of no place: it has no tabs, and its
        // title is on it.
        if self.home_open() {
            let empty = self.moves_the_window(div().flex_1().h_full(), look, cx);
            return div()
                .id("tabs")
                .flex_shrink_0()
                .h(look.tabs_height())
                .flex()
                .border_b_1()
                .border_color(colors.line_on_stone)
                .child(empty)
                .children(self.window_buttons(window.window_controls(), look));
        }
        let narrow = room < NARROW_TABS;
        let making = match &self.selection {
            Selection::Starting(_, making) => making.as_deref(),
            _ => None,
        };
        let place = &self.place;
        // A worktree is told from the main working tree of its repository
        // by more than its name: nothing done there touches the main one.
        let (label, attached) = match making {
            Some(repository) => (format!("{repository} › new worktree"), true),
            None if place.is_loose() => (TERMINALS.to_owned(), false),
            None if narrow => (
                places::name(place, self.worktree(place)),
                place.is_attached(),
            ),
            None => (self.place_label(place), place.is_attached()),
        };
        let end = match making {
            Some(_) => None,
            None => self.end_of(place),
        };
        let end_button = end.and_then(|_| {
            let part = "end-of-shown".to_owned();
            self.end_button("end-of-shown", part, place, false, look, cx)
        });
        let heading = div()
            .map(|heading| {
                if narrow {
                    heading.min_w(px(90.))
                } else {
                    heading.flex_shrink_0()
                }
            })
            .max_w(relative(0.45))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(18.))
            .pr(px(16.))
            .child(
                self.moves_the_window(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(TITLE_FONT)
                        .text_size(if look.compact { HEADING_SIZE } else { Px(19.) })
                        // Without the word, its color says that it is a
                        // worktree.
                        .when(narrow && attached, |name| {
                            name.text_color(colors.title_on_stone)
                        })
                        .child(SharedString::from(label)),
                    look,
                    cx,
                ),
            )
            .when(
                attached && !narrow && self.merge_at(place).is_none(),
                |heading| {
                    let asks = end.and_then(|end| self.ready_but(place, end));
                    let word = asks.map_or(end.map_or("worktree", End::word), |(word, _)| word);
                    let color = match asks {
                        Some(_) => colors.gold_text,
                        None => colors.title_on_stone,
                    };
                    heading.child(
                        small(word)
                            .ours()
                            .id("state-of-shown")
                            .named(&self.drawn, || "state-of-shown".to_owned())
                            .relative()
                            .flex_shrink_0()
                            .px(px(8.))
                            .rounded_full()
                            .border_1()
                            .border_color(color)
                            .text_color(color)
                            .when_some(asks, |word, (_, question)| {
                                word.bg(colors.wash)
                                    .cursor_pointer()
                                    .tooltip(Tip::of("Show the question".to_owned(), look))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.go_to_question(question, window, cx);
                                        },
                                    ))
                            }),
                    )
                },
            )
            .children(end_button);
        // A worktree that is being made has no tab but the one that starts.
        let pages: Vec<&Layout> = match making {
            Some(_) => Vec::new(),
            None => self.pages.of(place).iter().collect(),
        };
        let shown_page = self.shown_page();
        let strip = self.in_strip.as_ref().map(|in_strip| in_strip.at);
        let mut bar = div()
            .id("tabs")
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_in_strip(dragged, window, cx);
            }))
            .flex_shrink_0()
            .h(look.tabs_height())
            .flex()
            .border_b_1()
            .border_color(colors.line_on_stone)
            .child(heading);
        // Too many for the room there is, they scroll: what is after them
        // stays in the window.
        let mut row = div()
            .id("tabs-row")
            .min_w_0()
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll)
            .children(
                self.side_tabs()
                    .into_iter()
                    .filter(|_| making.is_none())
                    .map(|side| self.side_tab(side, narrow, look, cx)),
            );
        let is_covered = self.is_side_whole() || self.project_open().is_some();
        for (index, page) in pages.iter().enumerate() {
            let terminals = self.sessions_of_page(page);
            // The tab of a page is that of the terminal that has the keys
            // there, with the marks of all of them.
            let Some(tab) = self.focus_of(page).and_then(|focus| self.session(focus)) else {
                continue;
            };
            let several = terminals.len() > 1;
            let marks: Vec<Mark> = terminals.iter().map(|one| self.mark_of_tab(one)).collect();
            let to_open = tab.id.clone();
            let is_selected =
                !is_covered && shown_page.is_some_and(|shown| std::ptr::eq(shown, *page));
            let actions = self.to_switch(tab).into_iter();
            let actions: Vec<_> = actions.chain(menu::of_tab(&tab.id, several)).collect();
            // Its mark is the only one: that of the title says the same.
            let label = SharedString::from(status::label_without_sign(tab).to_owned());
            // The model the agent runs, for an old one to be seen: said of
            // the tab that is shown, after its name.
            let model = is_selected.then(|| status::model_name(tab)).flatten();
            // What its agent proposes is at the top of its terminal: where
            // that is not on the screen, the tab says it.
            let proposes = (!is_selected)
                .then(|| {
                    terminals
                        .iter()
                        .find_map(|one| Some((one.id.clone(), status::proposes(one)?)))
                })
                .flatten();
            let cut_first = model.is_some() || proposes.is_some();
            let dragged = label.clone();
            let group = SharedString::from(format!("tab-{index}"));
            // What a place looks like in the list, a tab does here: one of
            // its terminals that waits is enough.
            let waiting = marks.contains(&Mark::Waiting);
            let mut ground = Ground::of(is_selected, waiting, &colors);
            // Its agent is told by its color: all of it when it is shown, in
            // the place of the purple, which would drown its edge; under its
            // name where nothing else has to be said there; and along its
            // edge always.
            let agent = colors.agent(status::agent(tab));
            let on = match agent {
                Some(agent) if is_selected => {
                    ground = Ground {
                        background: Some(agent.full),
                        border: agent.full,
                        text: agent.on_full,
                        dim: agent.on_full,
                    };
                    colors.on_full(&agent)
                }
                Some(agent) if ground.background.is_none() => {
                    ground.background = Some(agent.tint);
                    colors.on_tint()
                }
                _ => colors,
            };
            // What its edge takes, its name does not have.
            let aside = if agent.is_some() {
                EDGE - px(1.)
            } else {
                px(0.)
            };
            // What is dragged would go into it.
            let into = strip == Some(StripAt::Into(index));
            if into {
                ground.border = colors.accent;
            }
            let ids: Vec<String> = page.tabs().iter().map(ToString::to_string).collect();
            let stopped = terminals.iter().all(|one| one.stopped);
            let shown_marks = marks.iter().map(|mark| {
                self.mark_of_line(
                    MARK,
                    Some(*mark),
                    is_selected,
                    ground.dim,
                    Look { colors: on, ..look },
                )
            });
            row = row.children(self.insertion(strip, index, look)).child(
                div()
                    .id(("tab", index))
                    .map(|face| {
                        ids.iter().fold(face, |face, id| {
                            face.named(&self.drawn, || format!("tab:{id}"))
                        })
                    })
                    .group(group.clone())
                    // As high as the bar, around what is drawn: a tab is
                    // reached at the very top of the screen too.
                    .h_full()
                    // Its marks at least, with as much room on both sides.
                    .min_w(MARK * marks.len() as f32 + aside + px(if narrow { 16. } else { 28. }))
                    .max_w(TAB_WIDTH + MARK * (marks.len() - 1) as f32)
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_session(to_open.clone(), window, cx);
                    }))
                    // Onto a terminal to share its page, or along the tabs
                    // to put it elsewhere among them.
                    .on_drag(
                        DraggedTab {
                            tab: tab.id.clone(),
                            whole: true,
                        },
                        move |_, held, _, cx| {
                            cx.new(|_| Dragged::new(dragged.clone(), colors, held))
                        },
                    )
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                            let dragged = event.drag(cx).clone();
                            this.drag_over_tab(
                                index,
                                &dragged,
                                event.bounds,
                                event.event.position,
                                window,
                                cx,
                            );
                        },
                    ))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_menu(event.position, actions.clone(), window, cx);
                        }),
                    )
                    .child(
                        tab_face(&ground, narrow, look)
                            // Nothing runs in it: it stands back.
                            .when(stopped && !waiting, |face| face.text_color(ground.dim))
                            .when_some(agent, |face, agent| {
                                face.relative()
                                    .pl(beside_name(narrow) + aside)
                                    .child(marks::edge(agent.edge, TAB_RADIUS - px(1.)))
                            })
                            .when(!is_selected && !into, |face| {
                                face.group_hover(group, move |style| {
                                    style.border_color(colors.accent.opacity(0.45))
                                })
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .children(shown_marks),
                            )
                            // Where there is too little room, the name is cut
                            // first and the model last.
                            .child(
                                tab_label(Voices::theirs(label), is_selected || waiting)
                                    .when(cut_first, |label| label.flex_shrink(1000.)),
                            )
                            .children(proposes.map(|(by, proposes)| {
                                small(proposes)
                                    .relative()
                                    .named(&self.drawn, || format!("proposes:{by}"))
                                    .min_w_0()
                                    .truncate()
                                    .ours()
                                    .opacity(0.8)
                            }))
                            .children(model.map(|model| {
                                small(model)
                                    .relative()
                                    .named(&self.drawn, || "model-of-shown".to_owned())
                                    .min_w_0()
                                    .truncate()
                                    .opacity(0.8)
                            })),
                    ),
            );
        }
        row = row.children(self.insertion(strip, pages.len(), look));
        // One that is started beside another is on its page.
        if matches!(self.selection, Selection::Starting(..)) && self.starting_beside.is_none() {
            let starting = self.is_starting(cx);
            // It is the one that is shown.
            let ground = Ground::of(true, false, &colors);
            row = row.child(
                div()
                    .flex_shrink_0()
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .child(
                        tab_face(&ground, narrow, look)
                            .children(starting.then(|| self.mark(Mark::Working, ground.text, look)))
                            .ours()
                            .child(if starting {
                                "starting…"
                            } else {
                                // Its place says why.
                                "not started"
                            }),
                    ),
            );
        }
        bar = bar.child(row);
        // What opens a tab here: one thing to start needs no menu, and
        // nothing starts where the directory is gone.
        if making.is_none() && self.answers(&place.repository) && !self.is_missing(place) {
            let mut actions = menu::to_start(place, self.agents_of(&place.repository));
            actions.extend(self.to_start_elsewhere(place));
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .child(
                        plus("new-tab", false, "New tab".to_owned(), look)
                            .named(&self.drawn, || "new-tab".to_owned())
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                match actions.as_slice() {
                                    [only] => this.choose(only.clone(), window, cx),
                                    several => {
                                        this.open_menu(
                                            event.position(),
                                            several.to_vec(),
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            })),
                    ),
            );
        }
        let after = pages.len();
        bar = bar.child(
            self.moves_the_window(
                div()
                    .named(&self.drawn, || "after-tabs".to_owned())
                    .flex_1()
                    .h_full()
                    // However many tabs there are, something is left to move
                    // the window by.
                    .when(look.around.ours, |empty| empty.min_w(px(28.)))
                    // What is let go there goes after the last tab.
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                            this.drag_after_tabs(after, event.bounds, event.event.position, cx);
                        },
                    )),
                look,
                cx,
            ),
        );
        // What was changed in the host since the session was started is
        // not in it: said of the tab that is shown.
        if !narrow
            && self
                .selected()
                .and_then(|selected| self.session(selected))
                .is_some_and(status::has_another_host)
        {
            bar = bar.child(
                small(status::ANOTHER_HOST)
                    .ours()
                    .flex_shrink_0()
                    .self_center()
                    .px(px(10.))
                    .text_color(colors.dim_on_stone),
            );
        }
        bar.children(self.conversation_button(look, cx))
            .children(self.switch_button(look, cx))
            .children(self.window_buttons(window.window_controls(), look))
    }

    /// What brings back the conversation that was put away from the page of a
    /// project.
    fn conversation_button(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        if self.conversation_spot() != Some(Spot::Away) {
            return None;
        }
        let waits = self.main_agent().map(|tab| self.mark_of_tab(tab)) == Some(Mark::Waiting);
        let ground = Ground::of(false, waits, &look.colors);
        let accent = look.colors.accent.opacity(0.45);
        let button = div()
            .id("conversation-button")
            .named(&self.drawn, || "conversation-button".to_owned())
            .relative()
            .cursor_pointer()
            .tooltip(Tip::ours(
                "Talk with the agent of the main working tree".to_owned(),
                look,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_conversation(window, cx);
            }))
            .child(
                tab_face(&ground, false, look)
                    .hover(move |style| style.border_color(accent))
                    .child(tab_label(Voices::ours("Conversation"), waits)),
            );
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .pl(px(6.))
                .pr(px(14.))
                .child(button),
        )
    }

    /// What shows the terminal of an agent whose conversation is drawn, and
    /// draws it again.
    fn switch_button(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let colors = look.colors;
        if self.is_side_whole() || self.project_open().is_some() {
            return None;
        }
        let session = self.session(self.selected()?)?;
        let action = self.to_switch(session)?;
        let (words, tip) = if session.conversation {
            ("Terminal", "Go on in the terminal of the agent")
        } else if settings::current(cx).conversations {
            ("Conversation", "Go on without the terminal of the agent")
        } else {
            return None;
        };
        let button = button("switch", "", false, look)
            .named(&self.drawn, || "switch".to_owned())
            .relative()
            .px(px(10.))
            .py(px(3.))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(14.))
            .tooltip(Tip::ours(tip.to_owned(), look))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose(action.clone(), window, cx);
            }))
            .child(self.sized_mark(MARK * 0.8, Mark::Program, colors.text, look))
            .child(words);
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .pl(px(6.))
                .pr(px(14.))
                .child(button),
        )
    }
}

/// How long what is dragged is held over a tab before its page opens.
const HOLD: Duration = Duration::from_millis(600);
/// The part of a tab at either end where what is dragged goes beside it
/// rather than into it.
const TAB_END: f32 = 0.15;

/// Where what is dragged would go among the tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripAt {
    /// Before the page at this place, or after the last: a page of its own
    /// for a terminal, the same page elsewhere for a tab.
    Between(usize),
    /// Into the page at this place: beside the terminal that has the keys
    /// there. Held there a moment, the page opens.
    Into(usize),
}

/// What is dragged over the strip of the tabs, and what it is over: a tab
/// by its place, or what is after the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InStrip {
    by: usize,
    pub(super) at: StripAt,
}

impl Workspace {
    /// Takes note of where what is dragged is over the tab of the page at
    /// `index`: near an end it goes beside it, else into it, and its page
    /// opens once it is held there. A terminal that is over the tab of its
    /// own page leaves it, for a page of its own beside it.
    fn drag_over_tab(
        &mut self,
        index: usize,
        dragged: &DraggedTab,
        tab: Bounds<Pixels>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_strip = if tab.contains(&at) {
            let x = (at.x - tab.origin.x) / tab.size.width;
            let is_own = !dragged.whole
                && self
                    .pages
                    .find(&dragged.tab)
                    .is_some_and(|(_, own)| own == index);
            let end = if is_own { 0.5 } else { TAB_END };
            let at = if x < end {
                StripAt::Between(index)
            } else if x >= 1. - end {
                StripAt::Between(index + 1)
            } else {
                StripAt::Into(index)
            };
            Some(InStrip { by: index, at })
        } else if self.in_strip.is_some_and(|in_strip| in_strip.by == index) {
            None
        } else {
            return;
        };
        self.over_strip(in_strip, window, cx);
    }

    /// The same, over what is after the last tab.
    fn drag_after_tabs(
        &mut self,
        after: usize,
        room: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let by = usize::MAX;
        let in_strip = if room.contains(&at) {
            Some(InStrip {
                by,
                at: StripAt::Between(after),
            })
        } else if self.in_strip.is_some_and(|in_strip| in_strip.by == by) {
            None
        } else {
            return;
        };
        if self.in_strip != in_strip {
            self.in_strip = in_strip;
            self.holding = None;
            cx.notify();
        }
    }

    fn over_strip(
        &mut self,
        in_strip: Option<InStrip>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.in_strip == in_strip {
            return;
        }
        self.in_strip = in_strip;
        self.holding = None;
        // Held over a page that is not shown, it opens: what is dragged can
        // then be dropped on one of its terminals.
        if let Some(InStrip {
            at: StripAt::Into(index),
            ..
        }) = in_strip
        {
            let timer = cx.background_executor().timer(HOLD);
            self.holding = Some(cx.spawn_in(window, async move |this, cx| {
                timer.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.holding = None;
                    this.open_held(index, window, cx);
                });
            }));
        }
        cx.notify();
    }

    /// Opens the page that what is dragged was held over, if it is still
    /// there and is not the one shown.
    fn open_held(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let still = self
            .in_strip
            .is_some_and(|in_strip| in_strip.at == StripAt::Into(index));
        if !still || !cx.has_active_drag() {
            return;
        }
        let Some(page) = self.pages.of(&self.place).get(index) else {
            return;
        };
        if self.shown_page() == Some(page) {
            return;
        }
        if let Some(focus) = self.focus_of(page).cloned() {
            self.select(focus, window, cx);
        }
    }

    /// Puts what is let go over the tabs where it was shown to go. A tab let
    /// go on itself was hardly moved: it is what a click on it is. A terminal
    /// let go anywhere else in the bar has a page of its own too, just after
    /// the one it was on.
    fn drop_in_strip(&mut self, dragged: &DraggedTab, window: &mut Window, cx: &mut Context<Self>) {
        self.holding = None;
        let in_strip = self.in_strip.take();
        let here = self
            .session(&dragged.tab)
            .is_some_and(|tab| self.place.holds(tab));
        if !here {
            return;
        }
        let own = self.pages.find(&dragged.tab).map(|(_, at)| at);
        match in_strip.map(|in_strip| in_strip.at) {
            Some(StripAt::Between(at)) if dragged.whole => self.pages.move_page(&dragged.tab, at),
            Some(StripAt::Between(at)) => self.pages.put_apart(&dragged.tab, at),
            Some(StripAt::Into(index)) if Some(index) != own => {
                let Some(page) = self.pages.of(&self.place).get(index) else {
                    return;
                };
                let Some(focus) = self.focus_of(page).cloned() else {
                    return;
                };
                let zone = self.longer_side(page, &focus, window);
                if dragged.whole {
                    self.pages.put_page(&dragged.tab, &focus, zone);
                } else {
                    self.pages.put_tab(&dragged.tab, &focus, zone);
                }
            }
            _ if dragged.whole => {
                self.open_session(dragged.tab.clone(), window, cx);
                return;
            }
            _ => {
                self.put_apart(dragged.tab.clone(), window, cx);
                return;
            }
        }
        self.select(dragged.tab.clone(), window, cx);
    }

    /// The side of a terminal of a page that what joins it goes on: at its
    /// right where it is wider than it is high, and under it otherwise.
    fn longer_side(&self, page: &Layout, tab: &SessionId, window: &Window) -> Zone {
        let room = self.page_room.get();
        let room = if room.width > px(0.) && room.height > px(0.) {
            room
        } else {
            window.viewport_size()
        };
        let part = page.room_of(tab).unwrap_or(Room {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        });
        Zone::longer(
            part.width * room.width.as_f32(),
            part.height * room.height.as_f32(),
        )
    }

    /// The line drawn between two tabs where what is dragged would go.
    fn insertion(&self, strip: Option<StripAt>, at: usize, look: Look) -> Option<Div> {
        (strip == Some(StripAt::Between(at))).then(|| {
            div()
                .named(&self.drawn, || format!("insertion:{at}"))
                .flex_shrink_0()
                // Of no width among the tabs, which do not move for it.
                .w(px(3.))
                .mx(px(-1.5))
                .my(px(6.))
                .rounded_full()
                .bg(look.colors.accent)
        })
    }
}
