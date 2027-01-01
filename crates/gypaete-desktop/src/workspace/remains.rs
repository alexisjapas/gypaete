//! What is left in the worktrees where nobody works any more, whoever worked
//! there: those whose work is merged are folded into one line, and removed
//! together once the user agreed; one whose work was left unfinished is
//! taken up by another agent.
//!
//! The daemon tells what is left when the worktrees are listed, and looks
//! again when one is removed.

use std::collections::HashSet;

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, Focusable as _, FontWeight, Pixels, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*,
};
use gypaete_client::{ProgramThere, Remains, SessionId};

use super::dialogs::TAKES_A_CLICK;
use super::list::{name_of_part, tie};
use super::look::{Look, Tip, asked, button, main_button, small, tick_box, under_the_pointer};
use super::questions::{age, box_inks, now_unix_ms};
use super::{End, Said, Workspace};
use crate::describe;
use crate::drawn::Named as _;
use crate::marks::{self, MARK};
use crate::menu::Runs;
use crate::places::{self, Place, Row};
use crate::status::{self, Mark, commits_in_words};
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::Words as _;
use crate::voices::Voices;
use crate::zoom::{Px, px};

/// How many worktrees have to be finished for one line to stand for them.
const FOLDED_FROM: usize = 2;

/// How high the boxes of the question can be: with more of them, they turn
/// under the pointer and the buttons stay in sight.
const BOXES: Px = Px(250.);
const BOXES_WHEN_LOW: Px = Px(84.);

/// What starts an agent where work was left unfinished.
pub(super) const TAKE_UP: &str = "Take up";

/// What the window keeps of it.
#[derive(Default)]
pub(super) struct Remaining {
    /// The repositories whose finished worktrees are shown one by one.
    unfolded: HashSet<String>,
    /// Work is about to be taken up.
    taking_up: Option<TakingUp>,
    /// Where the boxes of the question are scrolled to.
    boxes: ScrollHandle,
}

/// What an agent is about to be asked where work was left.
struct TakingUp {
    place: Place,
    runs: Runs,
    text: Entity<TextBox>,
    /// The user agreed: the daemon looks again whether nobody is there.
    agreed: bool,
    _subscription: Subscription,
}

/// The finished worktrees that the window asks about, in the order of the
/// list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Clearing {
    /// The repository they are shown under.
    repository: String,
    pub(crate) rows: Vec<Leaving>,
    /// A box that is ticked unless the user unticks it.
    pub(crate) delete_branches: bool,
    /// The box that Space is for, once the arrows were used: a row or, past
    /// the last one, the box of the branches.
    at: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Leaving {
    pub(crate) place: Place,
    /// The commit it had when it was asked: what the user agrees to.
    head: String,
    /// The user has not unticked it.
    pub(crate) wanted: bool,
}

impl Clearing {
    /// Goes from a box to the next, or to the one before.
    pub(super) fn step(&mut self, down: bool) {
        let last = self.rows.len();
        self.at = Some(match (self.at, down) {
            (None, true) => 0,
            (None, false) => last,
            (Some(at), true) => (at + 1).min(last),
            (Some(at), false) => at.saturating_sub(1),
        });
    }
}

/// So many files, in words.
fn files_in_words(count: u64) -> String {
    match count {
        1 => "1 file".to_owned(),
        _ => format!("{count} files"),
    }
}

/// What main does not have, as short as it can be said.
fn left_in_words(remains: &Remains) -> String {
    let commits = (remains.commits > 0).then(|| commits_in_words(remains.commits));
    let files = (remains.files > 0).then(|| files_in_words(remains.files));
    let all: Vec<String> = commits.into_iter().chain(files).collect();
    all.join(", ")
}

/// The same, in a sentence.
fn left_in_a_sentence(remains: &Remains, base: &str) -> String {
    let are = |count| if count == 1 { "is" } else { "are" };
    let commits = format!(
        "{} {} not in {base}",
        commits_in_words(remains.commits),
        are(remains.commits)
    );
    let files = format!(
        "{} {} not committed",
        files_in_words(remains.files),
        are(remains.files)
    );
    match (remains.commits, remains.files) {
        (_, 0) => format!("{commits}."),
        (0, _) => format!("{files}."),
        _ => format!("{commits}, and {files}."),
    }
}

/// What the agent that takes work up is asked, until the user writes it
/// otherwise.
fn request_to_take_up(remains: &Remains, base: &str) -> String {
    let commits = match remains.commits {
        0 => None,
        1 => Some(format!("the commit that {base} does not have")),
        count => Some(format!("the {count} commits that {base} does not have")),
    };
    let files = (remains.files > 0)
        .then(|| format!("what is not committed ({})", files_in_words(remains.files)));
    let all: Vec<String> = commits.into_iter().chain(files).collect();
    format!(
        "Somebody began this work and left it. Read {}, say in a few lines what was being done \
         and what is left, then finish it.",
        all.join(" and ")
    )
}

/// When something last changed there. Nothing when it is not known.
fn last_change(then: u64, now: u64) -> Option<String> {
    let days = now.saturating_sub(then) / 86_400_000;
    Some(match (then, days) {
        (0, _) => return None,
        (_, 0) => format!("last change {} ago", age(then, now)),
        (_, 1) => "last change yesterday".to_owned(),
        (_, days) => format!("last change {days} days ago"),
    })
}

/// Since when nobody was seen there.
fn nobody_since(then: u64, now: u64) -> String {
    let days = now.saturating_sub(then) / 86_400_000;
    let since = match (then, days) {
        (0, _) => String::new(),
        (_, 0) => format!(" for {}", age(then, now)),
        (_, 1) => " since yesterday".to_owned(),
        (_, days) => format!(" for {days} days"),
    };
    format!("Nobody was seen at work there{since}.")
}

/// What is said of the programs somebody else runs there.
fn runs_there(programs: &[&ProgramThere]) -> Option<String> {
    match programs {
        [] => None,
        [one] => Some(format!("{} runs there", one.name)),
        several => Some(format!("{} programs run there", several.len())),
    }
}

impl Workspace {
    // ------------------------------------------------------ What is known

    fn remains_of(&self, place: &Place) -> Option<&Remains> {
        self.worktree(place)?.remains.as_ref()
    }

    /// The programs in a worktree that are of none of its tabs: they are
    /// those of somebody else.
    fn strangers_in(&self, place: &Place) -> Vec<&ProgramThere> {
        let Some(remains) = self.remains_of(place) else {
            return Vec::new();
        };
        let (mut ours, inactive) = self.inside(&place.repository, &place.worktree);
        ours.extend(inactive);
        let is_ours = |id: &SessionId| ours.contains(id);
        let programs = remains.programs.iter();
        programs
            .filter(|program| !program.session.as_ref().is_some_and(is_ours))
            .collect()
    }

    /// Whether somebody that Gypaete did not start can be at work in a
    /// worktree, as far as it can be seen.
    pub(super) fn others_may_work_in(&self, place: &Place) -> bool {
        self.remains_of(place).is_some_and(|known| known.lately)
            || !self.strangers_in(place).is_empty()
    }

    /// Whether the work of a worktree is merged without anybody having said
    /// that it was ready: an agent outside of Gypaete, or git itself, did it.
    pub(super) fn is_merged_by_git(&self, place: &Place) -> bool {
        let Some(worktree) = self.worktree(place) else {
            return false;
        };
        let said = |known: &gypaete_client::Readiness| known.is_ready() || known.is_merged();
        worktree.remains.as_ref().is_some_and(Remains::is_finished)
            && !worktree.readiness.as_ref().is_some_and(said)
    }

    /// Whether a worktree can go without being looked at: it is merged,
    /// nothing runs there, and nothing there waits to be read or answered.
    fn is_over(&self, place: &Place) -> bool {
        let runs = |id: &SessionId| {
            self.session(id)
                .is_some_and(|known| !known.stopped && known.exit.is_none())
        };
        let (active, inactive) = self.inside(&place.repository, &place.worktree);
        self.end_of(place) == Some(End::Merged)
            && !self.is_being_merged(place)
            && !self.to_review(place)
            && self.to_read(place).is_none()
            && self.questions_of(place).is_empty()
            && self.left_proposals(place).is_empty()
            && !active.iter().chain(&inactive).any(runs)
    }

    /// Whether the work of a worktree was left unfinished: nobody is at work
    /// there, and it has no tab to go on in.
    fn is_left_unfinished(&self, place: &Place) -> bool {
        let Some(worktree) = self.worktree(place).filter(|_| place.is_attached()) else {
            return false;
        };
        let (active, inactive) = self.inside(&place.repository, &place.worktree);
        worktree
            .remains
            .as_ref()
            .is_some_and(|known| !known.is_finished())
            && self.end_of(place).is_none()
            && !worktree.missing
            && active.is_empty()
            && inactive.is_empty()
            && !self.is_being_merged(place)
            && !self.others_may_work_in(place)
    }

    /// What the line of a place says of what is left there, when nobody said
    /// that it was ready.
    pub(super) fn remains_in_words(&self, place: &Place) -> Option<Voices> {
        let remains = self.remains_of(place)?;
        let strangers = runs_there(&self.strangers_in(place));
        let is_merged = self.worktree(place)?.readiness.as_ref();
        let is_merged = is_merged.is_some_and(gypaete_client::Readiness::is_merged);
        let (active, _) = self.inside(&place.repository, &place.worktree);
        let goes_on = active.iter().filter_map(|id| self.session(id));
        let mut marks = goes_on.map(status::mark);
        if marks.any(|mark| matches!(mark, Mark::Working | Mark::Waiting)) {
            return None;
        }
        if remains.is_finished() {
            return match strangers {
                Some(who) => Some(Voices::ours(format!("merged · {who}"))),
                // What it said of it is on its line.
                None if is_merged => None,
                None if remains.lately => Some(Voices::ours("merged · changed a moment ago")),
                None => Some(Voices::ours("merged")),
            };
        }
        // One that was ready says how late it is.
        (self.is_left_unfinished(place) && self.worktree(place)?.readiness.is_none())
            .then(|| Voices::ours(format!("{} left", left_in_words(remains))))
    }

    // ---------------------------------------------------------- The list

    /// Puts the finished worktrees of each repository under one line, when
    /// there are several: folded, they are not shown but for the one the
    /// window is on. Those of each computer are under its own main working
    /// tree.
    pub(crate) fn rows_shown(&self) -> Vec<Row> {
        let mut shown: Vec<Row> = Vec::new();
        let mut rows = self.rows().into_iter().peekable();
        while let Some(row) = rows.next() {
            let Row::Worktree(first) = row else {
                shown.push(row);
                continue;
            };
            let repository = first.place.repository.clone();
            let mut lines = vec![first];
            while let Some(Row::Worktree(line)) = rows.next_if(
                |next| matches!(next, Row::Worktree(line) if line.place.repository == repository),
            ) {
                lines.push(line);
            }
            self.put_finished_together(repository, lines, &mut shown);
        }
        shown
    }

    /// The same for the lines a repository has on one computer.
    fn put_finished_together(
        &self,
        repository: String,
        lines: Vec<places::Line>,
        shown: &mut Vec<Row>,
    ) {
        let is_over = |line: &places::Line| line.merge.is_none() && self.is_over(&line.place);
        if lines.iter().filter(|line| is_over(line)).count() < FOLDED_FROM {
            shown.extend(lines.into_iter().map(Row::Worktree));
            return;
        }
        let (over, others): (Vec<_>, Vec<_>) = lines.into_iter().partition(is_over);
        let unfolded = self.remaining.unfolded.contains(&repository);
        let places: Vec<Place> = over.iter().map(|line| line.place.clone()).collect();
        let over = over
            .into_iter()
            .filter(|line| unfolded || self.shows_place(&line.place));
        let over: Vec<_> = over.collect();
        shown.extend(others.into_iter().map(|line| {
            Row::Worktree(places::Line {
                last: false,
                ..line
            })
        }));
        shown.push(Row::Finished {
            repository,
            places,
            last: over.is_empty(),
        });
        let count = over.len();
        shown.extend(over.into_iter().enumerate().map(|(at, line)| {
            Row::Worktree(places::Line {
                last: at + 1 == count,
                ..line
            })
        }));
    }

    /// The finished worktrees shown under a repository, when one line stands
    /// for them.
    pub(crate) fn finished_in(&self, repository: &str) -> Vec<Place> {
        let mut rows = self.rows_shown().into_iter();
        rows.find_map(|row| match row {
            Row::Finished {
                repository: known,
                places,
                ..
            } if known == repository => Some(places),
            _ => None,
        })
        .unwrap_or_default()
    }

    /// The line that stands for the finished worktrees of a repository. A
    /// click shows them one by one.
    pub(super) fn finished_row(
        &self,
        index: usize,
        repository: &str,
        places: &[Place],
        last: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let (ground, written) = under_the_pointer(false, &colors);
        let unfolded = self.remaining.unfolded.contains(repository);
        let (folds, clears) = (repository.to_owned(), repository.to_owned());
        let names: Vec<String> = places
            .iter()
            .map(|place| places::name(place, self.worktree(place)))
            .collect();
        let remove = div()
            .id(("clear", index))
            .named(&self.drawn, || format!("clear:{repository}"))
            .relative()
            .flex_shrink_0()
            .h(px(20.))
            .px(px(7.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .border_1()
            .border_color(colors.text)
            .text_color(colors.text)
            .cursor_pointer()
            .hover(move |style| style.bg(ground).text_color(written))
            .tooltip(Tip::of(
                "Choose which of them to remove. Nothing is removed before you agree".to_owned(),
                look,
            ))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                // The line under the button is not what was clicked.
                cx.stop_propagation();
                this.ask_to_clear(&clears, window, cx);
            }))
            .child(small(REMOVE).ours());
        let row = div()
            .id(("finished", index))
            .named(&self.drawn, || format!("finished:{repository}"))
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
            .border_color(colors.accent.opacity(0.))
            .text_color(colors.dim_on_stone)
            .cursor_pointer()
            .hover(move |style| style.border_color(colors.accent.opacity(0.45)))
            .tooltip(Tip::of(names.join(", "), look))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.remaining.unfolded.remove(&folds) {
                    this.remaining.unfolded.insert(folds.clone());
                }
                cx.notify();
            }))
            .child(div().flex_shrink_0().pt(px(2.)).child(self.mark_of_line(
                MARK,
                Some(Mark::Done),
                false,
                colors.dim_on_stone,
                look,
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().truncate().child(finished_in_words(places.len())))
                            .child(marks::fold(!unfolded, colors.dim_on_stone)),
                    )
                    .child(small(NOTHING_LEFT).ours().truncate()),
            )
            .children(self.computer_label(repository).map(|computer| {
                small(computer)
                    .flex_shrink_0()
                    .when(self.others.is_away(repository), |label| label.italic())
            }))
            .child(remove);
        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .px(px(8.))
            .child(tie(last, colors.title_on_stone))
            .child(row)
    }

    /// How wide that line has to be for its words to be read.
    pub(super) fn width_of_finished(
        count: usize,
        wide: impl Fn(&Voices, FontWeight) -> Pixels,
        small: impl Fn(&Voices) -> Pixels,
    ) -> Pixels {
        let title =
            wide(&Voices::ours(finished_in_words(count)), FontWeight::NORMAL) + px(5. + 12.);
        title.max(small(&Voices::ours(NOTHING_LEFT)))
            + small(&Voices::ours(REMOVE))
            + px(28. + 16. + 9.)
            + px(16. + 20. + 16. + 9.)
    }

    /// The button of a worktree whose work was left unfinished.
    pub(super) fn take_up_button(
        &self,
        index: usize,
        place: &Place,
        selected: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.can_take_up(place) {
            return None;
        }
        let colors = look.colors;
        let (ground, written) = under_the_pointer(selected, &colors);
        let color = if selected {
            colors.on_accent
        } else {
            colors.text
        };
        let of = place.clone();
        Some(
            div()
                .id(("take-up", index))
                .named(&self.drawn, || format!("take-up:{}", name_of_part(place)))
                .relative()
                .flex_shrink_0()
                .h(px(20.))
                .px(px(7.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .border_1()
                .border_color(color)
                .text_color(color)
                .cursor_pointer()
                .hover(move |style| style.bg(ground).text_color(written))
                .tooltip(Tip::of(
                    "Start an agent there, told of what was left".to_owned(),
                    look,
                ))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    // The line under the button is not what was clicked.
                    cx.stop_propagation();
                    this.ask_to_take_up(&of, window, cx);
                }))
                .child(small(TAKE_UP).ours())
                .into_any_element(),
        )
    }

    pub(crate) fn can_take_up(&self, place: &Place) -> bool {
        self.is_left_unfinished(place) && self.agent_to_start(&place.repository).is_some()
    }

    // ---------------------------------------------- What is finished goes

    /// Asks whether to remove the finished worktrees of a repository.
    pub(crate) fn ask_to_clear(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows: Vec<Leaving> = self
            .finished_in(repository)
            .into_iter()
            .map(|place| Leaving {
                head: self.head_of(&place),
                place,
                wanted: true,
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        self.remaining.boxes = ScrollHandle::new();
        let clearing = Clearing {
            repository: repository.to_owned(),
            rows,
            delete_branches: true,
            at: None,
        };
        self.say(Said::Clearing(Box::new(clearing)), window, cx);
        // What was done there since the last listing is noticed.
        self.list_worktrees_of(self.computer_of(repository), window, cx);
    }

    /// Whether one of them can still go: it is as it was when it was asked.
    fn still_goes(&self, row: &Leaving) -> bool {
        self.is_over(&row.place) && self.head_of(&row.place) == row.head
    }

    /// Those that go if the user agrees.
    fn leaving<'a>(&self, clearing: &'a Clearing) -> Vec<&'a Leaving> {
        let rows = clearing.rows.iter();
        rows.filter(|row| row.wanted && self.still_goes(row))
            .collect()
    }

    pub(super) fn can_clear(&self, clearing: &Clearing) -> bool {
        !self.leaving(clearing).is_empty()
    }

    /// Takes the question back once none of them can go.
    pub(super) fn withdraw_what_is_cleared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Said::Clearing(clearing)) = &self.said else {
            return;
        };
        if !clearing.rows.iter().any(|row| self.still_goes(row)) {
            self.said = None;
            self.show_selection(window, cx);
        }
    }

    /// Ticks a box of the question, or unticks it: past the last row, that
    /// of the branches.
    pub(super) fn toggle_leaving(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(Said::Clearing(clearing)) = &mut self.said else {
            return;
        };
        let at = at.or(clearing.at).unwrap_or(usize::MAX);
        match clearing.rows.get_mut(at) {
            Some(row) => row.wanted = !row.wanted,
            None => clearing.delete_branches = !clearing.delete_branches,
        }
        cx.notify();
    }

    pub(super) fn step_through_boxes(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(Said::Clearing(clearing)) = &mut self.said {
            clearing.step(down);
            if let Some(at) = clearing.at.filter(|at| *at < clearing.rows.len()) {
                self.remaining.boxes.scroll_to_item(at);
            }
            cx.notify();
        }
    }

    /// Removes them one after the other, away from the UI thread: each can
    /// have much to take away, and one that is refused holds no other back.
    pub(super) fn clear(
        &mut self,
        clearing: &Clearing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delete_branches = clearing.delete_branches;
        let going: Vec<_> = self
            .leaving(clearing)
            .into_iter()
            .map(|row| {
                let Place {
                    repository,
                    worktree,
                } = &row.place;
                let (mut close, inactive) = self.inside(repository, worktree);
                close.extend(inactive);
                (row.clone(), self.heading_of(&row.place), close)
            })
            .collect();
        for (row, ..) in &going {
            self.bones.leaves(row.place.clone());
        }
        let daemons = self.daemons();
        cx.spawn_in(window, async move |this, cx| {
            let mut refused = Vec::new();
            for (Leaving { place, head, .. }, heading, close) in going {
                let (daemons, of) = (daemons.clone(), place.clone());
                let removing = cx.background_spawn(async move {
                    let Place {
                        repository,
                        worktree,
                    } = &of;
                    daemons.remove_finished(repository, worktree, &head, &close, delete_branches)
                });
                let removed = removing.await;
                let is_gone = removed.is_ok();
                if let Err(error) = removed {
                    refused.push((heading, describe(&error)));
                }
                let told = this.update_in(cx, |this, window, cx| {
                    let computer = this.computer_of(&place.repository);
                    this.bones.left(place, is_gone);
                    this.list_worktrees_of(computer, window, cx);
                });
                if told.is_err() {
                    return;
                }
            }
            let what = match &refused[..] {
                [] => return,
                [(heading, _)] => format!("{heading} was not fully removed"),
                several => format!("{} worktrees were not fully removed", several.len()),
            };
            let why = match &refused[..] {
                [(_, why)] => why.clone(),
                several => {
                    let each = several
                        .iter()
                        .map(|(heading, why)| format!("{heading}: {why}"));
                    each.collect::<Vec<_>>().join(". ")
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.say(Said::Refusal { what, why }, window, cx);
            });
        })
        .detach();
    }

    /// The question about them, with a box for each.
    pub(super) fn clearing_dialog(
        &self,
        clearing: &Clearing,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let going = self.leaving(clearing);
        let (title, agree) = match going[..] {
            [] => ("Remove worktrees?".to_owned(), "Remove".to_owned()),
            [one] => {
                let name = places::name(&one.place, self.worktree(&one.place));
                (format!("Remove {name}?"), "Remove 1 worktree".to_owned())
            }
            _ => (
                format!("Remove {} worktrees?", going.len()),
                format!("Remove {} worktrees", going.len()),
            ),
        };
        let has_tabs = going.iter().any(|row| {
            let (active, inactive) = self.inside(&row.place.repository, &row.place.worktree);
            !active.is_empty() || !inactive.is_empty()
        });
        let base = self.base_of(&clearing.repository);
        let now = now_unix_ms();
        let rows = clearing.rows.iter().enumerate().map(|(at, row)| {
            let can_go = self.still_goes(row);
            let about = if can_go {
                let remains = self.remains_of(&row.place);
                remains.and_then(|known| last_change(known.changed_unix_ms, now))
            } else {
                let who = runs_there(&self.strangers_in(&row.place));
                Some(who.unwrap_or_else(|| "changed since".to_owned()))
            };
            let is_at = clearing.at == Some(at);
            div()
                .id(("leaving", at))
                .named(&self.drawn, || format!("leaving:{}", row.place.worktree))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.accent.opacity(if is_at { 0.6 } else { 0. }))
                .when(!can_go, |row| row.text_color(colors.dim))
                .when(can_go, |row| {
                    row.cursor_pointer().on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.toggle_leaving(Some(at), cx);
                        },
                    ))
                })
                .child(if can_go {
                    tick_box(row.wanted, look)
                } else {
                    tick_box(false, look).border_color(colors.line)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(self.name_with_computer(&row.place))),
                )
                .children(about.map(|about| small(about).flex_shrink_0().text_color(colors.dim)))
        });
        let rows = div()
            .id("boxes")
            .named(&self.drawn, || "boxes".to_owned())
            .max_h(if look.compact { BOXES_WHEN_LOW } else { BOXES })
            .overflow_y_scroll()
            .track_scroll(&self.remaining.boxes)
            .flex()
            .flex_col()
            .children(rows);
        let is_at = clearing.at == Some(clearing.rows.len());
        let branches = div()
            .id("tick")
            .named(&self.drawn, || "tick".to_owned())
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(4.))
            .py(px(2.))
            .rounded(px(5.))
            .border_1()
            .border_color(colors.accent.opacity(if is_at { 0.6 } else { 0. }))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_leaving(Some(usize::MAX), cx);
            }))
            .child(tick_box(clearing.delete_branches, look))
            .child(if going.len() == 1 {
                "Delete its branch too"
            } else {
                "Delete their branches too"
            });
        let refuse = button("refuse", "Keep them", false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        let agree = main_button("agree", agree, !going.is_empty(), true, look)
            .named(&self.drawn, || "agree".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(true, window, cx);
            }));
        let tabs = if has_tabs { " Their tabs close." } else { "" };
        Self::dialog_content(
            title,
            asked(look)
                .child(format!(
                    "Everything committed there is in {base}, and nothing waits to be committed."
                ))
                .child(rows)
                .child(div().text_color(colors.dim).child(format!(
                    "Their folders are removed, with {IGNORED}.{tabs} {UNSEEN}"
                )))
                .child(branches),
            if self.takes_a_click() {
                TAKES_A_CLICK
            } else {
                "Enter agrees"
            },
            [Some(refuse), Some(agree)],
            look,
        )
    }

    /// What a worktree is called among those of all computers.
    fn name_with_computer(&self, place: &Place) -> String {
        let name = places::name(place, self.worktree(place));
        super::on_its_computer(name, &place.repository)
    }

    // --------------------------------------------- What is left goes on

    /// Asks whether to start an agent where work was left, and lets the user
    /// write what it is told.
    pub(crate) fn ask_to_take_up(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.answers(&place.repository) {
            self.reach_again(&place.repository, window, cx);
            return;
        }
        let runs = self.agent_to_start(&place.repository);
        let (Some(runs), Some(remains)) = (
            runs.filter(|_| self.is_left_unfinished(place)),
            self.remains_of(place),
        ) else {
            return;
        };
        let request = request_to_take_up(remains, &self.base_of(&place.repository));
        let inks = box_inks(self.look(window, cx));
        let text = cx.new(|cx| TextBox::new(&request, "What the agent is told", inks, cx));
        let subscription =
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                TextBoxEvent::Changed => cx.notify(),
                TextBoxEvent::Done => this.take_up(window, cx),
                TextBoxEvent::Cancelled => this.dismiss(window, cx),
            });
        self.prompt = None;
        self.naming = None;
        self.renaming = None;
        self.said = None;
        self.menu = None;
        window.focus(&text.focus_handle(cx), cx);
        self.remaining.taking_up = Some(TakingUp {
            place: place.clone(),
            runs,
            text,
            agreed: false,
            _subscription: subscription,
        });
        // Somebody can have come back since the last listing.
        self.list_worktrees_of(self.computer_of(&place.repository), window, cx);
        cx.notify();
    }

    /// Closes what asks it, with nothing started.
    pub(super) fn leave_it_there(&mut self) {
        self.remaining.taking_up = None;
    }

    /// Gives the keys to what the agent is told, while it is asked. Returns
    /// whether it is.
    pub(super) fn keep_what_is_told(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(taking_up) = &self.remaining.taking_up else {
            return false;
        };
        window.focus(&taking_up.text.focus_handle(cx), cx);
        true
    }

    /// While it is asked, every key is for that. Returns whether it is.
    pub(super) fn writes_what_is_told(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(taking_up) = &self.remaining.taking_up else {
            return false;
        };
        if taking_up.text.focus_handle(cx).is_focused(window) {
            return true;
        }
        // Something else took the keys: what answers is not lost for that.
        match key {
            "escape" => self.dismiss(window, cx),
            "enter" => self.take_up(window, cx),
            _ => {
                self.keep_what_is_told(window, cx);
            }
        }
        cx.stop_propagation();
        true
    }

    /// Starts the agent with what the user left in the box, once the daemon
    /// looked again and saw nobody there: who works without Gypaete tells
    /// nobody that they came back.
    fn take_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.remaining.taking_up.as_ref().map(|it| it.place.clone()) else {
            return;
        };
        if !self.is_left_unfinished(&place) {
            return;
        }
        let Some(taking_up) = &mut self.remaining.taking_up else {
            return;
        };
        if std::mem::replace(&mut taking_up.agreed, true) {
            return;
        }
        let asked = taking_up.text.entity_id();
        cx.notify();
        let computer = self.computer_of(&place.repository);
        let (daemons, of) = (self.daemons(), computer.clone());
        let listing = cx.background_spawn(async move { daemons.list(&of) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // The user thought better of it meanwhile.
                let is_asked = |it: &&mut TakingUp| it.text.entity_id() == asked;
                let Some(taking_up) = this.remaining.taking_up.as_mut().filter(is_asked) else {
                    return;
                };
                taking_up.agreed = false;
                match listed {
                    Ok((worktrees, repositories)) => {
                        this.take_worktrees(&computer, worktrees, repositories, window, cx);
                    }
                    Err(error) => {
                        let refusal = Said::Refusal {
                            what: "No agent was started".to_owned(),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                        return;
                    }
                }
                // The question says why it cannot be.
                if this.is_left_unfinished(&place)
                    && let Some(TakingUp { runs, text, .. }) = this.remaining.taking_up.take()
                {
                    let request = text.read(cx).text().trim().to_owned();
                    this.open_tab_asking(&place, &runs, &request, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Why work cannot be taken up any more.
    fn why_not_taken_up(&self, place: &Place) -> String {
        let why = match runs_there(&self.strangers_in(place)) {
            Some(who) => format!("Somebody is at work there: {who}."),
            None if self.others_may_work_in(place) => {
                "Something changed there a moment ago: somebody may be at work.".to_owned()
            }
            None => "It is no longer as it was.".to_owned(),
        };
        format!("{why} No agent is started.")
    }

    pub(super) fn taking_up_dialog(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let TakingUp {
            place,
            runs,
            text,
            agreed,
            ..
        } = self.remaining.taking_up.as_ref()?;
        let colors = look.colors;
        let remains = self.remains_of(place).cloned().unwrap_or_default();
        text.update(cx, |text, _| text.fit(box_inks(look)));
        let focus = text.focus_handle(cx);
        let agent = match runs {
            Runs::Agent { label, .. } => label.as_str(),
            Runs::Terminal => "it",
        };
        let is_free = self.is_left_unfinished(place);
        let can_start = is_free && !agreed;
        let refuse = button("refuse", "Not now", false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.dismiss(window, cx)));
        let agree = main_button("agree", format!("Start {agent}"), can_start, false, look)
            .named(&self.drawn, || "agree".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.take_up(window, cx)));
        let content = asked(look)
            .child(if is_free {
                format!(
                    "{} {} Nothing is deleted.",
                    nobody_since(remains.changed_unix_ms, now_unix_ms()),
                    left_in_a_sentence(&remains, &self.base_of(&place.repository)),
                )
            } else {
                self.why_not_taken_up(place)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(small("The agent is told").ours().text_color(colors.dim))
                    .child(
                        div()
                            .id("told")
                            .named(&self.drawn, || "told".to_owned())
                            .relative()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(colors.accent)
                            .cursor_text()
                            .on_click(move |_, window, cx| window.focus(&focus, cx))
                            .child(text.clone()),
                    ),
            );
        Some(Self::dialog_content(
            format!("Take up {}?", self.name_with_computer(place)),
            content,
            if is_free {
                "Enter starts it, Esc cancels"
            } else {
                "Esc closes this"
            },
            [Some(refuse), Some(agree)],
            look,
        ))
    }

    /// Whether the daemon is being asked for the worktrees.
    #[cfg(test)]
    pub(crate) fn is_listing(&self) -> bool {
        self.listing
    }

    /// What the agent would be told, as the tests read it.
    #[cfg(test)]
    pub(crate) fn told_to_take_up(&self, cx: &gpui::App) -> Option<String> {
        let taking_up = self.remaining.taking_up.as_ref()?;
        Some(taking_up.text.read(cx).text().to_owned())
    }
}

/// What is said of the line that stands for them.
const NOTHING_LEFT: &str = "nothing left to do there";
const REMOVE: &str = "Remove";

/// What goes with a folder, and that git says nothing of.
pub(super) const IGNORED: &str = "all that git ignores there, such as builds or a .env";

/// What the user has to know before worktrees go that nobody said to be
/// finished.
pub(super) const UNSEEN: &str = "No program was seen there. An agent that only reads or thinks \
                                 cannot be seen: keep its worktree if you know of one.";

fn finished_in_words(count: usize) -> String {
    format!("{count} merged")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(commits: u64, files: u64) -> Remains {
        Remains {
            commits,
            files,
            ..Remains::default()
        }
    }

    #[test]
    fn what_was_left_is_said_in_words() {
        assert_eq!(left_in_words(&left(2, 1)), "2 commits, 1 file");
        assert_eq!(left_in_words(&left(0, 3)), "3 files");
        let said = |commits, files| left_in_a_sentence(&left(commits, files), "main");
        assert_eq!(
            said(2, 1),
            "2 commits are not in main, and 1 file is not committed."
        );
        assert_eq!(said(1, 0), "1 commit is not in main.");
        assert_eq!(said(0, 2), "2 files are not committed.");
    }

    #[test]
    fn an_agent_is_only_told_of_what_there_is() {
        let asked = |commits, files| request_to_take_up(&left(commits, files), "main");
        assert!(asked(2, 1).contains(
            "Read the 2 commits that main does not have and what is not committed (1 file), say"
        ));
        assert!(asked(1, 0).contains("Read the commit that main does not have, say"));
        assert!(asked(0, 2).contains("Read what is not committed (2 files), say"));
    }

    #[test]
    fn when_it_last_changed_is_said_in_days_after_one() {
        let hour = 3_600_000;
        let now = 100 * 24 * hour;
        let last = |ago: u64| last_change(now - ago, now).expect("it is known");
        assert_eq!(last(2 * hour), "last change 2 h ago");
        assert_eq!(last(30 * hour), "last change yesterday");
        assert_eq!(last(50 * hour), "last change 2 days ago");
        assert_eq!(last_change(0, now), None);
        assert_eq!(nobody_since(0, now), "Nobody was seen at work there.");
        assert_eq!(
            nobody_since(now - 30 * hour, now),
            "Nobody was seen at work there since yesterday."
        );
    }

    #[test]
    fn the_arrows_go_through_the_boxes_and_stop_at_both_ends() {
        let row = |name: &str| Leaving {
            place: Place::new("app", name),
            head: String::new(),
            wanted: true,
        };
        let mut clearing = Clearing {
            rows: vec![row("a"), row("b")],
            ..Clearing::default()
        };
        let mut go = |down| {
            clearing.step(down);
            clearing.at
        };
        assert_eq!([go(true), go(true), go(true)], [Some(0), Some(1), Some(2)]);
        assert_eq!([go(true), go(false)], [Some(2), Some(1)]);
    }
}
