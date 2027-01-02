//! What is shown to the right of the list: the terminals, the settings or
//! what has the whole side, and otherwise a page of marble that says why
//! there is no terminal and what can be opened there.

use std::time::Duration;

use gpui::{AnyElement, ClickEvent, Context, Div, SharedString, Window, div, img, prelude::*};

use super::look::{Look, button};
use super::others::Other;
use super::{Selection, Workspace};
use crate::drawn::Named as _;
use crate::marble::{PAGE, marble};
use crate::marks::{Eye, LARGE_EYE};
use crate::menu::{self, Action, Runs};
use crate::places::{self, Place};
use crate::split::Layout;
use crate::status;
use crate::theme::{PAGE_TITLE_SIZE, TITLE_FONT};
use crate::zoom::px;

/// What is being made is said in the place of its terminal from here on:
/// most of the time it is there before.
const LONG_START: Duration = Duration::from_millis(400);

/// The stone of a page, by what the page is of.
fn stone_of(name: &str) -> u32 {
    name.bytes().fold(2, |stone: u32, byte| {
        stone.wrapping_mul(31).wrapping_add(byte.into())
    })
}

impl Workspace {
    /// A page of marble, for when there is no terminal to show. Each has
    /// its own stone, and none that of the list.
    fn page(&self, stone: u32, eye: Eye, content: impl IntoElement, look: Look) -> Div {
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(look.colors.background)
            .child(marble(
                self.page_surface.clone(),
                self.stone.wrapping_add(stone),
                PAGE,
                look.theme,
                Vec::new(),
            ))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .p(px(16.))
                    .when(!look.compact, |page| {
                        page.child(img(self.eyes.large(eye)).flex_shrink_0().size(LARGE_EYE))
                    })
                    .child(content),
            )
    }

    /// What is shown to the right of the list. A tab that is dropped on what
    /// one alone shows shares the screen with it.
    pub(super) fn shown(
        &self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.shown_content(look, window, cx);
        let alone = self
            .selected()
            .filter(|_| !self.is_covered() && !self.shown_page().is_some_and(Layout::is_split));
        let target = alone.and_then(|tab| self.drop_target(tab, look, cx));
        // What its agent proposes, at the top of its terminal.
        let height = window.viewport_size().height;
        let proposed = alone
            .and_then(|tab| self.session(tab))
            .filter(|tab| self.place.holds(tab))
            .and_then(|tab| self.proposed_by(tab, look, height, cx));
        // Over the terminal that is not there yet, which takes what is
        // typed meanwhile.
        let making = match &self.selection {
            Selection::Starting(_, Some(_))
                if !self.is_covered()
                    && self.is_starting(cx)
                    && self.starting_since.elapsed() >= LONG_START =>
            {
                Some(self.making_a_worktree(look))
            }
            _ => None,
        };
        // The terminal has the rest.
        let content = match proposed {
            Some(proposed) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(proposed)
                .child(div().relative().flex_1().min_h_0().child(content))
                .into_any_element(),
            None => content,
        };
        div()
            .named(&self.drawn, || "shown".to_owned())
            .relative()
            .size_full()
            .child(content)
            .children(making)
            .children(target)
            .into_any_element()
    }

    /// The place that is shown when its directory is gone and nothing that
    /// is there to see runs in it.
    fn gone(&self) -> Option<&Place> {
        let nothing_to_see = match &self.selection {
            Selection::Nothing => true,
            Selection::Session(session) => self.session(session).is_some_and(|tab| tab.stopped),
            Selection::Starting(..) => false,
        };
        (nothing_to_see && self.is_missing(&self.place)).then_some(&self.place)
    }

    /// What can be opened in a place that has no tab, one line under the
    /// other. The agents share theirs, and go on under it when they are too
    /// many for it. All share one in a window that is too low for several.
    fn to_open_first(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let mut lines = menu::of_empty_place(&self.place, self.agents_of(&self.place.repository));
        if look.compact {
            lines = vec![lines.concat()];
        }
        let mut index = 0_usize;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w(px(260.))
            .max_w(px(560.))
            // One line has all the room there is, not what its words take.
            .when(look.compact, |lines| lines.w(px(560.)))
            .children(lines.into_iter().map(|line| {
                let buttons: Vec<_> = line
                    .into_iter()
                    .map(|action| {
                        let (words, name) = match &action {
                            Action::NewTab {
                                runs: Runs::Terminal,
                                ..
                            } => ("Open a terminal".to_owned(), "first-terminal".to_owned()),
                            Action::NewWorktree { .. } => {
                                ("New worktree".to_owned(), "first-worktree".to_owned())
                            }
                            // An agent, by its name.
                            _ => (action.label(), format!("first:{}", action.label())),
                        };
                        let main = index == 0;
                        index += 1;
                        button(("open-first", index), words, main, look)
                            .flex_grow(1.)
                            .flex_basis(px(120.))
                            .text_center()
                            .named(&self.drawn, || name)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.choose(action.clone(), window, cx);
                            }))
                    })
                    .collect();
                div().flex().flex_wrap().gap(px(8.)).children(buttons)
            }))
    }

    fn shown_content(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let gone = self.gone();
        let without_marble = if self.in_settings {
            // In the place of the terminal, until the user has chosen.
            Some(if self.others.shown {
                self.computers_page(look, cx)
            } else {
                self.settings_page(look, cx)
            })
        } else if self.decision_shown() {
            self.decision_page(look, window, cx)
        } else if self.home_shown() {
            Some(self.home_page(look, cx))
        } else if self.project_shown().is_some() {
            let page = self.project_page(look, cx);
            self.say_where_conversations_are(true, cx);
            Some(self.with_conversation(page, look, window, cx))
        } else if self.is_side_whole() {
            self.side_page(look, cx)
        } else if gone.is_some() {
            None
        } else {
            self.say_where_conversations_are(false, cx);
            let view = || Some(self.shown_view()?.clone().into_any_element());
            self.shared(look, window.viewport_size().height, cx)
                .or_else(view)
        };
        if let Some(shown) = without_marble {
            // The stone of a page is not kept for the next one.
            self.page_surface
                .update(cx, |surface, _| surface.clear(window));
            return shown;
        }
        let stopped = self
            .selected()
            .and_then(|selected| self.session(selected))
            .filter(|session| session.stopped);
        let content = |title: String, words: String| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .text_center()
                .child(
                    div()
                        .font_family(TITLE_FONT)
                        .text_size(PAGE_TITLE_SIZE)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .max_w(px(560.))
                        .text_color(colors.dim_on_stone)
                        .child(SharedString::from(words)),
                )
        };
        let stone_of_place =
            |place: &Place| stone_of(&places::heading(&place.repository, &place.worktree));
        if let Some(place) = gone {
            let path = self.worktree(place).map_or("", |known| known.path.as_str());
            let heading = self.heading_of(place);
            let content = if place.is_attached() {
                content(
                    format!("{heading} is gone"),
                    format!(
                        "There is nothing at {path} any more. \u{201c}Remove worktree\u{201d}, in \
                         the menu of its line, takes it out of the list. Its branch stays."
                    ),
                )
            } else {
                let repository = place.repository.clone();
                let find = button("find-repository", "Find its new location", true, look)
                    .named(&self.drawn, || "find-repository".to_owned())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.ask_for_location(repository.clone(), window, cx);
                    }));
                content(
                    format!("{heading} is not where it was"),
                    format!(
                        "There is no repository at {path} any more. If its folder was moved, show \
                         where it is now: it keeps its name, its worktrees and its tabs."
                    ),
                )
                .child(find)
            };
            return self
                .page(stone_of_place(place), Eye::Asleep, content, look)
                .into_any_element();
        }
        match stopped {
            // In the place of its terminal, until it is started again: a
            // click anywhere here does it too.
            Some(session) => {
                let stone = stone_of(session.id.as_str());
                let label = status::label(session).to_owned();
                let content = content(label, status::WHEN_STOPPED.to_owned()).child(button(
                    "start-again",
                    "Start it again",
                    true,
                    look,
                ));
                self.page(stone, Eye::Asleep, content, look)
                    .id("stopped-session")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_shown(window, cx);
                    }))
                    .into_any_element()
            }
            None if self.others.is_away(&self.place.repository) => {
                let computer = crate::computers::computer_of(&self.place.repository);
                let computer = computer.unwrap_or_default().to_owned();
                let hung_up = self.others.of(&computer).is_some_and(Other::hung_up);
                let content = if hung_up {
                    content(
                        format!("{computer} hung up"),
                        "It did when it was asked what it has: its Gypaete and this one may \
                             be too far apart to understand each other. Have the same on both, \
                             with \u{201c}gypaete daemon restart\u{201d} after the update, then \
                             click here."
                            .to_owned(),
                    )
                } else {
                    content(
                        format!("{computer} does not answer"),
                        "What is shown of it is as it was when it last answered. It is asked \
                         again when the link hears of it, or when you click here."
                            .to_owned(),
                    )
                };
                let repository = self.place.repository.clone();
                self.page(stone_of_place(&self.place), Eye::Asleep, content, look)
                    .id("away")
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.reach_again(&repository, window, cx);
                    }))
                    .into_any_element()
            }
            None => {
                let place = &self.place;
                let words = if place.is_loose() {
                    "What you open here runs in your home directory."
                } else if place.is_attached() {
                    "What you open here runs in this worktree."
                } else {
                    "A terminal or an agent opened here works in the folder of the repository. A new \
                     worktree is a folder and a branch of its own, to work in parallel."
                };
                let content = content("No tab here".to_owned(), words.to_owned())
                    .child(self.to_open_first(look, cx));
                self.page(stone_of_place(&self.place), Eye::Awake, content, look)
                    .into_any_element()
            }
        }
    }
}
