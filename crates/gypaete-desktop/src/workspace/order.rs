//! The order of the repositories in the list: one is dragged by its name to
//! the place of another. The daemon keeps the order (ADR 0037), so that
//! every window has the same.

use gpui::{
    Context, CursorStyle, Div, DragMoveEvent, InteractiveElement, ParentElement, Pixels, Point,
    SharedString, Stateful, Window, div, prelude::*, px,
};

use super::look::{Dragged, Look};
use super::{Said, Workspace};
use crate::{describe, places};

/// A repository that is being dragged, by its name.
#[derive(Clone, Debug)]
pub(super) struct DraggedRepository(String);

/// Where the repository that is being dragged would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Landing {
    /// The repository whose place it takes.
    onto: String,
    /// It comes from below that one, and goes above it.
    above: bool,
}

/// Lets a repository be dragged by what shows its name.
pub(super) fn dragged_by(handle: Stateful<Div>, repository: &str, look: Look) -> Stateful<Div> {
    let label = SharedString::from(repository.to_owned());
    let colors = look.colors;
    handle.on_drag(
        DraggedRepository(repository.to_owned()),
        move |_, _, _, cx| {
            let label = label.clone();
            cx.new(|_| Dragged { label, colors })
        },
    )
}

impl Workspace {
    /// Lets repositories be dropped on the list. What is in it says where
    /// they go.
    pub(super) fn takes_repositories(list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        list.on_drag_move(cx.listener(
            |this, event: &DragMoveEvent<DraggedRepository>, window, cx| {
                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                if !event.bounds.contains(&event.event.position) {
                    this.would_land(None, cx);
                }
            },
        ))
        .on_drop(
            cx.listener(|this, dragged: &DraggedRepository, window, cx| {
                this.drop_repository(dragged, window, cx);
            }),
        )
    }

    /// Has a repository that is dragged over a part of the list take the
    /// place of `onto`, whatever half of it the pointer is on: a repository
    /// with many worktrees is as quickly passed as another. The line that
    /// shows where it goes is drawn on the parts that have the top and the
    /// bottom of that repository.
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
        let landing = landing.filter(|landing| landing.onto == onto);
        let line = || {
            div()
                .absolute()
                .left(px(4.))
                .right(px(4.))
                .h(px(2.))
                .rounded(px(1.))
                .bg(look.colors.accent)
        };
        let above = landing.filter(|landing| top && landing.above);
        let below = landing.filter(|landing| bottom && !landing.above);
        let onto = onto.to_owned();
        part.relative()
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedRepository>, _, cx| {
                    let at = event.event.position;
                    if event.bounds.contains(&at) {
                        let dragged = event.drag(cx).0.clone();
                        this.drag_repository_over(&dragged, &onto, at, cx);
                    }
                },
            ))
            .children(above.map(|_| line().top_0()))
            .children(below.map(|_| line().bottom_0()))
    }

    fn drag_repository_over(
        &mut self,
        dragged: &str,
        onto: &str,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // What is scrolled out of sight is under something else.
        if !self.bones.list().contains(&at) {
            return;
        }
        let order = places::repositories(&self.worktrees);
        let place = |name: &str| order.iter().position(|known| *known == name);
        let landing = place(dragged)
            .zip(place(onto))
            .filter(|(from, to)| from != to)
            .map(|(from, to)| Landing {
                onto: onto.to_owned(),
                above: to < from,
            });
        self.would_land(landing, cx);
    }

    fn would_land(&mut self, landing: Option<Landing>, cx: &mut Context<Self>) {
        if self.landing != landing {
            self.landing = landing;
            cx.notify();
        }
    }

    fn drop_repository(
        &mut self,
        dragged: &DraggedRepository,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Landing { onto, above }) = self.landing.take() else {
            return;
        };
        let before = if above {
            onto
        } else {
            let order = places::repositories(&self.worktrees);
            let after = order.iter().skip_while(|name| **name != onto).nth(1);
            after.map_or_else(String::new, |name| (*name).to_owned())
        };
        self.move_repository(dragged.0.clone(), before, window, cx);
    }

    /// Puts a repository before another one, or last when `before` is empty.
    /// The list shows it at once, and the daemon is told away from the UI
    /// thread; a refusal is said, and the list is as the daemon has it.
    fn move_repository(
        &mut self,
        repository: String,
        before: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        places::reorder(&mut self.worktrees, &repository, &before);
        places::arrange(&mut self.sessions, &self.worktrees);
        cx.notify();
        let name = repository.clone();
        let moving = cx.background_spawn(async move { client.move_repository(&name, &before) });
        cx.spawn_in(window, async move |this, cx| {
            let moved = moving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = moved {
                    let refusal = Said::Refusal {
                        what: format!("{repository} was not moved"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
                this.list_worktrees(window, cx);
            });
        })
        .detach();
    }
}
