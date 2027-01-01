//! The pages of a place, and the terminals that share one (ADR 0063): how
//! they are laid out, where a tab or a terminal that is dragged onto them
//! goes, what is between them, and the bar each one is held by.

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, DragMoveEvent, EmptyView, Entity, MouseButton,
    MouseDownEvent, Pixels, Point, SharedString, Size, Window, canvas, div, img, prelude::*,
    relative,
};
use gypaete_client::{SessionId, SessionInfo};

use super::look::{DIVIDER_WIDTH, Dragged, Look, focus_mark, small_said};
use super::{Selection, Workspace};
use crate::drawn::Named as _;
use crate::marks::{Eye, MARK, SMALL_EYE};
use crate::split::{Axis, Layout, Zone};
use crate::terminal_view::TerminalView;
use crate::voices::Voices;
use crate::zoom::{Px, px};
use crate::{menu, places, status};

/// The least room a terminal is given by moving what is next to it.
const LEAST_PANE: Px = Px(90.);
/// How high the bar of a terminal that shares its page is.
pub(super) const BAR: Px = Px(22.);
/// A page where one of its terminals would have fewer columns or rows than
/// these shows the one that has the keys alone, until there is room again.
const LEAST_COLUMNS: f32 = 20.;
const LEAST_ROWS: f32 = 5.;

/// What is being dragged: the tab of a page, which brings all of its
/// terminals, or the bar of one of them.
#[derive(Clone, Debug)]
pub(crate) struct DraggedTab {
    /// The terminal of the bar, or that of the page that has the keys
    /// there.
    pub(super) tab: SessionId,
    /// All of its page, from its tab.
    pub(super) whole: bool,
}

/// What is between two terminals, while it is dragged: the parts that lead
/// to the split it is in, and which part of that split it is before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Divider {
    path: Vec<usize>,
    index: usize,
}

/// Where what is being dragged would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Dropping {
    /// The tab of the terminal it is over.
    target: SessionId,
    zone: Zone,
    /// When that terminal is alone on the page that is dragged: the tab of
    /// the page that comes to share its room.
    beside: Option<SessionId>,
}

/// The tab of the terminal that is being started beside another, while it
/// has none: no session is called so.
fn starting() -> SessionId {
    SessionId::new("")
}

impl Workspace {
    /// The page that is shown: that of the tab that has the keys, or that
    /// of the terminal a new one is being started beside.
    pub(crate) fn shown_page(&self) -> Option<&Layout> {
        match &self.selection {
            Selection::Session(session) => self.pages.page_of(session),
            Selection::Starting(_, None) => {
                let (beside, _) = self.starting_beside.as_ref()?;
                self.pages.page_of(beside)
            }
            Selection::Starting(_, Some(_)) | Selection::Nothing => None,
        }
    }

    /// The terminals of the page that is shown, from left to right and from
    /// top to bottom, when it holds several. None when it holds one.
    pub(crate) fn panes(&self) -> Vec<&SessionInfo> {
        match self.shown_page() {
            Some(page) if page.is_split() => self.sessions_of_page(page),
            _ => Vec::new(),
        }
    }

    /// The sessions of the terminals of a page, in their order.
    pub(super) fn sessions_of_page(&self, page: &Layout) -> Vec<&SessionInfo> {
        let tabs = page.tabs().into_iter();
        tabs.filter_map(|tab| self.session(tab)).collect()
    }

    /// The terminal of a page that has the keys there: the one that was
    /// looked at last, or else its first.
    pub(super) fn focus_of<'a>(&'a self, page: &'a Layout) -> Option<&'a SessionId> {
        let mut looked_at = self.looked_at.iter().rev();
        looked_at
            .find(|tab| page.holds(tab))
            .or_else(|| page.tabs().first().copied())
    }

    /// Makes the pages say what the sessions are.
    pub(super) fn tidy_pages(&mut self) {
        self.pages.tidy(&self.sessions);
    }

    /// The page that comes to share the room when the tab of a page that
    /// holds one terminal is dropped on a side of it: the one looked at
    /// before, or else the nearest.
    fn to_share_with(&self, dragged: &SessionId) -> Option<SessionId> {
        let page = self
            .pages
            .page_of(dragged)
            .filter(|page| !page.is_split())?;
        let tabs: Vec<&SessionId> = self.tabs().map(|tab| &tab.id).collect();
        places::to_share_with(dragged, &tabs, &self.looked_at, |tab| page.holds(tab))
    }

    /// Takes note of where what is dragged is, over the terminal of
    /// `target`: what it would do there is shown. A page goes nowhere on
    /// itself, unless it holds one terminal and there is another page to
    /// leave the rest to.
    fn drag_over(
        &mut self,
        target: &SessionId,
        dragged: &DraggedTab,
        terminal: Bounds<Pixels>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dropping = if terminal.contains(&at) {
            let zone = Zone::at(terminal, at);
            let same_page = self
                .pages
                .page_of(&dragged.tab)
                .is_some_and(|page| page.holds(target));
            let beside = if dragged.whole && same_page {
                self.to_share_with(&dragged.tab)
            } else {
                None
            };
            let goes_there = if dragged.whole {
                !same_page || beside.is_some()
            } else {
                *target != dragged.tab
            };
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

    /// Puts what is dropped on the side of the terminal it is over: a page
    /// all of it, a terminal by its bar alone. The tab of a page alone on
    /// it, dropped on a side of its own terminal, leaves the rest to the
    /// page that was looked at before. What was dragged has the keys.
    fn drop_tab(&mut self, dragged: &DraggedTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dropping) = self.dropping.take() else {
            return;
        };
        let Dropping {
            target,
            zone,
            beside,
        } = dropping;
        let here = |id: &SessionId| self.session(id).is_some_and(|tab| self.place.holds(tab));
        if !here(&dragged.tab) || !here(&target) || !beside.as_ref().is_none_or(here) {
            return;
        }
        match beside {
            Some(beside) => self.pages.put_page(&beside, &target, zone.opposite()),
            None if dragged.whole => self.pages.put_page(&dragged.tab, &target, zone),
            None => self.pages.put_tab(&dragged.tab, &target, zone),
        }
        self.select(dragged.tab.clone(), window, cx);
    }

    /// The page that is shown, to change it where it is.
    fn shown_page_mut(&mut self) -> Option<&mut Layout> {
        let selected = self.selected()?.clone();
        self.pages.page_of_mut(&selected)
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
        // Not so far that a terminal has too little room for its page to
        // show all of them.
        let cell = self.shown_page().and_then(|page| self.cell_of(page, cx));
        let layout = self.shown_page_mut();
        let Some(shared) = layout.and_then(|layout| layout.split_at(&divider.path)) else {
            return;
        };
        let (at, length, least) = match (shared.axis, cell) {
            (Axis::Across, cell) => (
                at.x - split.origin.x,
                split.size.width,
                cell.map_or(0., |(width, _)| width * (LEAST_COLUMNS + 0.5)),
            ),
            (Axis::Down, cell) => (
                at.y - split.origin.y,
                split.size.height,
                cell.map_or(0., |(_, height)| {
                    height * (LEAST_ROWS + 0.5) + BAR.on_screen().as_f32()
                }),
            ),
        };
        let least = gpui::px(least).max(LEAST_PANE.on_screen());
        shared.move_divider(divider.index, at / length, least / length);
        cx.notify();
    }

    /// Gives the terminals of the split a divider is in the same room.
    fn even_out(&mut self, divider: &Divider, cx: &mut Context<Self>) {
        let layout = self.shown_page_mut();
        if let Some(split) = layout.and_then(|layout| layout.split_at(&divider.path)) {
            split.even();
            cx.notify();
        }
    }

    /// The terminals of the page that is shown, each where it was put, when
    /// it holds several: the one that has the keys is marked. While one is
    /// being started beside another, it is shown where it will be. `None`
    /// when the page holds one terminal.
    pub(super) fn shared(
        &self,
        look: Look,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let starting_id = starting();
        let (page, starting_view, focused) = match &self.selection {
            Selection::Session(session) => {
                let page = self.pages.page_of(session).filter(|page| page.is_split())?;
                (page.clone(), None, session.clone())
            }
            Selection::Starting(shown, None) => {
                let (beside, zone) = self.starting_beside.as_ref()?;
                let mut page = self.pages.page_of(beside)?.clone();
                page.put_beside(beside, *zone, Layout::Tab(starting_id.clone()));
                (page, Some(&shown.view), starting_id)
            }
            Selection::Starting(_, Some(_)) | Selection::Nothing => return None,
        };
        let panes = Panes {
            starting: starting_view,
            focused: Some(&focused),
            height,
        };
        // Where the page is drawn, for the next frame to know whether its
        // terminals have room enough.
        let room = self.page_room.clone();
        let measure = canvas(
            move |bounds, window, _| {
                if room.get() != bounds.size {
                    room.set(bounds.size);
                    window.refresh();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let inside = if self.is_cramped(&page, cx) {
            self.cramped(&page, panes, look, cx)
        } else {
            self.layout(&page, &[], panes, look, cx)
        };
        Some(
            div()
                .relative()
                .size_full()
                .child(measure)
                .child(inside)
                .into_any_element(),
        )
    }

    /// Whether one of the terminals of a page would have too little room
    /// where the page is drawn.
    fn is_cramped(&self, page: &Layout, cx: &Context<Self>) -> bool {
        let Size { width, height } = self.page_room.get();
        if width <= px(0.) || height <= px(0.) {
            return false;
        }
        let Some((cell_width, cell_height)) = self.cell_of(page, cx) else {
            return false;
        };
        page.rooms().into_iter().any(|(_, room)| {
            let columns = room.width * width.as_f32() / cell_width;
            let rows = (room.height * height.as_f32() - BAR.on_screen().as_f32()) / cell_height;
            columns < LEAST_COLUMNS || rows < LEAST_ROWS
        })
    }

    /// How wide and how high a cell of the terminals of a page is, once one
    /// of them was drawn.
    fn cell_of(&self, page: &Layout, cx: &Context<Self>) -> Option<(f32, f32)> {
        page.tabs().into_iter().find_map(|tab| {
            let shown = self.views.get(tab)?;
            let (width, height) = shown.view.read(cx).cell_pixels()?;
            Some((f32::from(width), f32::from(height)))
        })
    }

    /// A page whose terminals have too little room: the one that has the
    /// keys alone, under the bars of all of them in one row.
    fn cramped(
        &self,
        page: &Layout,
        panes: Panes<'_>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bars = page
            .tabs()
            .into_iter()
            .map(|tab| {
                self.bar(tab, panes.focused == Some(tab), look, cx)
                    .flex_1()
                    .min_w_0()
            })
            .collect::<Vec<_>>();
        let shown = panes
            .focused
            .map(|focused| self.pane(focused, false, panes, look, cx));
        div()
            .named(&self.drawn, || "cramped".to_owned())
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .border_b_1()
                    .border_color(look.colors.line)
                    .children(bars),
            )
            .child(div().relative().flex_1().min_h_0().children(shown))
            .into_any_element()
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
            Layout::Tab(tab) => return self.pane(tab, true, panes, look, cx),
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

    /// What a terminal that shares its page is held by: its mark, its name
    /// and a grip. Dragged, it goes where it is dropped: on a side of
    /// another terminal, onto a tab, or into the strip as a page of its
    /// own. Its menu does the last too, or closes it.
    fn bar(
        &self,
        tab: &SessionId,
        has_keys: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let colors = look.colors;
        let session = self.session(tab);
        let label: SharedString = match session {
            Some(session) => status::label_without_sign(session).to_owned().into(),
            None => "starting…".into(),
        };
        let mark = session.map(|session| self.mark_of_tab(session));
        let text = if has_keys { colors.text } else { colors.dim };
        let grip = div()
            .flex_shrink_0()
            .flex()
            .gap(px(2.))
            .children((0..2).map(|_| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children((0..3).map(|_| div().size(px(2.)).rounded_full().bg(colors.dim)))
            }));
        let mut bar = div()
            .id(SharedString::from(format!("bar-{tab}")))
            .named(&self.drawn, || format!("bar:{tab}"))
            .h(BAR)
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_b_1()
            .border_color(colors.line)
            .bg(if has_keys {
                colors.raised
            } else {
                colors.background
            })
            .text_color(text)
            .children(mark.map(|mark| {
                div()
                    .flex_shrink_0()
                    .child(self.sized_mark(MARK * 0.75, mark, text, look))
            }))
            .child(
                small_said(Voices::theirs(label.clone()))
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(grip);
        if session.is_some() {
            let to_select = tab.clone();
            let actions = session.and_then(|session| self.to_switch(session));
            let actions: Vec<_> = actions.into_iter().chain(menu::of_bar(tab)).collect();
            let dragged = DraggedTab {
                tab: tab.clone(),
                whole: false,
            };
            bar = bar
                .cursor_grab()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(to_select.clone(), window, cx);
                }))
                .on_drag(dragged, move |_, _, _, cx| {
                    let label = label.clone();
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
                );
        }
        bar
    }

    /// One of the terminals that share a page, under its bar, or alone
    /// where the page has too little room for all of them.
    fn pane(
        &self,
        tab: &SessionId,
        with_bar: bool,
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
        let bar = with_bar.then(|| self.bar(tab, has_keys, look, cx));
        let is_starting = *tab == starting();
        div()
            .id(SharedString::from(format!("pane-{tab}")))
            .named(&self.drawn, || format!("pane:{tab}"))
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(bar)
            .children(proposed)
            .child(div().relative().flex_1().min_h_0().child(content))
            // A click there gives it the keys, before its terminal hears of
            // the click.
            .when(!is_starting, |pane| {
                pane.capture_any_mouse_down(cx.listener(
                    move |this, _: &MouseDownEvent, window, cx| {
                        if this.selected() != Some(&to_select) {
                            this.select(to_select.clone(), window, cx);
                        }
                    },
                ))
            })
            .when(has_keys, |pane| pane.child(focus_mark(colors.accent)))
            .children(
                (!is_starting)
                    .then(|| self.drop_target(tab, look, cx))
                    .flatten(),
            )
            .into_any_element()
    }

    /// What is laid over the terminal of a tab while something is dragged:
    /// it takes what is dropped there, and shows where it would go. The
    /// terminal hears nothing of what the pointer does meanwhile.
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
        // The page that comes in beside it is not on the screen yet: it is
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
                    let dragged = event.drag(cx).clone();
                    let (terminal, at) = (event.bounds, event.event.position);
                    this.drag_over(&target, &dragged, terminal, at, cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged, window, cx);
            }))
            .children(beside)
            .children(there);
        Some(layer)
    }
}

/// What the terminals that share the screen are drawn from.
#[derive(Clone, Copy)]
struct Panes<'a> {
    /// The terminal that is being started, where it will be.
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
    }
}
