//! The page of all projects (ADR 0065): what waits for the user in any of
//! them, then a line for each, above the projects in the list.
//!
//! It says nothing that the page of a project does not: each line is made of
//! what the daemon tells of that repository at a glance and of what the
//! window follows already. The daemon is asked for one repository at a time,
//! and for no more than [`AT_ONCE`] of the same computer together, since a
//! large one takes seconds to read: the names, the agents and what waits are
//! there at once, and each line is filled as its answer comes.
//!
//! All are asked for when the page is shown and when a daemon is back. While
//! it is shown, only those whose worktrees changed or where an agent stopped
//! working are asked for again, and those that were read a while ago when the
//! user comes back to the window: never on a timer.

mod view;

pub(in crate::workspace) use view::HOME_CELL;

use std::time::Duration;

use gpui::{Context, ListAlignment, ListOffset, ListState, Window};
use gypaete_client::{SessionId, WorktreeInfo};

use super::BEYOND;
use crate::computers::computer_of;
use crate::places::{self, Place};
use crate::prose::Block;
use crate::workspace::{End, Workspace};

/// How many repositories a computer is asked for together.
const AT_ONCE: usize = 2;
/// What was read of a project is good enough for this long when the user
/// comes back to the window: going from one window to another reads nothing.
const FRESH: Duration = Duration::from_secs(60);
/// How many cards of what waits are shown before the others are asked for,
/// and where they are one under the other: the projects are seen under them.
const CARDS: usize = 6;
const CARDS_IN_A_COLUMN: usize = 3;
/// What is above the projects in the rows of the page: its title, and what
/// waits. What adds a project is after them.
const ABOVE: usize = 2;
/// A sentence longer than this is cut.
const LONGEST_ABOUT: usize = 160;

/// Something that waits for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Waits {
    /// An agent that cannot go on.
    Agent(SessionId),
    Question(u64),
    /// A worktree whose work is ready to be merged.
    Ready(Place),
}

/// What the keyboard goes through on the page, from its top to its bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Waits(Waits),
    /// The cards that are not shown.
    More,
    Project(String),
    Add,
}

/// The page of all projects, as the window keeps it.
pub(super) struct Home {
    /// It is shown. The settings can be over it, and the page of a project
    /// under it.
    open: bool,
    /// The page of a project was opened from it, and goes back to it.
    behind: bool,
    /// What the keyboard is on.
    chosen: Option<Target>,
    /// All the cards of what waits are shown.
    unfolded: bool,
    /// The repositories that are still to be asked for.
    to_read: Vec<String>,
    rows: ListState,
}

impl Default for Home {
    fn default() -> Self {
        Self {
            open: false,
            behind: false,
            chosen: None,
            unfolded: false,
            to_read: Vec::new(),
            rows: ListState::new(ABOVE + 1, ListAlignment::Top, BEYOND),
        }
    }
}

impl Home {
    pub(super) fn leave(&mut self) {
        self.open = false;
        self.behind = false;
        self.to_read.clear();
    }

    pub(super) fn is_behind(&self) -> bool {
        self.behind
    }

    pub(super) fn stay_behind(&mut self, behind: bool) {
        self.behind = behind;
    }

    /// Has the list hold so many projects: what it is scrolled to stays.
    fn hold(&self, projects: usize) {
        let held = self.rows.item_count() - ABOVE - 1;
        if projects > held {
            self.rows
                .splice(ABOVE + held..ABOVE + held, projects - held);
        } else if projects < held {
            self.rows.splice(ABOVE + projects..ABOVE + held, 0);
        }
    }
}

/// What a README says its project is: the first sentence of its first
/// paragraph. Nothing when it starts with no words.
pub(super) fn about(readme: &[Block]) -> Option<String> {
    let text = readme.iter().find_map(|block| match block {
        Block::Paragraph(words) | Block::Quote(words) => {
            let text = words.text.split_whitespace().collect::<Vec<_>>().join(" ");
            text.contains(char::is_alphabetic).then_some(text)
        }
        _ => None,
    })?;
    // A point ends a sentence when another one starts after it: that of
    // "e.g." and of a number does not.
    let ends = text.match_indices(". ").find(|(at, _)| {
        let next = text[at + 2..].chars().next();
        next.is_some_and(char::is_uppercase)
    });
    let sentence = ends.map_or(text.as_str(), |(at, _)| &text[..at]);
    let sentence = sentence.strip_suffix('.').unwrap_or(sentence);
    let mut short: String = sentence.chars().take(LONGEST_ABOUT).collect();
    if short.len() < sentence.len() {
        short.push('…');
    }
    Some(short)
}

impl Workspace {
    /// Whether the page of all projects is open, whether the settings are
    /// over it or not.
    pub(crate) fn home_open(&self) -> bool {
        self.projects.home.open
    }

    pub(crate) fn home_shown(&self) -> bool {
        self.home_open() && !self.in_settings
    }

    /// Opens the page of all projects, from its top. What was shown stays
    /// under it.
    pub(crate) fn open_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = &mut self.projects.home;
        home.chosen = None;
        home.unfolded = false;
        home.behind = false;
        home.rows.scroll_to(ListOffset::default());
        self.show_home(window, cx);
    }

    fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.in_settings = false;
        self.projects.home.open = true;
        self.refresh_home(window, cx);
        // What is typed is not for the terminal that is hidden.
        self.show_selection(window, cx);
    }

    /// Goes back to it from the page of a project, as it was left. `place`
    /// is what was shown before both.
    pub(super) fn back_to_home(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_pages();
        self.selection = self.tab_to_show(&place);
        self.place = place;
        self.show_home(window, cx);
    }

    /// Closes it: what is under it is shown.
    pub(in crate::workspace) fn close_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.projects.home.leave();
        self.refresh_project(window, cx);
        self.show_selection(window, cx);
    }

    pub(in crate::workspace) fn toggle_home(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.home_shown() {
            self.close_home(window, cx);
        } else {
            self.open_home(window, cx);
        }
    }

    /// Leaves the pages of a place that is gone. That of all projects is of
    /// none: it stays.
    pub(in crate::workspace) fn leave_the_page_of_what_is_gone(&mut self) {
        if self.home_open() {
            self.projects.open = false;
            self.projects.from = None;
        } else {
            self.leave_pages();
        }
    }

    // --------------------------------------------------------- What is read

    /// The projects, in the order of the list: one that two computers have
    /// is there once.
    fn home_projects(&self) -> Vec<String> {
        let mut projects: Vec<String> = Vec::new();
        for name in places::repositories(&self.worktrees) {
            let name = self.others.shown_as(name);
            if !projects.iter().any(|known| known == name) {
                projects.push(name.to_owned());
            }
        }
        projects
    }

    /// Asks for all of them again.
    pub(super) fn refresh_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let projects = self.home_projects();
        self.read_for_home(projects, window, cx);
    }

    /// The user is back at the window: asks for those that were read a while
    /// ago.
    pub(super) fn refresh_what_is_old(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mut projects = self.home_projects();
        projects.retain(|project| {
            let read = self.projects.told.get(project).and_then(|told| told.read);
            read.is_none_or(|read| now.saturating_duration_since(read) > FRESH)
        });
        self.read_for_home(projects, window, cx);
    }

    /// Asks for those of a computer that answers again.
    pub(in crate::workspace) fn refresh_home_of(
        &mut self,
        computer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut projects = self.home_projects();
        projects.retain(|project| computer_of(project) == computer);
        self.read_for_home(projects, window, cx);
    }

    /// Asks for those of a computer that are not as they were in `before`,
    /// or that nothing was told of yet.
    pub(super) fn refresh_home_where_it_changed(
        &mut self,
        computer: Option<&str>,
        before: &[WorktreeInfo],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut projects = self.home_projects();
        projects.retain(|project| {
            let its = |known: &&WorktreeInfo| known.repository == *project;
            let is_new = self.projects.told.get(project).is_none_or(|told| {
                told.overview.is_none() && told.trouble.is_none() && !told.listing.is_busy()
            });
            computer_of(project) == computer
                && (is_new
                    || !before
                        .iter()
                        .filter(its)
                        .eq(self.worktrees.iter().filter(its)))
        });
        self.read_for_home(projects, window, cx);
    }

    /// Has some projects asked for, each when it is its turn. Nothing when
    /// the page is not open.
    pub(super) fn read_for_home(
        &mut self,
        projects: impl IntoIterator<Item = String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.home_open() {
            return;
        }
        let to_read = &mut self.projects.home.to_read;
        for project in projects {
            if !to_read.contains(&project) {
                to_read.push(project);
            }
        }
        self.read_next(window, cx);
    }

    /// Asks for the next projects, as far as their computers are not busy
    /// with others. One that is not where it was, or whose computer does not
    /// answer, is not asked for: what is known of it says so.
    pub(super) fn read_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut later = Vec::new();
        for project in std::mem::take(&mut self.projects.home.to_read) {
            if self.is_missing(&Place::new(&project, "")) || !self.answers(&project) {
                continue;
            }
            let computer = computer_of(&project);
            let told = self.projects.told.iter();
            let busy = told
                .filter(|(name, told)| computer_of(name) == computer && told.listing.is_busy())
                .count();
            if busy < AT_ONCE {
                self.read_project(project, window, cx);
            } else {
                later.push(project);
            }
        }
        self.projects.home.to_read = later;
    }

    /// Something else is known of a project: its line can be higher.
    pub(super) fn home_was_told(&self, project: &str) {
        if !self.home_open() {
            return;
        }
        let mut projects = self.home_projects().into_iter();
        let row = projects.position(|known| known == project);
        let rows = &self.projects.home.rows;
        if let Some(row) = row.map(|at| at + ABOVE)
            && row < rows.item_count()
        {
            rows.remeasure_items(row..row + 1);
        }
    }

    // -------------------------------------------------------- What waits

    /// All that waits for the user: the questions, once for each agent, the
    /// agents that cannot go on, and the work that is ready to be merged.
    fn what_waits(&self) -> Vec<Waits> {
        let mut waits = Vec::new();
        let mut asking = Vec::new();
        for question in self.pending().filter(|question| question.is_open()) {
            if let Some(session) = &question.session {
                if asking.contains(&session) {
                    continue;
                }
                asking.push(session);
            }
            waits.push(Waits::Question(question.id));
        }
        let blocked = self.blocked().map(|session| &session.id);
        waits.extend(
            blocked
                .filter(|session| !asking.contains(session))
                .map(|session| Waits::Agent(session.clone())),
        );
        let worktrees = self.worktrees.iter().map(Place::of_worktree);
        waits.extend(
            worktrees
                .filter(|place| self.waits_to_be_merged(place))
                .map(Waits::Ready),
        );
        waits
    }

    /// Whether the user is what the work of a worktree waits for: not its
    /// review, nor a merge that goes by itself.
    fn waits_to_be_merged(&self, place: &Place) -> bool {
        self.end_of(place) == Some(End::Ready)
            && !self.review_at_work(place)
            && !self.merges_once_reviewed(place)
            && !self.is_being_merged(place)
    }

    /// Goes where something that waits is answered.
    fn go_to_what_waits(&mut self, waits: &Waits, window: &mut Window, cx: &mut Context<Self>) {
        match waits {
            Waits::Agent(session) => self.select(session.clone(), window, cx),
            Waits::Question(id) => self.go_to_question(*id, window, cx),
            Waits::Ready(place) => self.visit(place.clone(), window, cx),
        }
    }

    fn show_all_that_waits(&mut self, cx: &mut Context<Self>) {
        self.projects.home.unfolded = true;
        self.projects.home.chosen = None;
        cx.notify();
    }

    // ------------------------------------------------------------ The keys

    /// What the keyboard goes through, in its order.
    fn targets(&self) -> Vec<Target> {
        let (shown, more) = self.cards();
        let cards = shown.into_iter().map(Target::Waits);
        let more = (more > 0).then_some(Target::More);
        let projects = self.home_projects().into_iter().map(Target::Project);
        cards
            .chain(more)
            .chain(projects)
            .chain([Target::Add])
            .collect()
    }

    /// What waits that has a card, and how many have none.
    fn cards(&self) -> (Vec<Waits>, usize) {
        let mut waits = self.what_waits();
        let shown = if self.projects.home.unfolded {
            waits.len()
        } else if self.beside.room < view::CARDS_SIDE_BY_SIDE {
            CARDS_IN_A_COLUMN
        } else {
            CARDS
        };
        let more = waits.len().saturating_sub(shown);
        waits.truncate(waits.len() - more);
        (waits, more)
    }

    /// Takes a key for the page: the arrows go through it, and Enter opens
    /// what they are on. Returns whether it was one.
    pub(in crate::workspace) fn home_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let targets = self.targets();
        let chosen = self.projects.home.chosen.as_ref();
        let at = chosen.and_then(|chosen| targets.iter().position(|it| it == chosen));
        if key == "enter" {
            let Some(target) = at.map(|at| targets[at].clone()) else {
                return false;
            };
            self.open_target(&target, window, cx);
            return true;
        }
        let Some(next) = next_target(&targets, at, key) else {
            return matches!(key, "up" | "down" | "left" | "right");
        };
        let cards = targets.iter().take_while(|it| it.is_card()).count();
        let row = match next.checked_sub(cards) {
            Some(under) => ABOVE + under,
            None => ABOVE - 1,
        };
        self.projects.home.chosen = Some(targets[next].clone());
        // The first ones are read with the title that is above them.
        if next == 0 {
            self.projects.home.rows.scroll_to(ListOffset::default());
        } else {
            self.projects.home.rows.scroll_to_reveal_item(row);
        }
        cx.notify();
        true
    }

    fn open_target(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        // Where the keyboard is when one comes back.
        self.projects.home.chosen = Some(target.clone());
        match target {
            Target::Waits(waits) => self.go_to_what_waits(waits, window, cx),
            Target::More => self.show_all_that_waits(cx),
            Target::Project(project) => {
                self.reach_again(project, window, cx);
                self.open_project(project, window, cx);
            }
            Target::Add => self.ask_for_repository(window, cx),
        }
    }

    // ----------------------------------------------------------- For tests

    /// The projects whose computer told of them.
    #[cfg(test)]
    pub(crate) fn home_told(&self) -> Vec<String> {
        let mut projects = self.home_projects();
        projects.retain(|project| {
            let told = self.projects.told.get(project);
            told.is_some_and(|told| told.overview.is_some())
        });
        projects
    }

    /// How many are being asked for now, and how many wait for their turn.
    #[cfg(test)]
    pub(crate) fn home_reads(&self) -> (usize, usize) {
        let told = self.projects.told.values();
        let busy = told.filter(|told| told.listing.is_busy()).count();
        (busy, self.projects.home.to_read.len())
    }

    /// Shows a project as with a daemon that could not tell of it: one that
    /// is older than this window, or for a reason.
    #[cfg(test)]
    pub(crate) fn home_has_trouble(&mut self, project: &str, why: Option<&str>) {
        let trouble = match why {
            None => super::Trouble::TooOld,
            Some(why) => super::Trouble::Failed(why.to_owned()),
        };
        let told = super::Told {
            trouble: Some(trouble),
            ..super::Told::default()
        };
        self.projects.told.insert(project.to_owned(), told);
    }
}

impl Target {
    /// Whether it is among the cards at the top.
    fn is_card(&self) -> bool {
        matches!(self, Self::Waits(_) | Self::More)
    }
}

/// Where an arrow goes from `at`. The cards are beside one another: left and
/// right go through them, up and down past them.
fn next_target(targets: &[Target], at: Option<usize>, key: &str) -> Option<usize> {
    let cards = targets.iter().take_while(|it| it.is_card()).count();
    let last = targets.len().checked_sub(1)?;
    let Some(at) = at else {
        return matches!(key, "down" | "right" | "up" | "left").then_some(0);
    };
    match key {
        "right" if at + 1 < cards => Some(at + 1),
        "left" if at > 0 && at < cards => Some(at - 1),
        "down" if at < cards => Some(cards.min(last)),
        "down" if at < last => Some(at + 1),
        "up" if at == cards && cards > 0 => Some(0),
        "up" if at > cards => Some(at - 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prose;

    #[test]
    fn a_project_is_what_the_first_sentence_of_its_readme_says() {
        let says = |text: &str| about(&prose::readme("README.md", text));
        assert_eq!(
            says("# Harbor\n\nKeeps the **boats** in order. It has more to say.\n").as_deref(),
            Some("Keeps the boats in order")
        );
        // Not the end of a sentence.
        assert_eq!(
            says("Reads formats, e.g. plain text, v. 2 only").as_deref(),
            Some("Reads formats, e.g. plain text, v. 2 only")
        );
        // Its title, its pictures and its code say nothing of it.
        let without_words = "# Harbor\n\n![A badge](https://ci.example/b.svg)\n\n```\nrun\n```\n";
        assert_eq!(says(without_words), None);
        assert_eq!(says(""), None);
        let long = says(&"word ".repeat(100)).expect("it says something");
        assert_eq!(long.chars().count(), LONGEST_ABOUT + 1);
    }

    #[test]
    fn the_arrows_go_through_the_cards_and_then_the_projects() {
        let project = |name: &str| Target::Project(name.to_owned());
        let card = |id| Target::Waits(Waits::Question(id));
        let targets = [card(1), card(2), project("a"), project("b"), Target::Add];
        let next = |at, key| next_target(&targets, at, key);
        assert_eq!(next(None, "down"), Some(0));
        assert_eq!(next(Some(0), "right"), Some(1));
        assert_eq!(next(Some(1), "right"), None);
        assert_eq!(next(Some(0), "down"), Some(2));
        assert_eq!(next(Some(2), "up"), Some(0));
        assert_eq!(next(Some(2), "right"), None);
        assert_eq!(next(Some(3), "down"), Some(4));
        assert_eq!(next(Some(4), "down"), None);
        assert_eq!(next(Some(0), "x"), None);
        // Without a card, and without a project.
        assert_eq!(next_target(&targets[2..], Some(0), "up"), None);
        assert_eq!(next_target(&targets[4..], None, "down"), Some(0));
        assert_eq!(next_target(&targets[4..], Some(0), "down"), None);
    }

    #[test]
    fn the_list_holds_the_projects_there_are() {
        let home = Home::default();
        for projects in [3, 15, 2, 0] {
            home.hold(projects);
            assert_eq!(home.rows.item_count(), ABOVE + projects + 1);
        }
    }
}
