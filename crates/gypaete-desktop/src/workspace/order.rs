//! The order of the list: a repository is dragged by its name to the place
//! of another, and a worktree by its line to that of another one of its
//! repository. The daemon keeps both orders (ADR 0037 and ADR 0041), so that
//! every window has the same.

use gpui::{
    Context, CursorStyle, Div, DragMoveEvent, InteractiveElement, ParentElement, Pixels, Point,
    SharedString, Stateful, Window, div, point, prelude::*,
};

use super::folded::CELL_GAP;
use super::look::{Dragged, Look};
use super::{Said, Workspace};
use crate::computers::computer_of;
use crate::describe;
use crate::places::{self, Place};
use crate::zoom::{Px, px};

/// How thick the line is that shows where what is dragged goes.
const LINE: Px = Px(2.);
/// Where the line of a worktree begins in the wide list: past what ties it
/// to the main working tree, which tells it from that of a repository.
const PAST_THE_TIE: Px = Px(36.);
/// Where the name of a worktree is from the pointer that drags it in the
/// folded list: past the second square when it is on the first, and as high
/// as they are.
const PAST_THE_SQUARES: Point<Px> = point(Px(40.), Px(-18.));

/// What is being dragged: a worktree or, by its main working tree, a whole
/// repository.
#[derive(Clone, Debug)]
pub(super) struct DraggedPlace(Place);

/// Where what is being dragged would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Landing {
    /// The one whose place it takes: a repository, by its main working tree,
    /// for a repository, and a worktree for a worktree.
    onto: Place,
    /// It comes from below that one, and goes above it.
    above: bool,
}

/// Lets a worktree, or a repository by its main working tree, be dragged by
/// what shows its name.
pub(super) fn dragged_by(
    handle: Stateful<Div>,
    place: Place,
    name: &str,
    look: Look,
) -> Stateful<Div> {
    let label = SharedString::from(name.to_owned());
    let colors = look.colors;
    // The squares of a folded list are smaller than a name, which would hide
    // where it goes: it is beside them.
    let beside = look.folded && place.is_attached();
    handle.on_drag(DraggedPlace(place), move |_, held, _, cx| {
        let label = label.clone();
        let aside = if beside {
            held + PAST_THE_SQUARES.map(Px::on_screen)
        } else {
            Point::default()
        };
        cx.new(|_| Dragged {
            label,
            colors,
            aside,
        })
    })
}

/// What tells a place from those it is ordered among.
fn own_name(place: &Place) -> &str {
    if place.is_attached() {
        &place.worktree
    } else {
        &place.repository
    }
}

/// The line that shows where what is dragged goes, wherever it is.
fn line(look: Look) -> Div {
    div().absolute().rounded(px(1.)).bg(look.colors.accent)
}

impl Workspace {
    /// Lets repositories and worktrees be dropped on the list. What is in it
    /// says where they go.
    pub(super) fn takes_places(list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        list.on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<DraggedPlace>, window, cx| {
                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                if !event.bounds.contains(&event.event.position) {
                    this.would_land(None, cx);
                }
            }),
        )
        .on_drop(cx.listener(|this, dragged: &DraggedPlace, window, cx| {
            this.drop_place(&dragged.0, window, cx);
        }))
    }

    /// Has a repository that is dragged over a part of the list take the
    /// place of `onto`, whatever half of it the pointer is on: a repository
    /// with many worktrees is as quickly passed as another. The line that
    /// shows where it goes is drawn on the parts that have the top and the
    /// bottom of that repository. A worktree has no place in another
    /// repository than its own.
    pub(super) fn gives_its_place<E>(
        &self,
        part: E,
        onto: Option<&str>,
        (top, bottom): (bool, bool),
        look: Look,
        cx: &mut Context<Self>,
    ) -> E
    where
        E: InteractiveElement + ParentElement + Styled,
    {
        let Some(onto) = onto else {
            return part;
        };
        let landing = self.landing.as_ref();
        let onto = Place::new(onto, "");
        let landing = landing.filter(|landing| landing.onto == onto);
        let line = || line(look).left(px(4.)).right(px(4.)).h(LINE);
        let above = landing.filter(|landing| top && landing.above);
        let below = landing.filter(|landing| bottom && !landing.above);
        part.relative()
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedPlace>, _, cx| {
                    let at = event.event.position;
                    if !event.bounds.contains(&at) {
                        return;
                    }
                    let dragged = event.drag(cx).0.clone();
                    if !dragged.is_attached() {
                        this.drag_place_over(&dragged, &onto, at, cx);
                    } else if dragged.repository != onto.repository {
                        this.would_land(None, cx);
                    }
                }),
            )
            .children(above.map(|_| line().top_0()))
            .children(below.map(|_| line().bottom_0()))
    }

    /// Has a worktree that is dragged over a part of the list take the place
    /// of `onto`, when it is of the same repository.
    pub(super) fn gives_its_place_among<E: InteractiveElement>(
        &self,
        part: E,
        onto: Option<Place>,
        cx: &mut Context<Self>,
    ) -> E {
        let Some(onto) = onto else {
            return part;
        };
        part.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<DraggedPlace>, _, cx| {
                let at = event.event.position;
                let dragged = event.drag(cx).0.clone();
                if event.bounds.contains(&at)
                    && dragged.is_attached()
                    && dragged.repository == onto.repository
                {
                    this.drag_place_over(&dragged, &onto, at, cx);
                }
            }),
        )
    }

    /// The line that shows that a worktree would go beside this one: above
    /// or under it in the wide list, and on one side of its square in the
    /// folded one, where they follow each other from left to right.
    pub(super) fn landing_beside(&self, place: &Place, folded: bool, look: Look) -> Option<Div> {
        let landing = self.landing.as_ref();
        let above = landing.filter(|landing| landing.onto == *place)?.above;
        let line = line(look);
        // In the middle of what is between two squares.
        let beside = (CELL_GAP + LINE) / -2.;
        Some(match (folded, above) {
            (false, true) => line.left(PAST_THE_TIE).right(px(8.)).h(LINE).top(px(-2.)),
            (false, false) => line.left(PAST_THE_TIE).right(px(8.)).h(LINE).bottom_0(),
            (true, true) => line.top_0().bottom_0().w(LINE).left(beside),
            (true, false) => line.top_0().bottom_0().w(LINE).right(beside),
        })
    }

    /// Those that `place` is ordered among, by what names each: the
    /// repositories for a repository, and the worktrees of its own for a
    /// worktree.
    /// Each computer keeps the order of what it has: a repository goes among
    /// those of its computer that have a line of their own.
    fn order_around(&self, place: &Place) -> Vec<&str> {
        if place.is_attached() {
            places::attached(&self.worktrees, &place.repository)
        } else {
            let computer = computer_of(&place.repository);
            let mut names = places::repositories(&self.worktrees);
            names.retain(|name| {
                computer_of(name) == computer && !self.others.same.contains_key(*name)
            });
            names
        }
    }

    fn drag_place_over(
        &mut self,
        dragged: &Place,
        onto: &Place,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // What is scrolled out of sight is under something else.
        if !self.bones.list().contains(&at) {
            return;
        }
        let order = self.order_around(dragged);
        let place = |place: &Place| order.iter().position(|known| *known == own_name(place));
        // A worktree among those of its repository, there; a repository
        // among those of its computer.
        let alike = if dragged.is_attached() {
            dragged.repository == onto.repository
        } else {
            computer_of(&dragged.repository) == computer_of(&onto.repository)
        };
        let landing = place(dragged)
            .zip(place(onto))
            .filter(|_| alike)
            .filter(|(from, to)| from != to)
            .map(|(from, to)| Landing {
                onto: onto.clone(),
                above: to < from,
            });
        self.would_land(landing, cx);
    }

    fn would_land(&mut self, landing: Option<Landing>, cx: &mut Context<Self>) {
        self.went_elsewhere |= landing.is_some();
        if self.landing != landing {
            self.landing = landing;
            cx.notify();
        }
    }

    fn drop_place(&mut self, dragged: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Landing { onto, above }) = self.landing.take() else {
            // The pointer moves a little during many clicks, and that is
            // enough for GPUI to have the line dragged: it is a click still.
            let line = self.bones.line(dragged);
            if !self.went_elsewhere
                && line.is_some_and(|line| line.contains(&window.mouse_position()))
            {
                self.visit(dragged.clone(), window, cx);
            }
            return;
        };
        let onto = own_name(&onto);
        let before = if above {
            onto.to_owned()
        } else {
            let order = self.order_around(dragged);
            let after = order.iter().skip_while(|name| **name != onto).nth(1);
            after.map_or_else(String::new, |name| (*name).to_owned())
        };
        self.move_place(dragged.clone(), before, window, cx);
    }

    /// Puts a repository before another one, or a worktree before another one
    /// of its repository, or last when `before` is empty. The list shows it
    /// at once, and the daemon is told away from the UI thread; a refusal is
    /// said, and the list is as the daemon has it.
    fn move_place(
        &mut self,
        moved: Place,
        before: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let name = if moved.is_attached() {
            let name = places::name(&moved, self.worktree(&moved));
            places::reorder_attached(&mut self.worktrees, &moved, &before);
            name
        } else {
            places::reorder(&mut self.worktrees, &moved.repository, &before);
            moved.repository.clone()
        };
        places::arrange(&mut self.sessions, &self.worktrees);
        cx.notify();
        let computer = self.computer_of(&moved.repository);
        let moving = cx.background_spawn(async move {
            if moved.is_attached() {
                daemons.move_worktree(&moved.repository, &moved.worktree, &before)
            } else {
                daemons.move_repository(&moved.repository, &before)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = moving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = done {
                    let refusal = Said::Refusal {
                        what: format!("{name} was not moved"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
                this.list_worktrees_of(computer, window, cx);
            });
        })
        .detach();
    }
}

impl Workspace {
    /// Whether what is dragged would land somewhere if it were let go.
    #[cfg(test)]
    pub(crate) fn would_land_somewhere(&self) -> bool {
        self.landing.is_some()
    }
}
