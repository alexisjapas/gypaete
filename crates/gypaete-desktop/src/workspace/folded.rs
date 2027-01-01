//! The list when it is folded: a column of cells, one for the main working
//! tree of each repository with those of its worktrees under it, and the
//! name of the repository written along them.

#[cfg(test)]
use gpui::App;
use gpui::{
    AnyElement, ClickEvent, Context, Div, Hsla, MouseButton, MouseDownEvent, Pixels, SharedString,
    Stateful, Window, div, img, prelude::*, relative,
};
use gypaete_client::SessionInfo;

use super::bones::GROUND;
use super::list::{can_be_dragged, name_of_line, name_of_part};
use super::look::{
    Ground, HEADER_HEIGHT, Look, PLUS, SMALL_TEXT_SIZE, TERMINALS, TEXT_SIZE, Tip, small, touched,
};
use super::project::HOME_CELL;
use super::{DaemonBuild, Workspace, order, remotes, together};
use crate::drawn::Named as _;
use crate::places::{self, Line, Place, Row, Stack};
use crate::status::Mark;
use crate::theme::Colors;
use crate::zoom::{Px, px};
use crate::{menu, spine};

/// The cells of a folded list are squares: the one of the main working tree
/// of a repository, and under it those of its worktrees, in rows of
/// [`places::ACROSS`]. What is between two of them is the gap.
const SMALL_SIDE: f32 = 22.;
const GAP: f32 = 2.;

/// The main working tree is as wide as a row of worktrees with the gaps
/// between them, so that their edges are its own.
const SIDE: f32 = SMALL_SIDE * places::ACROSS as f32 + GAP * (places::ACROSS - 1) as f32;
const CELL: Px = Px(SIDE);
const SMALL_CELL: Px = Px(SMALL_SIDE);

/// What is between two cells, and what is around those of a repository
/// and around its name.
pub(super) const CELL_GAP: Px = Px(GAP);

/// The mark of a worktree there, and the one of the main working tree, which
/// is as much larger as its cell is.
const SMALL_MARK_SIDE: f32 = 14.;
pub(super) const SMALL_MARK: Px = Px(SMALL_MARK_SIDE);
const MAIN_MARK: Px = Px(SMALL_MARK_SIDE * SIDE / SMALL_SIDE);
const AROUND_CELLS: Px = Px(7.);
const AROUND_SPINE: Px = Px(4.);

/// What is under a folded list: how high the buttons of the settings and of
/// the theme are together, with the room around their signs, and what is
/// between two buttons.
const FOLDED_BUTTONS: Px = Px(24. + 26.);
pub(super) const FOLDED_FOOTER_GAP: Px = Px(6.);

/// The color of the name of a repository in a folded list: the one that has
/// the place that is shown stands out.
fn spine_color(shown: SpineOf, colors: &Colors) -> Hsla {
    match shown {
        SpineOf::ProjectShown => colors.on_accent,
        SpineOf::PlaceShown => colors.title_on_stone,
        SpineOf::Other => colors.dim_on_stone,
    }
}

/// What the name of a repository in a folded list is beside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpineOf {
    /// The page of the project is shown.
    ProjectShown,
    /// One of its places is.
    PlaceShown,
    Other,
}

impl Workspace {
    /// How high the lines of a folded list can be together without it being
    /// scrolled: what the window has besides the eye and the buttons.
    fn room_when_folded(&self, look: Look, window: &Window) -> Pixels {
        let mut footer =
            look.around_the_footer() * 2. + PLUS + FOLDED_BUTTONS + FOLDED_FOOTER_GAP * 2.;
        // The number of the version, under the buttons.
        footer += SMALL_TEXT_SIZE * 1.3 + FOLDED_FOOTER_GAP;
        if self.daemon != DaemonBuild::Same {
            // What is said of it is a line of words.
            footer += TEXT_SIZE * 1.3 + FOLDED_FOOTER_GAP;
        }
        if self.others.indicator().is_some() {
            // The dot that says whether the others come in.
            footer += super::list::INDICATOR_DOT + FOLDED_FOOTER_GAP;
        }
        let (above, under) = look.around_the_list();
        window.viewport_size().height - HEADER_HEIGHT - above - under - GROUND - footer
    }

    /// The list when it is folded: for each repository its name, written
    /// from bottom to top, and beside it the marks of its working trees.
    /// The rest of what they are called is under the pointer.
    ///
    /// The repository of the place that is shown has the room its worktrees
    /// need, and the others share the rest.
    pub(super) fn folded_list(
        &self,
        rows: Vec<Row>,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The lines of each repository together.
        let mut groups: Vec<(String, bool, Vec<Line>)> = Vec::new();
        for row in rows {
            match row {
                Row::Terminals => {
                    let line = Line {
                        place: Place::default(),
                        listed: None,
                        last: true,
                        merge: None,
                    };
                    groups.push((TERMINALS.to_owned(), false, vec![line]));
                }
                Row::Separator | Row::Finished { .. } => {}
                Row::Repository { name, listed } => groups.push((name, listed, Vec::new())),
                Row::Worktree(line) => {
                    if let Some((_, _, lines)) = groups.last_mut() {
                        lines.push(line);
                    }
                }
            }
        }
        // The worktrees that matter most when there is no room for all.
        let stacks: Vec<Stack> = groups
            .iter()
            .map(|(_, _, lines)| Stack {
                ranks: lines.iter().map(|line| self.rank_of(&line.place)).collect(),
                // What is in no repository has one line.
                open: lines.iter().any(|line| line.place == self.place),
            })
            .collect();
        // What is around each is as it is laid out below.
        let spines: Vec<Pixels> = groups
            .iter()
            .zip(&stacks)
            .map(|((name, ..), stack)| {
                self.spine_length(name, self.spine_of(name, stack.open), look)
            })
            .collect();
        let height = |at: usize, lines: usize| {
            let rows = lines.saturating_sub(1).div_ceil(places::ACROSS);
            let cells = CELL + (SMALL_CELL + CELL_GAP) * rows as f32;
            let border = if at > 0 { px(1.) } else { px(0.) };
            spines[at].max(cells) + AROUND_CELLS * 2. + border
        };
        // The page of all projects is above the first of them.
        let first_project = groups.iter().position(|(_, listed, _)| *listed);
        let home = first_project.map_or(px(0.), |_| HOME_CELL.on_screen());
        let room = self.room_when_folded(look, window) - home;
        let shared = places::share_the_room(&stacks, room, height);

        let mut drawn = Vec::new();
        let mut cells = 0;
        for (index, ((name, listed, lines), shown)) in groups.into_iter().zip(shared).enumerate() {
            if first_project == Some(index) {
                drawn.push(self.home_in_the_folded_list(look, cx).into_any_element());
            }
            let first = lines.first().map(|line| line.place.clone());
            let shown_there = self.spine_of(&name, stacks[index].open);
            let mut main = None;
            let mut attached = Vec::new();
            for line in shown.iter().filter_map(|at| lines.get(*at)) {
                let onto = self.worktree_at(&if line.place.is_loose() {
                    Row::Terminals
                } else {
                    Row::Worktree(line.clone())
                });
                let is_first = first.as_ref() == Some(&line.place);
                let cell = self.place_cell(cells, line, is_first, look, cx);
                let cell = div().relative().flex_shrink_0().child(cell);
                let cell = self.gives_its_place_among(cell, onto, cx);
                if line.place.is_attached() {
                    let shown = self.landing_beside(&line.place, true, look);
                    attached.push(cell.children(shown).into_any_element());
                } else if first.as_ref() == Some(&line.place) {
                    main = Some(cell.into_any_element());
                } else {
                    // That of another computer is among what is under it.
                    attached.push(cell.into_any_element());
                }
                cells += 1;
            }
            if shown.len() < lines.len() {
                let hidden: Vec<&Line> = lines
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| !shown.contains(at))
                    .map(|(_, line)| line)
                    .collect();
                let onto = self.last_worktree_of(&name);
                let more = self.more_places(index, &hidden, look, cx);
                let more = div().relative().flex_shrink_0().child(more);
                // They are after what is seen, and so is the end.
                let shown = onto
                    .as_ref()
                    .filter(|last| hidden.iter().any(|line| line.place == **last))
                    .and_then(|last| self.landing_beside(last, true, look));
                attached.push(
                    self.gives_its_place_among(more, onto, cx)
                        .children(shown)
                        .into_any_element(),
                );
            }
            let marks = div()
                .w(CELL)
                .flex()
                .flex_col()
                .items_center()
                .gap(CELL_GAP)
                .children(main)
                .children((!attached.is_empty()).then(|| {
                    let rows = div().w_full().flex().flex_wrap().gap(CELL_GAP);
                    rows.children(attached)
                }));
            let loose = first.as_ref().is_some_and(Place::is_loose);
            let spine = self.spine(index, &name, listed, loose, shown_there, look);
            let spine = spine.when_some(first, |spine, first| {
                spine.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if listed {
                        this.reach_again(&first.repository, window, cx);
                        this.open_project(&first.repository, window, cx);
                    } else {
                        this.visit(first.clone(), window, cx);
                    }
                }))
            });
            let spine = if listed {
                let missing = self.is_missing(&Place::new(&name, ""));
                let reviewed = self.is_reviewed(&name);
                let by_pull_request = self.pull_requests_in_menu(&name);
                let leaks = self.looks_for_leaks(&name);
                let agents = self.agents_of(&name);
                let actions =
                    menu::of_repository(&name, missing, reviewed, by_pull_request, leaks, agents);
                order::dragged_by(spine, Place::new(&name, ""), &name, look).on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(event.position, actions.clone(), window, cx);
                    }),
                )
            } else {
                spine
            };
            let row = if loose {
                Row::Terminals
            } else {
                Row::Repository { name, listed }
            };
            let group = div()
                .flex_shrink_0()
                .mx(px(4.))
                .py(AROUND_CELLS)
                .flex()
                // The name is in the middle of its marks, or they are in
                // the middle of it.
                .items_center()
                .justify_between()
                .when(index > 0, |group| {
                    group.border_t_1().border_color(look.colors.line_on_stone)
                })
                .child(spine)
                .child(marks);
            let ends = (!loose, !loose);
            let onto = self.repository_at(&row);
            drawn.push(
                self.gives_its_place(group, onto, ends, look, cx)
                    .into_any_element(),
            );
        }
        drawn
    }

    /// The room a folded list was given its lines for, and the one it has.
    #[cfg(test)]
    pub(crate) fn rooms_when_folded(&self, window: &Window, cx: &App) -> (Pixels, Pixels) {
        let look = self.look(window, cx);
        let (above, under) = look.around_the_list();
        let drawn = self.bones.list().size.height - above - under - GROUND;
        (self.room_when_folded(look, window), drawn)
    }

    fn spine_of(&self, name: &str, holds_shown: bool) -> SpineOf {
        let project = self.project_open();
        if project.is_some_and(|project| self.others.shown_as(project) == name) {
            SpineOf::ProjectShown
        } else if holds_shown {
            SpineOf::PlaceShown
        } else {
            SpineOf::Other
        }
    }

    /// How high the name of a repository is there, with what is around it.
    fn spine_length(&self, name: &str, shown: SpineOf, look: Look) -> Pixels {
        let drawn = self.spines.of(name, spine_color(shown, &look.colors));
        // Letters that are not written upwards have the height of a line.
        let length = drawn.map_or(SMALL_TEXT_SIZE * 1.3, |drawn| drawn.length.on_screen());
        length + AROUND_SPINE * 2.
    }

    /// The name of a repository from bottom to top. One the font of titles
    /// cannot write has its first letters.
    fn spine(
        &self,
        index: usize,
        name: &str,
        listed: bool,
        loose: bool,
        shown: SpineOf,
        look: Look,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let color = spine_color(shown, &colors);
        let spine = div()
            .id(("spine", index))
            .named(&self.drawn, || {
                if loose {
                    "spine".to_owned()
                } else {
                    format!("repository:{name}")
                }
            })
            .relative()
            .flex_shrink_0()
            .w(px(20.))
            .py(AROUND_SPINE)
            .flex()
            .items_start()
            .justify_center()
            .rounded(px(5.))
            .cursor_pointer()
            .map(|spine| match shown {
                SpineOf::ProjectShown => spine.bg(colors.accent),
                _ => spine.hover(move |style| style.bg(touched(&colors))),
            })
            .when(listed, |spine| {
                spine.tooltip(Tip::of(name.to_owned(), look))
            });
        match self.spines.of(name, color) {
            Some(drawn) => spine.child(
                img(drawn.image)
                    .flex_shrink_0()
                    .w(spine::WIDTH)
                    .h(drawn.length),
            ),
            None => spine.text_color(color).child(small(places::initials(name))),
        }
    }

    /// A place when the list is folded: its mark, with what it is called
    /// and what its tabs say under the pointer.
    fn place_cell(
        &self,
        index: usize,
        line: &Line,
        is_first: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let place = &line.place;
        let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
        let name = self.name_with_its_computer(line);
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let mark = self.mark_of(place, &tabs);
        let selected = self.shows_place(place);
        let on = Ground::of(selected, mark == Some(Mark::Waiting), &colors);
        let noted = self.note_line(place, &name, None, mark);
        let label = name.clone();
        let mut tip = match self.words_of_place(place, &tabs) {
            Some(words) => format!("{name}: {words}"),
            None => name,
        };
        // Read out in words, as nothing beside it says what a number is.
        let there = worktree.and_then(|worktree| worktree.remote.as_ref());
        if let Some(there) = there.filter(|_| remotes::on_the_line(worktree).is_some()) {
            tip = format!("{tip} · {}", remotes::in_a_sentence(there));
        }
        if let Some((_, tabs)) = self.tabs_of_line(place, &tabs) {
            tip = format!("{tip} · {tabs}");
        }
        let actions = match worktree {
            Some(worktree) => self.actions_of_worktree(worktree, self.agents_of(&place.repository)),
            None => menu::to_start(place, self.agents_of(&place.repository)),
        };
        // What is under the main working tree of this computer is smaller.
        let (cell, side, corner) = if is_first {
            (CELL, MAIN_MARK.on_screen().round(), px(8.))
        } else {
            (SMALL_CELL, SMALL_MARK.on_screen(), px(5.))
        };
        let to_show = place.clone();
        div()
            .id(("place", index))
            .named(&self.drawn, || name_of_part(place))
            .relative()
            .flex_shrink_0()
            .size(cell)
            .flex()
            .items_center()
            .justify_center()
            .rounded(corner)
            .border_1()
            // One that does not stand out is seen to be a button too.
            .border_color(match on.background {
                Some(_) => on.border,
                None => colors.line_on_stone,
            })
            .when_some(on.background, |cell, background| cell.bg(background))
            .cursor_pointer()
            .when(!selected, |cell| {
                cell.hover(move |style| style.border_color(colors.accent.opacity(0.45)))
            })
            .tooltip(Tip::of(tip, look))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.reach_again(&to_show.repository, window, cx);
                this.visit(to_show.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, actions.clone(), window, cx);
                }),
            )
            .child(self.mark_of_line(side, mark, selected, on.dim, look))
            .children(together::under_the_cell(line, &colors))
            .children(noted)
            .when(can_be_dragged(line), |cell| {
                order::dragged_by(cell, place.clone(), &label, look)
            })
    }

    /// How little a place of a folded list can be left out: those of 0 never
    /// are.
    fn rank_of(&self, place: &Place) -> u8 {
        let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
        let mark = self.mark_of(place, &tabs);
        if self.place == *place || mark == Some(Mark::Waiting) {
            return 0;
        }
        match mark {
            Some(Mark::Over | Mark::Done | Mark::Failed) => 1,
            Some(Mark::Working) => 2,
            Some(Mark::Stopped) => 4,
            Some(_) => 3,
            // Where work is started on another computer.
            None if !place.is_attached() => 3,
            None => 5,
        }
    }

    /// What the line of a place is called, and on which computer when it is
    /// another one: nothing else says it in a folded list.
    fn name_with_its_computer(&self, line: &Line) -> String {
        let worktree = line.listed.and_then(|listed| self.worktrees.get(listed));
        let name = name_of_line(&line.place, worktree);
        match self.computer_label(&line.place.repository) {
            Some(computer) => format!("{name} on {computer}"),
            None => name,
        }
    }

    /// How many places of a repository a folded list has no room for, which
    /// a click unfolds the list for.
    fn more_places(
        &self,
        index: usize,
        hidden: &[&Line],
        look: Look,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = look.colors;
        let noted: Vec<_> = hidden
            .iter()
            .filter_map(|line| self.note_line(&line.place, "", None, None))
            .collect();
        let names: Vec<String> = hidden
            .iter()
            .map(|line| self.name_with_its_computer(line))
            .collect();
        div()
            .id(("more-places", index))
            .named(&self.drawn, || "more-places".to_owned())
            .relative()
            .flex_shrink_0()
            .size(SMALL_CELL)
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .border_color(colors.line_on_stone)
            .text_size(px(11.))
            .line_height(relative(1.))
            .text_color(colors.dim_on_stone)
            .cursor_pointer()
            .hover(move |style| style.bg(touched(&colors)))
            .tooltip(Tip::of(names.join(", "), look))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_list(cx)))
            .child(SharedString::from(format!("+{}", hidden.len())))
            // One that is removed falls from here.
            .children(noted)
    }
}
