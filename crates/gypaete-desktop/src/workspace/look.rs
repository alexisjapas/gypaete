//! How the window is drawn: the list on marble, the tabs of the place that
//! is shown over their terminals, and what is asked over all of it.
//!
//! What a click does is in the parent module. Here is where things are,
//! and how they give way when the window is small.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, MouseButton,
    MouseDownEvent, Pixels, SharedString, Stateful, Window, anchored, deferred, div, img,
    prelude::*, px, relative,
};
use gypaete_client::{AgentInfo, SessionInfo, Status};

use super::{DaemonBuild, Said, Selection, WINDOW_TITLE, Workspace};
use crate::drawn::Named as _;
use crate::marble::{LIST, PAGE, marble};
use crate::marks::{self, Eye, LARGE_EYE, SMALL_EYE};
use crate::menu::{self, Runs};
use crate::places::{self, Line, Place, Row};
use crate::status::{self, Mark};
use crate::task_prompt::{self, RenamePrompt, Renamed, TaskPrompt, Unfinished};
use crate::theme::{self, Colors, TEXT_FONT, TITLE_FONT, Theme};

const TEXT_SIZE: Pixels = px(15.);
/// What a session says of itself, under its name.
const SMALL_TEXT_SIZE: Pixels = px(13.);
const HEADING_SIZE: Pixels = px(16.);
const TITLE_SIZE: Pixels = px(21.);

/// The height of what is above the list and above the terminal: their lower
/// edges are one line.
const HEADER_HEIGHT: Pixels = px(54.);
/// A window that is less high than this keeps its room for the list and the
/// terminal: its name is not above the list, and the tabs are less high.
const COMPACT_HEIGHT: Pixels = px(360.);
const COMPACT_TABS_HEIGHT: Pixels = px(32.);
/// The widest a tab gets: the title a program sets can be long.
const TAB_WIDTH: Pixels = px(210.);
/// As wide as what is asked can be.
const DIALOG_WIDTH: Pixels = px(460.);
/// How many characters of what is typed for a task fit there.
const PROMPT_CHARACTERS: usize = 44;

/// How wide the list is in a window of this width: wide enough for what an
/// agent waits for to be read without opening its session, and never at the
/// expense of the terminal.
fn list_width(window: Pixels) -> Pixels {
    (window * 0.28).clamp(px(200.), px(292.)).round()
}

/// What every part of the window is drawn with.
#[derive(Clone, Copy)]
struct Look {
    theme: Theme,
    colors: Colors,
    compact: bool,
}

/// What the window asks, or says, once it is put in words.
struct Question {
    title: String,
    text: String,
    /// What is done if the user agrees. Nothing for what is only said.
    agree: Option<&'static str>,
    refuse: &'static str,
}

/// A button. `main` is the one Enter stands for.
fn button(id: impl Into<ElementId>, words: &'static str, main: bool, look: Look) -> Stateful<Div> {
    let colors = look.colors;
    let button = div()
        .id(id)
        .flex_shrink_0()
        .px(px(14.))
        .py(px(5.))
        .rounded(px(6.))
        .border_1()
        .cursor_pointer()
        .child(words);
    if main {
        button
            .bg(colors.accent)
            .border_color(colors.accent)
            .text_color(colors.on_accent)
            .hover(move |style| style.bg(colors.accent.opacity(0.88)))
    } else {
        button
            .bg(colors.raised)
            .border_color(colors.line)
            .text_color(colors.text)
            .hover(move |style| style.border_color(colors.accent))
    }
}

/// Words that are said besides others.
fn small(words: impl Into<SharedString>) -> Div {
    div().text_size(SMALL_TEXT_SIZE).child(words.into())
}

/// The button that starts something where it is.
fn plus(id: impl Into<ElementId>, look: Look) -> Stateful<Div> {
    let colors = look.colors;
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .font_family(TEXT_FONT)
        .text_size(px(18.))
        .cursor_pointer()
        .hover(move |style| style.bg(colors.accent).text_color(colors.on_accent))
        .child("+")
}

/// What ties a worktree to the main working tree above it, as `tree` draws
/// it: a line that comes down to the middle of its name, and goes on to the
/// next one if there is one.
fn tie(last: bool, color: Hsla) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .ml(px(16.))
        .w(px(12.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_shrink_0()
                .h(px(15.))
                .border_l_1()
                .border_b_1()
                .border_color(color),
        )
        .child(
            div()
                .flex_1()
                .when(!last, |below| below.border_l_1().border_color(color)),
        )
}

/// What marks the tab that has the keys: a line along the top of it and,
/// among several that are side by side, of its terminal. Laid over what it
/// is the child of, which has to be `relative`.
fn focus_mark(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(2.))
        .bg(color)
}

/// The stone of a page, by what the page is of.
fn stone_of(name: &str) -> u32 {
    name.bytes().fold(2, |stone: u32, byte| {
        stone.wrapping_mul(31).wrapping_add(byte.into())
    })
}

fn mark_color(mark: Mark, colors: &Colors, otherwise: Hsla) -> Hsla {
    match mark {
        Mark::Waiting => colors.gold,
        Mark::Working => colors.working,
        Mark::Done => colors.done,
        Mark::Failed => colors.failed,
        Mark::Program | Mark::Idle | Mark::Ended | Mark::Stopped => otherwise,
    }
}

impl Workspace {
    // ---------------------------------------------------------------- List

    /// The name of the window, with the eye that says at a glance how much
    /// goes on and whether an agent waits, and how many do.
    fn brand(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let with = |status: Status| {
            self.sessions
                .iter()
                .filter(|session| !session.stopped && session.exit.is_none())
                .filter(move |session| session.status == status)
        };
        let waiting: Vec<_> = with(Status::Waiting)
            .map(|session| session.id.clone())
            .collect();
        let eye = if self.client.is_none() {
            Eye::Asleep
        } else {
            Eye::open(waiting.len(), with(Status::Working).count())
        };
        // The one after what is shown: clicking again goes through them.
        let next = self
            .selected()
            .and_then(|selected| waiting.iter().position(|session| session == selected))
            .map_or(0, |at| (at + 1) % waiting.len());
        let pill = waiting.get(next).cloned().map(|session| {
            div()
                .id("waiting")
                .named(&self.drawn, || "waiting".to_owned())
                .flex_shrink_0()
                .px(px(10.))
                .py(px(3.))
                .rounded_full()
                .bg(colors.gold)
                .text_color(colors.on_gold)
                .text_size(SMALL_TEXT_SIZE)
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .hover(move |style| style.bg(colors.gold.opacity(0.85)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(session.clone(), window, cx);
                }))
                .child(SharedString::from(format!("{} waiting", waiting.len())))
        });
        div()
            .h(HEADER_HEIGHT)
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(14.))
            .pr(px(12.))
            .child(img(self.eyes.small(eye)).flex_shrink_0().size(SMALL_EYE))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(px(22.))
                    .child(WINDOW_TITLE),
            )
            .children(pill)
    }

    /// The list: the place of what is in no repository, then every
    /// repository with its working trees under its name.
    fn list(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let mut list = div()
            .id("places")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pt(if look.compact { px(6.) } else { px(2.) })
            .pb(px(8.));
        let rows = places::rows(&self.sessions, &self.worktrees);
        for (index, row) in rows.into_iter().enumerate() {
            let line = match row {
                // What is in no repository: a place like the others, which
                // is always there.
                Row::Terminals => {
                    let line = Line {
                        place: Place::default(),
                        listed: None,
                        last: true,
                    };
                    self.place_row(index, &line, look, cx).into_any_element()
                }
                Row::Separator => div()
                    .flex_shrink_0()
                    .mx(px(18.))
                    .mt(px(8.))
                    .border_t_1()
                    .border_color(colors.line_on_stone)
                    .into_any_element(),
                Row::Repository { name, listed } => self
                    .repository_row(index, name, listed, look, cx)
                    .into_any_element(),
                Row::Worktree(line) => self.place_row(index, &line, look, cx).into_any_element(),
            };
            list = list.child(line);
        }
        list
    }

    /// The name of a repository, above its working trees. A worktree is
    /// made from here: what ends something is only in the menu of a right
    /// click, where a stray click does not reach it.
    fn repository_row(
        &self,
        index: usize,
        name: String,
        listed: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let line = div()
            .named(&self.drawn, || format!("repository:{name}"))
            // The list scrolls when it is too long: its lines are not
            // squeezed.
            .flex_shrink_0()
            .flex()
            .items_center()
            .pl(px(18.))
            .pr(px(14.))
            .pt(px(10.))
            .pb(px(3.))
            .font_family(TITLE_FONT)
            .text_size(HEADING_SIZE)
            .text_color(look.colors.title_on_stone)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name.clone())),
            );
        if !listed {
            return line;
        }
        let actions = menu::of_repository(&name, &self.agents);
        let new = menu::new_worktree(&name, &self.agents);
        line.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_menu(event.position, actions.clone(), window, cx);
            }),
        )
        .child(
            plus(("new-worktree", index), look)
                .named(&self.drawn, || format!("new-worktree:{name}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.choose(new.clone(), window, cx);
                })),
        )
    }

    /// The line of a place: what ties a worktree to the main working tree
    /// of its repository, its name, what its tabs say together, and how
    /// many they are when there are several. The one that is shown and
    /// those where an agent waits stand out from the stone.
    fn place_row(
        &self,
        index: usize,
        line: &Line,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let place = &line.place;
        let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
        let mut name = if place.is_loose() {
            "Terminals".to_owned()
        } else {
            places::name(place, worktree)
        };
        if worktree.is_some_and(|worktree| worktree.missing) {
            name.push_str(" (missing)");
        }
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let mark = status::mark_of_place(&tabs);
        let selected = self.place == *place;
        let waiting = mark == Some(Mark::Waiting);

        // What is said besides, and the mark of what has no color.
        let (background, border, text, dim) = match (selected, waiting) {
            (true, _) => (
                Some(colors.accent),
                colors.accent,
                colors.on_accent,
                colors.dim_on_accent,
            ),
            (false, true) => (
                Some(colors.wash),
                colors.wash_line,
                colors.text,
                colors.gold_text,
            ),
            (false, false) => (
                None,
                colors.accent.opacity(0.),
                colors.text,
                colors.dim_on_stone,
            ),
        };
        // The mark is in the middle of the first line, whatever follows. A
        // place without a tab has a ring in its place: the names are in one
        // column.
        let mark = match mark {
            Some(mark) => {
                let color = match mark {
                    // The eye keeps its gold wherever it is.
                    Mark::Waiting => colors.gold,
                    _ if selected => colors.on_accent,
                    _ => mark_color(mark, &colors, dim),
                };
                div()
                    .flex_shrink_0()
                    .pt(px(2.))
                    .child(marks::mark(mark, color, colors.on_gold))
            }
            None => div().flex_shrink_0().p(px(5.)).pt(px(7.)).child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .border_1()
                    .border_color(dim),
            ),
        };
        let mut words = div().flex_1().min_w_0().flex().flex_col().child(
            div()
                .truncate()
                .when(selected || waiting, |name| {
                    name.font_weight(FontWeight::BOLD)
                })
                .child(SharedString::from(name)),
        );
        if let Some(badge) = status::of_place(tabs.iter().copied()) {
            words = words.child(
                small(badge.text)
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_color(dim),
            );
        }

        let actions = match worktree {
            Some(worktree) => menu::of_worktree(worktree, &self.agents),
            None => menu::to_start(place, &self.agents),
        };
        let to_show = place.clone();
        // Nothing runs there: it stands back from where something does.
        let runs = tabs.iter().any(|tab| !tab.stopped);
        let row = div()
            .id(("place", index))
            .named(&self.drawn, || {
                format!("place:{}/{}", place.repository, place.worktree)
            })
            .flex_1()
            .min_w_0()
            .mb(px(2.))
            .flex()
            .items_start()
            .gap(px(9.))
            .px(px(9.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .when_some(background, |row, background| row.bg(background))
            .text_color(if runs || selected { text } else { dim })
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(move |style| style.border_color(colors.accent.opacity(0.45)))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select_place(to_show.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, actions.clone(), window, cx);
                }),
            )
            .child(mark)
            .child(words)
            .when(tabs.len() > 1, |row| {
                row.child(
                    small(tabs.len().to_string())
                        .flex_shrink_0()
                        .text_color(dim),
                )
            })
            // A terminal outside of the repositories is opened from its
            // line.
            .when(place.is_loose(), |row| {
                row.child(
                    plus("new-terminal", look)
                        .named(&self.drawn, || "new-terminal".to_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            // The line under the button is not what was
                            // clicked.
                            cx.stop_propagation();
                            this.open_tab(&Place::default(), &Runs::Terminal, window, cx);
                        })),
                )
            });
        div()
            .flex_shrink_0()
            .flex()
            .px(px(8.))
            .when(place.is_attached(), |line_of_place| {
                line_of_place.child(tie(line.last, colors.title_on_stone))
            })
            .child(row)
    }

    /// What is under the list: what adds to it, what changes the theme and,
    /// only when there is something to say, that the daemon is not the one
    /// this window would have started.
    fn footer(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let build = match self.daemon {
            DaemonBuild::Same => None,
            DaemonBuild::Successor => Some(
                div()
                    .child(small("This build of Gypaete was replaced."))
                    .child(small("Close this window and open Gypaete again.")),
            ),
            DaemonBuild::Other => Some(
                div()
                    .child(small(
                        "The daemon is another build of Gypaete than this window.",
                    ))
                    .child(
                        div()
                            .id("restart-daemon")
                            .cursor_pointer()
                            .text_color(colors.title_on_stone)
                            .hover(move |style| style.text_color(colors.text))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.restart_daemon(window, cx);
                            }))
                            .child("Restart the daemon"),
                    )
                    .child(small("Its sessions keep running.")),
            ),
        };
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pl(px(18.))
            .pr(px(12.))
            .py(if look.compact { px(4.) } else { px(10.) })
            .border_t_1()
            .border_color(colors.line_on_stone)
            .text_color(colors.dim_on_stone)
            .children(build)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("add-repository")
                            .named(&self.drawn, || "add-repository".to_owned())
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .hover(move |style| style.text_color(colors.title_on_stone))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.ask_for_repository(window, cx);
                            }))
                            .child("+ Add a repository"),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("choose-agents")
                            .named(&self.drawn, || "choose-agents".to_owned())
                            .flex_shrink_0()
                            .cursor_pointer()
                            .hover(move |style| style.text_color(colors.title_on_stone))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.choose_agents(window, cx);
                            }))
                            .child("Agents…"),
                    )
                    .child(
                        div()
                            .id("theme")
                            .flex_shrink_0()
                            .p(px(3.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(move |style| style.bg(colors.accent.opacity(0.18)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.switch_theme(cx);
                            }))
                            .child(marks::sign(look.theme, colors.dim_on_stone)),
                    ),
            )
    }

    // ---------------------------------------------------------------- Main

    /// What is above the terminal: where the tabs are, the tabs of that
    /// place, and what opens another. It is there before a session is, so
    /// that the terminal has its size from the start.
    fn tab_bar(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let making = match &self.selection {
            Selection::Starting(_, making) => making.as_deref(),
            _ => None,
        };
        let place = &self.place;
        // A worktree is told from the main working tree of its repository
        // by more than its name: nothing done there touches the main one.
        let (label, attached) = match making {
            Some(repository) => (format!("{repository} › new worktree"), true),
            None if place.is_loose() => ("Terminals".to_owned(), false),
            None => (self.place_label(place), place.is_attached()),
        };
        let heading = div()
            .flex_shrink_0()
            .max_w(relative(0.45))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(18.))
            .pr(px(16.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(if look.compact { HEADING_SIZE } else { px(19.) })
                    .child(SharedString::from(label)),
            )
            .when(attached, |heading| {
                heading.child(
                    small("worktree")
                        .flex_shrink_0()
                        .px(px(8.))
                        .rounded_full()
                        .border_1()
                        .border_color(colors.title_on_stone)
                        .text_color(colors.title_on_stone),
                )
            });
        // A part of the bar, set apart from the one before it.
        let part = || {
            div()
                .flex()
                .items_center()
                .px(px(14.))
                .border_l_1()
                .border_color(colors.line)
        };

        let selected = self.selected();
        // A worktree that is being made has no tab but the one that starts.
        let tabs: Vec<&SessionInfo> = match making {
            Some(_) => Vec::new(),
            None => self.tabs().collect(),
        };
        let panes = self.panes();
        let mut bar = div()
            .id("tabs")
            .flex_shrink_0()
            .h(if look.compact {
                COMPACT_TABS_HEIGHT
            } else {
                HEADER_HEIGHT
            })
            .flex()
            .bg(colors.raised)
            .border_b_1()
            .border_color(colors.line)
            .child(heading);
        for (index, tab) in tabs.iter().enumerate() {
            let mark = status::mark(tab);
            let to_open = tab.id.clone();
            let is_selected = selected == Some(&tab.id);
            let on_screen = is_selected || panes.iter().any(|pane| pane.id == tab.id);
            let actions = menu::of_tab(&tab.id, on_screen, !panes.is_empty());
            bar = bar.child(
                part()
                    .id(("tab", index))
                    .named(&self.drawn, || format!("tab:{}", tab.id))
                    .relative()
                    .min_w_0()
                    .max_w(TAB_WIDTH)
                    .gap(px(8.))
                    .cursor_pointer()
                    // Nothing runs in it, or it is not looked at: it stands
                    // back.
                    .text_color(if on_screen && !tab.stopped {
                        colors.text
                    } else {
                        colors.dim
                    })
                    .hover(move |style| style.bg(colors.background).text_color(colors.text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_session(to_open.clone(), window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_menu(event.position, actions.clone(), window, cx);
                        }),
                    )
                    .child(div().flex_shrink_0().child(marks::mark(
                        mark,
                        mark_color(mark, &colors, colors.dim),
                        colors.on_gold,
                    )))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(status::label(tab).to_owned())),
                    )
                    // A tab that is shown is of a piece with its terminal,
                    // and the one that has the keys is marked.
                    .when(on_screen, |tab| tab.bg(colors.background))
                    .when(is_selected, |tab| tab.child(focus_mark(colors.accent))),
            );
        }
        if matches!(self.selection, Selection::Starting(..)) {
            bar = bar.child(
                part()
                    .flex_shrink_0()
                    .bg(colors.background)
                    .text_color(colors.dim)
                    .child("starting…"),
            );
        }
        // What opens a tab here: one thing to start needs no menu.
        if making.is_none() && self.client.is_some() {
            let actions = menu::to_start(place, &self.agents);
            bar = bar.child(
                part().flex_shrink_0().px(px(10.)).child(
                    plus("new-tab", look)
                        .named(&self.drawn, || "new-tab".to_owned())
                        .text_color(colors.dim)
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            match actions.as_slice() {
                                [only] => this.choose(only.clone(), window, cx),
                                several => {
                                    this.open_menu(event.position(), several.to_vec(), window, cx);
                                }
                            }
                        })),
                ),
            );
        }
        bar = bar.child(div().flex_1());
        // What was changed in the host since the session was started is
        // not in it: said of the tab that is shown.
        if selected
            .and_then(|selected| self.session(selected))
            .is_some_and(status::has_another_host)
        {
            bar = bar.child(
                small(status::ANOTHER_HOST)
                    .flex_shrink_0()
                    .self_center()
                    .px(px(10.))
                    .text_color(colors.dim),
            );
        }
        // Several tabs can be looked at together: all of them at once from
        // here, and one more or one alone from the menu of a tab.
        if tabs.len() > 1 {
            bar = bar.child(
                small(if panes.is_empty() {
                    "Side by side"
                } else {
                    "One at a time"
                })
                .id("side-by-side")
                .named(&self.drawn, || "side-by-side".to_owned())
                .flex_shrink_0()
                .self_center()
                .mr(px(14.))
                .px(px(10.))
                .py(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.line)
                .text_color(colors.dim)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.accent).text_color(colors.text))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_side_by_side(window, cx);
                })),
            );
        }
        bar
    }

    /// The tabs that are side by side, each in a column of its own, when
    /// several are: the one that has the keys is marked. While a tab is
    /// being started, it is shown where the one it takes the place of was.
    /// `None` when one tab is shown at a time.
    fn columns(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = look.colors;
        let panes = self.panes();
        let (starting, focused) = match &self.selection {
            Selection::Session(session) => (None, Some(session)),
            // In the place that is shown: where the tab that was looked at
            // last is.
            Selection::Starting(shown, None) => {
                (Some(&shown.view), self.last_tabs.get(&self.place))
            }
            // A worktree that is being made is not this place.
            Selection::Starting(_, Some(_)) => return None,
            Selection::Nothing => (None, None),
        };
        let has_keys = |pane: &SessionInfo| focused == Some(&pane.id);
        if panes.is_empty() || (starting.is_some() && !panes.iter().any(|pane| has_keys(pane))) {
            return None;
        }
        let mut columns = div().size_full().flex();
        for (index, pane) in panes.into_iter().enumerate() {
            let has_keys = has_keys(pane);
            let (to_select, to_start) = (pane.id.clone(), pane.id.clone());
            let content: AnyElement = match (starting, self.views.get(&pane.id)) {
                (Some(view), _) if has_keys => view.clone().into_any_element(),
                (_, Some(shown)) => shown.view.clone().into_any_element(),
                // In the place of its terminal, until it is started again:
                // a click here does it.
                (_, None) if pane.stopped => div()
                    .id(("stopped-pane", index))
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
            columns = columns.child(
                div()
                    .id(("pane", index))
                    .named(&self.drawn, || format!("pane:{}", pane.id))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    // A click in a column gives it the keys, before its
                    // terminal hears of the click.
                    .capture_any_mouse_down(cx.listener(
                        move |this, _: &MouseDownEvent, window, cx| {
                            if this.selected() != Some(&to_select) {
                                this.select(to_select.clone(), window, cx);
                            }
                        },
                    ))
                    .when(index > 0, |column| {
                        column.border_l_1().border_color(colors.line)
                    })
                    .child(content)
                    .when(has_keys, |column| column.child(focus_mark(colors.accent))),
            );
        }
        Some(columns.into_any_element())
    }

    /// The agents, in the place of the terminal: which are installed,
    /// which are offered where a tab is opened, and which one the `+` of a
    /// repository starts.
    fn agents_page(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let mut page = div()
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(px(26.))
                    .child("Agents"),
            )
            .child(div().pb(px(10.)).text_color(colors.dim).child(
                "Those that are ticked are offered where a tab is opened. The one that is \
                 preferred is started by the + of a repository, in a new worktree.",
            ));
        for (index, agent) in self.agents.iter().enumerate() {
            page = page.child(self.agent_row(index, agent, look, cx));
        }
        if let Some(reason) = &self.agents_unknown {
            page = page.child(
                div()
                    .text_color(colors.failed)
                    .child(SharedString::from(format!(
                        "The agents cannot be listed: {reason}"
                    ))),
            );
        } else if self.agents.is_empty() {
            page = page.child(
                div()
                    .text_color(colors.dim)
                    .child("The daemon listed none."),
            );
        }
        let done = button("agents-done", "Done", true, look).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.stop_choosing_agents(window, cx)),
        );
        page = page.child(
            div()
                .pt(px(12.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(done)
                .child(small("Escape closes this too.").text_color(colors.dim)),
        );
        div()
            .id("agents")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .p(if look.compact { px(14.) } else { px(32.) })
            .child(page)
            .into_any_element()
    }

    fn agent_row(
        &self,
        index: usize,
        agent: &AgentInfo,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let (to_offer, to_prefer) = (agent.name.clone(), agent.name.clone());
        let tick = div()
            .flex_shrink_0()
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .border_1()
            .border_color(colors.accent)
            .when(agent.offered, |tick| {
                tick.bg(colors.accent).child(marks::mark(
                    Mark::Done,
                    colors.on_accent,
                    colors.accent,
                ))
            });
        // One that is no longer installed can still be taken away.
        let can_change = agent.installed || agent.offered;
        let name = div()
            .id(("offer-agent", index))
            .named(&self.drawn, || format!("offer:{}", agent.name))
            .flex_shrink_0()
            .w(px(170.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(tick)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(agent.label.clone())),
            )
            .map(|name| {
                if can_change {
                    name.cursor_pointer()
                        .hover(move |style| style.text_color(colors.title_on_stone))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.offer_agent(&to_offer, window, cx);
                        }))
                } else {
                    name.opacity(0.55)
                }
            });
        let chip = |words: &'static str| {
            small(words)
                .px(px(10.))
                .py(px(1.))
                .rounded_full()
                .border_1()
        };
        let preference = if agent.installed {
            let chip = chip(if agent.preferred {
                "preferred"
            } else {
                "prefer"
            })
            .id(("prefer-agent", index))
            .named(&self.drawn, || format!("prefer:{}", agent.name))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.prefer_agent(&to_prefer, window, cx);
            }));
            if agent.preferred {
                chip.bg(colors.gold)
                    .border_color(colors.gold)
                    .text_color(colors.on_gold)
            } else {
                chip.border_color(colors.line)
                    .text_color(colors.dim)
                    .hover(move |style| style.border_color(colors.gold).text_color(colors.text))
            }
            .into_any_element()
        } else {
            small("not installed")
                .text_color(colors.dim)
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(8.))
            .rounded(px(6.))
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .child(name)
            .child(div().flex_shrink_0().w(px(96.)).flex().child(preference))
            .child(
                small(if agent.reports_status {
                    "reports its status"
                } else {
                    "status not shown"
                })
                .flex_shrink_0()
                .w(px(116.))
                .text_color(colors.dim),
            )
            // Where its program was found, on one line: what does not fit
            // is cut.
            .child(
                small(if agent.installed {
                    agent.program.clone()
                } else {
                    String::new()
                })
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.dim),
            )
    }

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

    /// What is shown to the right of the list.
    fn shown(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = look.colors;
        let without_marble = if self.choosing_agents {
            // In the place of the terminal, until the user has chosen.
            Some(self.agents_page(look, cx))
        } else {
            let view = || Some(self.shown_view()?.clone().into_any_element());
            self.columns(look, cx).or_else(view)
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
                        .text_size(px(26.))
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .text_color(colors.dim_on_stone)
                        .child(SharedString::from(words)),
                )
        };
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
            None => {
                let terminal = button("first-tab", "New terminal", true, look).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        let place = this.place.clone();
                        this.open_tab(&place, &Runs::Terminal, window, cx);
                    }),
                );
                let task = button("first-task", "New task…", false, look).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.ask_for_task(None, window, cx),
                ));
                let content = content(
                    "No tab here".to_owned(),
                    "Ctrl+Shift+T opens a terminal, Ctrl+Shift+N starts a task in a worktree of \
                     its own."
                        .to_owned(),
                )
                .child(div().flex().gap(px(8.)).child(terminal).child(task));
                let stone = stone_of(&places::heading(
                    &self.place.repository,
                    &self.place.worktree,
                ));
                self.page(stone, Eye::Awake, content, look)
                    .into_any_element()
            }
        }
    }

    // --------------------------------------------------------------- Asked

    /// What the window says or asks, in words.
    fn question(&self, said: &Said) -> Question {
        match said {
            // Something that could not be done.
            Said::Refusal { what, why } => Question {
                title: what.clone(),
                text: format!("{why}."),
                agree: None,
                refuse: "Close",
            },
            Said::Removal {
                repository,
                worktree,
            } => Question {
                title: format!("Remove {}?", places::heading(repository, worktree)),
                text: "Its branch stays, and git refuses if it holds work that is not committed."
                    .to_owned(),
                agree: Some("Remove worktree"),
                refuse: "Keep it",
            },
            Said::Forgetting { repository } => Question {
                title: format!("Forget {repository}?"),
                text: "Nothing is deleted: its folder, its worktrees and its branches stay, and \
                       what runs there goes on."
                    .to_owned(),
                agree: Some("Forget repository"),
                refuse: "Keep it",
            },
            // A session to close while its program runs, or not.
            Said::Closing(session) => {
                let session = self.session(session);
                let label = session.map_or("", status::label);
                Question {
                    title: format!("Close {label}?"),
                    text: session.map_or("", status::before_closing).to_owned(),
                    agree: Some("Close tab"),
                    refuse: "Keep it",
                }
            }
        }
    }

    /// The box of what is asked, over a veil on the whole window: a click
    /// outside of it closes it, with nothing done.
    fn dialog(&self, content: Div, look: Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = look.colors;
        let dialog = div()
            .id("dialog")
            .occlude()
            .w(DIALOG_WIDTH)
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(if look.compact { px(12.) } else { px(22.) })
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .rounded(px(10.))
            .shadow_lg()
            // What is under is not to hear of it.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(content);
        deferred(
            div()
                .id("veil")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(8.))
                .bg(colors.veil)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.dismiss(window, cx);
                        // What is shown keeps the focus it was just given.
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .child(dialog),
        )
    }

    fn said_dialog(&self, said: &Said, look: Look, cx: &mut Context<Self>) -> Div {
        let question = self.question(said);
        let keys = match question.agree {
            Some(_) => "Enter agrees, any other key does not",
            None => "Any key closes this",
        };
        let agree = question.agree.map(|words| {
            button("agree", words, true, look)
                .named(&self.drawn, || "agree".to_owned())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.answer(true, window, cx);
                }))
        });
        let refuse = button("refuse", question.refuse, false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        Self::dialog_content(
            question.title,
            div()
                .text_color(look.colors.dim)
                .child(SharedString::from(question.text)),
            keys,
            [Some(refuse), agree],
            look,
        )
    }

    /// A task that is asked for: for which repository, and what is typed.
    fn task_dialog(&self, prompt: &TaskPrompt, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let cancel = |words| {
            button("cancel", words, false, look)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)))
        };
        let Some(repository) = prompt.repository() else {
            let cancel = cancel("Close");
            let add = button("add", "Add a repository…", true, look).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.dismiss(window, cx);
                    this.ask_for_repository(window, cx);
                },
            ));
            return Self::dialog_content(
                "No repository is known".to_owned(),
                div()
                    .text_color(colors.dim)
                    .child("A task has a worktree of its own, in a repository."),
                "Any key closes this",
                [Some(cancel), Some(add)],
                look,
            );
        };
        let cancel = cancel("Cancel");

        let choices = prompt.has_a_choice().then(|| {
            let mut choices = div().flex().flex_wrap().gap(px(6.));
            for (index, choice) in prompt.repositories().iter().enumerate() {
                let chosen = choice.name == repository.name;
                choices = choices.child(
                    div()
                        .id(("repository", index))
                        .px(px(10.))
                        .py(px(2.))
                        .rounded_full()
                        .border_1()
                        .cursor_pointer()
                        .map(|chip| {
                            if chosen {
                                chip.bg(colors.accent)
                                    .border_color(colors.accent)
                                    .text_color(colors.on_accent)
                            } else {
                                chip.border_color(colors.line)
                                    .text_color(colors.dim)
                                    .hover(move |style| style.border_color(colors.accent))
                            }
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(prompt) = &mut this.prompt {
                                prompt.choose(index);
                                cx.notify();
                            }
                        }))
                        .child(SharedString::from(choice.name.clone())),
                );
            }
            choices
        });

        let line = self.typed(prompt.around_cursor(), "branch, then a command", look);
        let hint = match prompt.unfinished() {
            Some(Unfinished::Quote) => "A quote is not closed.",
            Some(Unfinished::Backslash) => "Nothing follows the backslash.",
            // What a branch stands for: it is how an agent is started in a
            // worktree that exists, the main one included.
            None => "A branch that has a worktree is joined. Without a command, your shell starts.",
        };
        let keys = if prompt.has_a_choice() {
            "Tab changes the repository"
        } else {
            "Enter starts it, Esc cancels"
        };
        let start = button("start", "Start", true, look)
            .when(prompt.task().is_none(), |button| button.opacity(0.5))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.submit_task(window, cx);
            }));
        Self::dialog_content(
            format!("New task in {}", repository.name),
            div()
                .flex()
                .flex_col()
                .gap(if look.compact { px(6.) } else { px(12.) })
                .children(choices)
                .child(line)
                .child(small(hint).text_color(colors.dim)),
            keys,
            [Some(cancel), Some(start)],
            look,
        )
    }

    /// Another name that is asked for the branch of a worktree.
    fn rename_dialog(&self, prompt: &RenamePrompt, look: Look, cx: &mut Context<Self>) -> Div {
        let cancel = button("cancel", "Cancel", false, look)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let rename = button("rename", "Rename", true, look)
            .named(&self.drawn, || "rename".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let renamed = this.renaming.as_ref().map(RenamePrompt::submit);
                this.renamed(renamed.unwrap_or(Renamed::Open), window, cx);
            }));
        Self::dialog_content(
            format!("Rename the branch {}", prompt.branch),
            div()
                .flex()
                .flex_col()
                .gap(if look.compact { px(6.) } else { px(12.) })
                .child(self.typed(prompt.around_cursor(), "name of the branch", look))
                .child(small("Its worktree stays where it is.").text_color(look.colors.dim)),
            "Enter renames it, Esc cancels",
            [Some(cancel), Some(rename)],
            look,
        )
    }

    /// One line that is being typed, given as what is before where typing
    /// goes and what is after it; `hint` is shown while it is empty.
    fn typed(&self, (before, after): (&str, &str), hint: &'static str, look: Look) -> Div {
        let colors = look.colors;
        let empty = before.is_empty() && after.is_empty();
        let (before, after) = task_prompt::window(before, after, PROMPT_CHARACTERS);
        // Where what is typed goes.
        let cursor = div().flex_shrink_0().w(px(2.)).h(px(18.)).bg(colors.accent);
        let line = div()
            .flex()
            .items_center()
            .overflow_hidden()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(6.))
            .bg(colors.background)
            .border_1()
            .border_color(colors.accent)
            .font_family(self.font_family.clone())
            .text_size(px(14.))
            .whitespace_nowrap();
        if empty {
            line.text_color(colors.dim).child(cursor).child(hint)
        } else {
            line.child(SharedString::from(before))
                .child(cursor)
                .child(SharedString::from(after))
        }
    }

    /// What is in the box: a title, what is said or asked, then what the
    /// keys do next to the buttons that do the same.
    fn dialog_content(
        title: String,
        content: Div,
        keys: &'static str,
        buttons: [Option<Stateful<Div>>; 2],
        look: Look,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(if look.compact { px(6.) } else { px(14.) })
            .child(
                div()
                    .truncate()
                    .font_family(TITLE_FONT)
                    .text_size(if look.compact { px(17.) } else { TITLE_SIZE })
                    .child(SharedString::from(title)),
            )
            .child(content)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        small(keys)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(look.colors.dim),
                    )
                    .children(buttons.into_iter().flatten()),
            )
    }

    /// The menu that is open, kept inside the window.
    fn open_menu_box(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = look.colors;
        let menu = self.menu.as_ref()?;
        let mut items = div()
            .id("menu")
            .occlude()
            .flex()
            .flex_col()
            .p(px(4.))
            .bg(colors.raised)
            .border_1()
            .border_color(colors.line)
            .rounded(px(8.))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.menu = None;
                this.show_selection(window, cx);
                // The terminal keeps the focus it was just given, even
                // when the click is on nothing.
                window.prevent_default();
            }));
        for (index, action) in menu.actions.iter().enumerate() {
            if index > 0 && action.takes_away() {
                items = items.child(div().my(px(4.)).border_t_1().border_color(colors.line));
            }
            let to_do = action.clone();
            let color = if action.takes_away() {
                colors.failed
            } else {
                colors.text
            };
            items = items.child(
                div()
                    .id(("menu-item", index))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .text_color(color)
                    .cursor_pointer()
                    .hover(move |style| style.bg(colors.accent).text_color(colors.on_accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.choose(to_do.clone(), window, cx);
                    }))
                    .child(SharedString::from(action.label())),
            );
        }
        let menu = deferred(
            anchored()
                .position(menu.at)
                .snap_to_window_with_margin(px(4.))
                .child(items),
        );
        Some(menu.into_any_element())
    }
}

/// The colors and the room there is, for a window as it is now.
fn look(window: &Window, cx: &App) -> Look {
    let theme = theme::current(cx);
    Look {
        theme,
        colors: theme.colors(),
        compact: window.viewport_size().height < COMPACT_HEIGHT,
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.clear();
        let look = look(window, cx);
        let colors = look.colors;

        let list = div()
            .relative()
            .w(list_width(window.viewport_size().width))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .bg(colors.background)
            .border_r_1()
            .border_color(colors.line)
            .child(marble(
                self.list_surface.clone(),
                self.stone,
                LIST,
                look.theme,
            ))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when(!look.compact, |list| list.child(self.brand(look, cx)))
                    .child(self.list(look, cx))
                    .child(self.footer(look, cx)),
            );

        let disconnected = self.client.is_none().then(|| {
            let notice = match &self.disconnected {
                Some(reason) => format!(
                    "No connection to the daemon: {reason}. Press a key or click here to try again."
                ),
                None => "Connecting to the daemon again…".to_owned(),
            };
            div()
                .id("disconnected")
                .flex_shrink_0()
                .px(px(20.))
                .py(px(6.))
                .bg(colors.wash)
                .border_b_1()
                .border_color(colors.wash_line)
                .text_color(colors.gold_text)
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.reconnect(window, cx);
                }))
                .child(SharedString::from(notice))
        });
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(disconnected)
            .child(self.tab_bar(look, cx))
            .child(div().flex_1().min_h_0().child(self.shown(look, window, cx)));

        // Over everything else.
        let asked = match (&self.said, &self.prompt, &self.renaming) {
            (Some(said), _, _) => Some(self.said_dialog(said, look, cx)),
            (None, Some(prompt), _) => Some(self.task_dialog(prompt, look, cx)),
            (None, None, Some(prompt)) => Some(self.rename_dialog(prompt, look, cx)),
            (None, None, None) => None,
        };
        let asked = asked.map(|content| self.dialog(content, look, cx));
        let menu = self.open_menu_box(look, cx);

        div()
            .relative()
            .size_full()
            .flex()
            .bg(colors.background)
            .text_color(colors.text)
            .text_size(TEXT_SIZE)
            .line_height(relative(1.3))
            .font_family(TEXT_FONT)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(list)
            .child(main)
            .children(asked)
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_gives_way_to_the_terminal_in_a_narrow_window() {
        assert_eq!(list_width(px(480.)), px(200.));
        assert_eq!(list_width(px(900.)), px(252.));
        assert_eq!(list_width(px(1240.)), px(292.));
        assert_eq!(list_width(px(3840.)), px(292.));
    }
}
