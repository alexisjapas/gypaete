//! The tabs of the place that is shown, above its terminals: how they are
//! drawn, dragged, and kept in sight when they are too many for the room.

use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, Pixels, Point, SharedString,
    Window, div, prelude::*, px, relative,
};
use gypaete_client::SessionInfo;

use super::beside::Side;
use super::look::{Dragged, Ground, HEADING_SIZE, Look, TERMINALS, plus, small};
use super::panes::DraggedTab;
use super::{End, Selection, Workspace};
use crate::drawn::Named as _;
use crate::marks::{self, EDGE, MARK};
use crate::status::{self, Mark};
use crate::theme::{TITLE_FONT, Words};
use crate::voices::Voices;
use crate::{menu, places};

/// Tabs that have less room than this next to the list keep it for
/// themselves: what the list says already is not said again above them.
const NARROW_TABS: Pixels = px(480.);

/// The widest a tab gets: the title a program sets can be long.
pub(super) const TAB_WIDTH: Pixels = px(210.);
const TAB_RADIUS: Pixels = px(6.);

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
            // The one that starts is the last.
            Selection::Starting(..) => Some(before + self.tabs().count()),
            _ => self.selected().and_then(|shown| {
                let at = self.tabs().position(|tab| tab.id == *shown)?;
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
                        .text_size(if look.compact { HEADING_SIZE } else { px(19.) })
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
                    heading.child(
                        small(end.map_or("worktree", End::word))
                            .ours()
                            .flex_shrink_0()
                            .px(px(8.))
                            .rounded_full()
                            .border_1()
                            .border_color(colors.title_on_stone)
                            .text_color(colors.title_on_stone),
                    )
                },
            )
            .children(end_button);
        let selected = self.selected();
        // A worktree that is being made has no tab but the one that starts.
        let tabs: Vec<&SessionInfo> = match making {
            Some(_) => Vec::new(),
            None => self.tabs().collect(),
        };
        let panes = self.panes();
        let mut bar = div()
            .id("tabs")
            // A tab that is dragged and let go here was hardly moved: it is
            // what a click on it is.
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.open_session(dragged.0.clone(), window, cx);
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
        let is_covered = self.is_side_whole();
        for (index, tab) in tabs.iter().enumerate() {
            let mark = self.mark_of_tab(tab);
            let to_open = tab.id.clone();
            let is_selected = !is_covered && selected == Some(&tab.id);
            let on_screen =
                is_selected || !is_covered && panes.iter().any(|pane| pane.id == tab.id);
            let actions = menu::of_tab(&tab.id, !panes.is_empty());
            // Its mark is the only one: that of the title says the same.
            let label = SharedString::from(status::label_without_sign(tab).to_owned());
            // The model the agent runs, for an old one to be seen: said of
            // the tab that is shown, after its name.
            let model = is_selected.then(|| status::model_name(tab)).flatten();
            // What its agent proposes is at the top of its terminal: where
            // that is not on the screen, the tab says it.
            let proposes = (!on_screen).then(|| status::proposes(tab)).flatten();
            let cut_first = model.is_some() || proposes.is_some();
            let dragged = label.clone();
            let group = SharedString::from(format!("tab-{index}"));
            // What a place looks like in the list, a tab does here.
            let waiting = mark == Mark::Waiting;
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
            if on_screen && !(is_selected && agent.is_some()) {
                // Those that share the screen with the one that has the keys.
                ground.border = colors.accent;
            }
            row = row.child(
                div()
                    .id(("tab", index))
                    .named(&self.drawn, || format!("tab:{}", tab.id))
                    .group(group.clone())
                    // As high as the bar, around what is drawn: a tab is
                    // reached at the very top of the screen too.
                    .h_full()
                    // Its mark at least, with as much room on both sides.
                    .min_w(MARK + aside + px(if narrow { 16. } else { 28. }))
                    .max_w(TAB_WIDTH)
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_session(to_open.clone(), window, cx);
                    }))
                    // Onto a terminal, to share the screen with it.
                    .on_drag(DraggedTab(tab.id.clone()), move |_, _, _, cx| {
                        let label = dragged.clone();
                        cx.new(|_| Dragged {
                            label,
                            colors,
                            aside: Point::default(),
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_menu(event.position, actions.clone(), window, cx);
                        }),
                    )
                    .child(
                        tab_face(&ground, narrow, look)
                            // Nothing runs in it: it stands back.
                            .when(tab.stopped && !waiting, |face| face.text_color(ground.dim))
                            .when_some(agent, |face, agent| {
                                face.relative()
                                    .pl(beside_name(narrow) + aside)
                                    .child(marks::edge(agent.edge, TAB_RADIUS - px(1.)))
                            })
                            .when(!on_screen, |face| {
                                face.group_hover(group, move |style| {
                                    style.border_color(colors.accent.opacity(0.45))
                                })
                            })
                            .child(self.mark_of_line(
                                MARK,
                                Some(mark),
                                is_selected,
                                ground.dim,
                                Look { colors: on, ..look },
                            ))
                            // Where there is too little room, the name is cut
                            // first and the model last.
                            .child(
                                tab_label(Voices::theirs(label), is_selected || waiting)
                                    .when(cut_first, |label| label.flex_shrink(1000.)),
                            )
                            .children(proposes.map(|proposes| {
                                small(proposes)
                                    .relative()
                                    .named(&self.drawn, || format!("proposes:{}", tab.id))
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
        if matches!(self.selection, Selection::Starting(..)) {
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
            let actions = menu::to_start(place, self.agents_of(&place.repository));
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
        bar = bar.child(
            self.moves_the_window(
                div()
                    .flex_1()
                    // However many tabs there are, something is left to move
                    // the window by.
                    .when(look.around.ours, |empty| empty.min_w(px(28.))),
                look,
                cx,
            ),
        );
        // What was changed in the host since the session was started is
        // not in it: said of the tab that is shown.
        if !narrow
            && selected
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
        bar.children(self.window_buttons(window.window_controls(), look))
    }
}
