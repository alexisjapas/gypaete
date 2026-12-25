//! The terminals that share the screen in a place: how they are laid out,
//! where a tab that is dragged onto them goes, and what is between them.

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, DragMoveEvent, EmptyView, Entity, MouseDownEvent,
    Pixels, Point, SharedString, Window, div, img, prelude::*, px, relative,
};
use gypaete_client::{SessionId, SessionInfo};

use super::look::{DIVIDER_WIDTH, Look, focus_mark};
use super::{Selection, Workspace};
use crate::drawn::Named as _;
use crate::marks::{Eye, SMALL_EYE};
use crate::places::{self, Place};
use crate::split::{Axis, Layout, Zone};
use crate::status;
use crate::terminal_view::TerminalView;

/// The least room a terminal is given by moving what is next to it.
const LEAST_PANE: Pixels = gpui::px(90.);

/// A tab that is being dragged.
#[derive(Clone, Debug)]
pub(crate) struct DraggedTab(pub(super) SessionId);

/// What is between two terminals, while it is dragged: the parts that lead
/// to the split it is in, and which part of that split it is before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Divider {
    path: Vec<usize>,
    index: usize,
}

/// Where the tab that is being dragged would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Dropping {
    /// The tab of the terminal it is over.
    target: SessionId,
    zone: Zone,
    /// When that terminal is its own: the tab that has the rest of its
    /// room, which was not on the screen.
    beside: Option<SessionId>,
}

impl Workspace {
    /// The tabs of the place that is shown which share the screen, from
    /// left to right and from top to bottom. None when it shows one tab at
    /// a time.
    pub(crate) fn panes(&self) -> Vec<&SessionInfo> {
        self.panes_of(&self.place)
    }

    pub(super) fn panes_of(&self, place: &Place) -> Vec<&SessionInfo> {
        self.layouts
            .get(place)
            .map(|layout| {
                let tabs = layout.tabs().into_iter();
                tabs.filter_map(|tab| self.session(tab)).collect()
            })
            .unwrap_or_default()
    }

    /// Takes out of the layouts the tabs that are gone, or that turned out
    /// to be somewhere else.
    pub(super) fn tidy_layouts(&mut self) {
        let sessions = &self.sessions;
        self.layouts = std::mem::take(&mut self.layouts)
            .into_iter()
            .filter_map(|(place, layout)| {
                let left = layout.keeping(&|tab| {
                    sessions
                        .iter()
                        .any(|known| known.id == *tab && place.holds(known))
                })?;
                // One tab alone shares nothing.
                left.is_split().then_some((place, left))
            })
            .collect();
    }

    /// The tab that takes the rest of the room when one is dropped on a side
    /// of its own terminal.
    fn to_share_with(&self, dragged: &SessionId) -> Option<SessionId> {
        let tabs: Vec<&SessionId> = self.tabs().map(|tab| &tab.id).collect();
        let panes = self.panes();
        places::to_share_with(dragged, &tabs, &self.looked_at, |tab| {
            panes.iter().any(|pane| pane.id == *tab)
        })
    }

    /// Takes note of where the tab that is dragged is, over the terminal of
    /// `target`: what it would do there is shown. Over its own, it goes on
    /// a side if there is another tab to leave the rest to.
    fn drag_over(
        &mut self,
        target: &SessionId,
        dragged: &SessionId,
        terminal: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dropping = if terminal.contains(&at) {
            let zone = Zone::at(terminal, at);
            let own = target == dragged;
            let beside = if own {
                self.to_share_with(dragged)
            } else {
                None
            };
            let goes_there = !own || (zone != Zone::Middle && beside.is_some());
            goes_there.then(|| Dropping {
                target: target.clone(),
                zone,
                beside,
            })
        } else if self
            .dropping
            .as_ref()
            .is_some_and(|dropping| dropping.target == *target)
        {
            None
        } else {
            return;
        };
        if self.dropping != dropping {
            self.dropping = dropping;
            cx.notify();
        }
    }

    /// Puts a tab where it was dropped, on the terminal it is over: on the
    /// side it is near, or in its place. On a side of its own terminal, the
    /// tab that was looked at before it has the rest. It has the keys from
    /// then on.
    fn drop_tab(&mut self, dragged: &SessionId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dropping) = self.dropping.take() else {
            return;
        };
        let Dropping {
            target,
            zone,
            beside,
        } = dropping;
        let here = |id: &SessionId| self.session(id).is_some_and(|tab| self.place.holds(tab));
        if !here(dragged) || !here(&target) || !beside.as_ref().is_none_or(here) {
            return;
        }
        let mut layout = self
            .layouts
            .remove(&self.place)
            .unwrap_or_else(|| Layout::Tab(target.clone()));
        // It leaves its place to the other one, and is dropped on that.
        let target = match beside {
            Some(beside) => {
                layout.put_in_place_of(&target, &beside);
                beside
            }
            None => target,
        };
        let layout = layout.drop_on(&target, zone, dragged);
        if layout.is_split() {
            self.layouts.insert(self.place.clone(), layout);
        }
        self.select(dragged.clone(), window, cx);
    }

    /// Gives the terminals before and after a divider the room that puts it
    /// under the pointer. `split` is where the split it is in is drawn.
    fn move_divider(
        &mut self,
        divider: &Divider,
        split: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let layout = self.layouts.get_mut(&self.place);
        let Some(shared) = layout.and_then(|layout| layout.split_at(&divider.path)) else {
            return;
        };
        let (at, length) = match shared.axis {
            Axis::Across => (at.x - split.origin.x, split.size.width),
            Axis::Down => (at.y - split.origin.y, split.size.height),
        };
        shared.move_divider(divider.index, at / length, LEAST_PANE / length);
        cx.notify();
    }

    /// Gives the terminals of the split a divider is in the same room.
    fn even_out(&mut self, divider: &Divider, cx: &mut Context<Self>) {
        let layout = self.layouts.get_mut(&self.place);
        if let Some(split) = layout.and_then(|layout| layout.split_at(&divider.path)) {
            split.even();
            cx.notify();
        }
    }

    /// The tabs that share the screen, each where it was put, when several
    /// do: the one that has the keys is marked. While a tab is being
    /// started, it is shown where the one it takes the place of was. `None`
    /// when one tab is shown at a time.
    pub(super) fn shared(
        &self,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let layout = self.layouts.get(&self.place)?;
        let panes = match &self.selection {
            Selection::Session(session) => Panes {
                starting: None,
                focused: Some(session),
                height,
            },
            // In the place that is shown: where the tab that was looked at
            // last is.
            Selection::Starting(shown, None) => Panes {
                starting: Some(&shown.view),
                focused: Some(
                    self.last_look_at(&self.place)
                        .filter(|last| layout.holds(last))?,
                ),
                height,
            },
            // A worktree that is being made is not this place.
            Selection::Starting(_, Some(_)) => return None,
            Selection::Nothing => Panes {
                starting: None,
                focused: None,
                height,
            },
        };
        Some(self.layout(layout, &[], panes, look, cx))
    }

    /// A part of what is on the screen, which is reached by going through
    /// the parts of `path`: a terminal, or a split with its own parts.
    fn layout(
        &self,
        layout: &Layout,
        path: &[usize],
        panes: Panes<'_>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let split = match layout {
            Layout::Tab(tab) => return self.pane(tab, panes, look, cx),
            Layout::Split(split) => split,
        };
        let colors = look.colors;
        let across = split.axis == Axis::Across;
        let here = path.to_vec();
        let mut parts = div()
            .id(SharedString::from(format!("split-{path:?}")))
            .size_full()
            .flex()
            .when(!across, |parts| parts.flex_col())
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Divider>, _, cx| {
                    let divider = event.drag(cx).clone();
                    if divider.path == here {
                        this.move_divider(&divider, event.bounds, event.event.position, cx);
                    }
                }),
            );
        for (index, part) in split.parts.iter().enumerate() {
            let mut inside = path.to_vec();
            inside.push(index);
            let divider = (index > 0).then(|| {
                let divider = Divider {
                    path: path.to_vec(),
                    index,
                };
                self.divider(divider, across, look, cx)
            });
            parts = parts.child(
                div()
                    .relative()
                    .flex_grow(part.share)
                    .flex_basis(px(0.))
                    .min_w_0()
                    .min_h_0()
                    .border_color(colors.line)
                    .map(|part| match (across, index) {
                        (true, 0) => part.h_full(),
                        (true, _) => part.h_full().border_l_1(),
                        (false, 0) => part.w_full(),
                        (false, _) => part.w_full().border_t_1(),
                    })
                    .child(self.layout(&part.layout, &inside, panes, look, cx))
                    // Over the edge of the one before it too.
                    .children(divider),
            );
        }
        parts.into_any_element()
    }

    /// What is between two terminals: it is dragged to give one more room,
    /// and two clicks give all those of the split the same.
    fn divider(
        &self,
        divider: Divider,
        across: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = look.colors.accent;
        let name = format!("divider:{:?}:{}", divider.path, divider.index);
        let dragged = divider.clone();
        // Half of it on each side of the line.
        let before = -(DIVIDER_WIDTH / 2.).round();
        div()
            .id(SharedString::from(name.clone()))
            .named(&self.drawn, || name)
            .absolute()
            .occlude()
            .map(|line| {
                if across {
                    let line = line.top_0().left(before).h_full().w(DIVIDER_WIDTH);
                    line.cursor_col_resize()
                } else {
                    let line = line.left_0().top(before).w_full().h(DIVIDER_WIDTH);
                    line.cursor_row_resize()
                }
            })
            .hover(move |style| style.bg(accent.opacity(0.35)))
            .on_drag(dragged, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.even_out(&divider, cx);
                }
            }))
    }

    /// One of the tabs that share the screen.
    fn pane(
        &self,
        tab: &SessionId,
        panes: Panes<'_>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = look.colors;
        let has_keys = panes.focused == Some(tab);
        let (to_select, to_start) = (tab.clone(), tab.clone());
        let stopped = self.session(tab).is_some_and(|tab| tab.stopped);
        let content: AnyElement = match (panes.starting, self.views.get(tab)) {
            (Some(view), _) if has_keys => view.clone().into_any_element(),
            (_, Some(shown)) => shown.view.clone().into_any_element(),
            // In the place of its terminal, until it is started again: a
            // click here does it.
            (_, None) if stopped => div()
                .id(SharedString::from(format!("stopped-{tab}")))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .p(px(16.))
                .text_center()
                .text_color(colors.dim)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_session(to_start.clone(), window, cx);
                }))
                .child(
                    img(self.eyes.small(Eye::Asleep))
                        .flex_shrink_0()
                        .size(SMALL_EYE),
                )
                .child(if has_keys {
                    status::WHEN_STOPPED
                } else {
                    status::WHEN_STOPPED_BESIDE
                })
                .into_any_element(),
            (_, None) => div().size_full().into_any_element(),
        };
        // What its agent proposes is at its top, as wide as it: the
        // terminal has the rest, and only its rows change.
        let proposed = self
            .session(tab)
            .and_then(|tab| self.proposed_by(tab, look, panes.height, cx));
        div()
            .id(SharedString::from(format!("pane-{tab}")))
            .named(&self.drawn, || format!("pane:{tab}"))
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(proposed)
            .child(div().relative().flex_1().min_h_0().child(content))
            // A click there gives it the keys, before its terminal hears of
            // the click.
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.selected() != Some(&to_select) {
                    this.select(to_select.clone(), window, cx);
                }
            }))
            .when(has_keys, |pane| pane.child(focus_mark(colors.accent)))
            .children(self.drop_target(tab, look, cx))
            .into_any_element()
    }

    /// What is laid over the terminal of a tab while something is dragged:
    /// it takes the tab that is dropped there, and shows where it would go.
    /// The terminal hears nothing of what the pointer does meanwhile.
    pub(super) fn drop_target(
        &self,
        tab: &SessionId,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !cx.has_active_drag() {
            return None;
        }
        let accent = look.colors.accent;
        let dropping = self.dropping.as_ref();
        let dropping = dropping.filter(|dropping| dropping.target == *tab);
        let target = tab.clone();
        let there = dropping.map(|dropping| {
            let there = div()
                .bg(accent.opacity(0.2))
                .border_2()
                .border_color(accent.opacity(0.6))
                .rounded(px(4.));
            part_of(dropping.zone, there)
        });
        // The tab that comes in beside it is not on the screen yet: it is
        // named where it will be.
        let beside = dropping.and_then(|dropping| {
            let label = status::label(self.session(dropping.beside.as_ref()?)?).to_owned();
            let name = div()
                .max_w(relative(0.8))
                .px(px(14.))
                .py(px(6.))
                .truncate()
                .rounded(px(6.))
                .border_1()
                .border_color(look.colors.line)
                .bg(look.colors.raised)
                .text_color(look.colors.text)
                .child(SharedString::from(label));
            let rest = div()
                .flex()
                .items_center()
                .justify_center()
                .bg(look.colors.background.opacity(0.75))
                .child(name);
            Some(part_of(dropping.zone.opposite(), rest))
        });
        let layer = div()
            .id(SharedString::from(format!("drop-{tab}")))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    let dragged = event.drag(cx).0.clone();
                    let (terminal, at) = (event.bounds, event.event.position);
                    this.drag_over(&target, &dragged, terminal, at, cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(&dragged.0, window, cx);
            }))
            .children(beside)
            .children(there);
        Some(layer)
    }
}

/// What the terminals that share the screen are drawn from.
#[derive(Clone, Copy)]
struct Panes<'a> {
    /// The tab that is being started, in the place of the one that has the
    /// keys.
    starting: Option<&'a Entity<TerminalView>>,
    /// The tab that has the keys.
    focused: Option<&'a SessionId>,
    /// How high the window is: what a proposal is started with is chosen in
    /// a menu that fits in it.
    height: Pixels,
}

/// Lays something over the part of a terminal a tab that is dropped there
/// would have.
fn part_of(zone: Zone, over: Div) -> Div {
    let over = over.absolute();
    let half = relative(0.5);
    match zone {
        Zone::Left => over.left_0().top_0().h_full().w(half),
        Zone::Right => over.right_0().top_0().h_full().w(half),
        Zone::Above => over.left_0().top_0().w_full().h(half),
        Zone::Below => over.left_0().bottom_0().w_full().h(half),
        Zone::Middle => over.left_0().top_0().size_full(),
    }
}
