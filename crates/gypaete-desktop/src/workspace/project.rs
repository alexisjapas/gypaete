//! The page of a project (ADR 0065): what a click on the name of a
//! repository opens, in the place of the terminals.
//!
//! It puts together what the window is told already, the working trees, the
//! sessions and what waits for the user, with what the daemon tells of the
//! repository at a glance: its branches, how much was committed lately and
//! its README. That is asked of the computer whose repository it is, this
//! one when it has it: the branches of the same repository on another
//! computer are not shown, only its worktrees and its agents are.
//!
//! It is asked for when the page is opened, and again while it is open when
//! its worktrees changed, when an agent there stopped working and when the
//! user comes back to the window: never on a timer.
//!
//! In a project that has topics (ADR 0066), where they stand comes first,
//! right after what waits for the user; how much was committed lately comes
//! after the work.
//!
//! The page is that of the repository of the place that is shown, which is
//! its main working tree meanwhile: the tabs above it are those of that one.

mod graph;
mod topics;
mod view;

pub(super) use view::{NAME_PADDING, name_shown};

use std::collections::HashMap;

use gpui::{AppContext as _, Context, ListAlignment, ListState, Pixels, Window, px};
use gypaete_client::Overview;

use self::topics::Topics;
use super::Workspace;
use super::others::Listing;
use crate::computers::computer_of;
use crate::describe;
use crate::places::Place;
use crate::prose::{self, Block};
use crate::zoom;

/// How much is drawn beyond what is seen of the page.
const BEYOND: Pixels = px(800.);

/// What the page is made of, from its top to its bottom: this is the order
/// they are in, and what is not there now takes no room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Head,
    Waiting,
    /// The topics, as a graph or a board.
    Topics,
    /// The one that is looked at, and the agents at work.
    Topic,
    Work,
    /// What was committed lately, when the topics are what comes first.
    Activity,
    Branches,
    /// Followed by the blocks of its text.
    Readme,
}

const SECTIONS: [Section; 8] = [
    Section::Head,
    Section::Waiting,
    Section::Topics,
    Section::Topic,
    Section::Work,
    Section::Activity,
    Section::Branches,
    Section::Readme,
];

/// What the list of the page has at a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Section(Section),
    /// A block of the README, by its number.
    Block(usize),
}

/// The row the README starts at, with what it is called.
fn readme_row() -> usize {
    let mut sections = SECTIONS.iter();
    let at = sections.position(|section| *section == Section::Readme);
    at.unwrap_or(SECTIONS.len())
}

/// What is at a row of the page when the README has so many `blocks`.
fn part_at(row: usize, blocks: usize) -> Option<Part> {
    let readme = readme_row();
    let section = |at: usize| SECTIONS.get(at).copied().map(Part::Section);
    if row <= readme {
        section(row)
    } else if row <= readme + blocks {
        Some(Part::Block(row - readme - 1))
    } else {
        section(row - blocks)
    }
}

/// The README of a repository, cut into its blocks.
#[derive(Debug, PartialEq, Eq)]
struct Readme {
    name: String,
    blocks: Vec<Block>,
    /// There is more of it than what is here.
    cut: bool,
}

/// What the daemon told of a repository, as of the last time.
struct Told {
    listing: Listing,
    /// `None` until it told it. Its README is beside.
    overview: Option<Overview>,
    readme: Option<Readme>,
    topics: Topics,
    /// Why it could not the last time.
    trouble: Option<Trouble>,
    rows: ListState,
    /// The zoom the rows were measured with.
    zoom: zoom::Measured,
}

impl Default for Told {
    fn default() -> Self {
        Self {
            listing: Listing::default(),
            overview: None,
            readme: None,
            topics: Topics::default(),
            trouble: None,
            rows: ListState::new(SECTIONS.len(), ListAlignment::Top, BEYOND),
            zoom: zoom::Measured::default(),
        }
    }
}

impl Told {
    fn blocks(&self) -> &[Block] {
        self.readme.as_ref().map_or(&[], |readme| &readme.blocks)
    }

    /// Says that a section is no longer as high as it was.
    fn remeasure(&self, section: Section) {
        if let Some(row) = SECTIONS.iter().position(|it| *it == section) {
            self.rows.remeasure_items(row..row + 1);
        }
    }

    fn take_readme(&mut self, readme: Option<Readme>) {
        if self.readme == readme {
            return;
        }
        let first = readme_row() + 1;
        // The user stays where they are in what is above it.
        let before = first..first + self.blocks().len();
        self.readme = readme;
        self.rows.splice(before, self.blocks().len());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Trouble {
    /// The daemon is older than this window.
    TooOld,
    Failed(String),
}

#[derive(Default)]
pub(super) struct Projects {
    /// The page is open. The settings can be over it.
    open: bool,
    /// The topics are shown as a board, and not as a graph.
    pub(super) board: bool,
    /// The place it was opened from, which is shown again once it is closed.
    from: Option<Place>,
    /// By the name the window gives the repository.
    told: HashMap<String, Told>,
}

impl Projects {
    /// The topics as a board, or as a graph.
    pub(super) fn shown_as(board: bool) -> Self {
        Self {
            board,
            ..Self::default()
        }
    }
}

impl Workspace {
    /// The project whose page is open, whether the settings are over it or
    /// not. There is none for a repository that is not where it was: what
    /// is shown then says so.
    pub(crate) fn project_open(&self) -> Option<&str> {
        let place = &self.place;
        let is_one = self.projects.open && !place.is_loose() && !place.is_attached();
        (is_one && !self.is_missing(place)).then_some(place.repository.as_str())
    }

    /// The project whose page is shown.
    pub(crate) fn project_shown(&self) -> Option<&str> {
        self.project_open().filter(|_| !self.in_settings)
    }

    /// Whether a page is in the place of the terminals: the settings, the
    /// other computers or a project.
    pub(crate) fn in_page(&self) -> bool {
        self.in_settings || self.project_shown().is_some()
    }

    /// Whether what is shown is a place itself, and not the page of its
    /// project.
    pub(super) fn shows_place(&self, place: &Place) -> bool {
        self.place == *place && self.project_open().is_none()
    }

    /// Leaves the pages for something else that is shown.
    pub(super) fn leave_pages(&mut self) {
        self.in_settings = false;
        self.projects.open = false;
        self.projects.from = None;
    }

    /// Opens the page of a project. A repository the daemon does not list,
    /// or that is not where it was, has none: its main working tree is
    /// shown, which says what can be done.
    pub(crate) fn open_project(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = Place::new(repository, "");
        if self.worktree(&main).is_none_or(|known| known.missing) {
            self.visit(main, window, cx);
            return;
        }
        let from = match self.project_open() {
            Some(_) => self.projects.from.take(),
            None => Some(self.place.clone()),
        };
        self.leave_pages();
        self.projects.open = true;
        self.projects.from = from;
        self.selection = self.tab_to_show(&main);
        self.place = main;
        let told = self.projects.told.entry(repository.to_owned());
        told.or_default()
            .rows
            .scroll_to(gpui::ListOffset::default());
        self.refresh_project(window, cx);
        // What is typed is not for the terminal that is hidden.
        window.focus(&self.focus_handle, cx);
        self.show_title(window);
        cx.notify();
    }

    /// Closes the page of a project: the place it was opened from is shown.
    pub(super) fn close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.projects.from.take();
        let is_there = |place: &Place| {
            place.is_loose() || self.worktree(place).is_some() || self.last_look_at(place).is_some()
        };
        let place = from.filter(is_there).unwrap_or_else(|| self.place.clone());
        self.select_place(place, window, cx);
    }

    /// Asks the daemon again for what the page that is open shows, if one
    /// is, away from the UI thread. One question at a time.
    pub(super) fn refresh_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repository) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&repository) {
            return;
        }
        let told = self.projects.told.entry(repository.clone()).or_default();
        if !told.listing.begins() {
            return;
        }
        let daemons = self.daemons();
        let asked = repository.clone();
        let reading = cx.background_spawn(async move {
            let mut overview = daemons.read_overview(&asked)?;
            let readme = overview.readme.take().map(|readme| Readme {
                blocks: prose::readme(&readme.name, &readme.text),
                name: readme.name,
                cut: readme.cut,
            });
            Ok((overview, readme))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read: Result<_, gypaete_client::ClientError> = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let told = this.projects.told.entry(repository.clone()).or_default();
                let again = told.listing.ends();
                match read {
                    Ok((overview, readme)) => {
                        told.take_readme(readme);
                        told.topics.take(overview.topics.as_ref());
                        told.overview = Some(overview);
                        told.trouble = None;
                        this.settle_the_topic(&repository);
                    }
                    Err(error) if error.is_unsupported() => {
                        told.trouble = Some(Trouble::TooOld);
                    }
                    Err(error) => {
                        let trouble = Some(Trouble::Failed(describe(&error)));
                        // It may be that it is not where it was. Asked once:
                        // what is listed has this asked again.
                        if told.trouble != trouble {
                            told.trouble = trouble;
                            let computer = this.computer_of(&repository);
                            this.list_worktrees_of(computer, window, cx);
                        }
                    }
                }
                if again && this.project_open() == Some(&repository) {
                    this.refresh_project(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The same, if the page is that of a repository of a computer.
    pub(super) fn refresh_project_of(
        &mut self,
        computer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .project_open()
            .is_some_and(|open| computer_of(open) == computer)
        {
            self.refresh_project(window, cx);
        }
    }

    /// What the daemon told of the project whose page is shown, for the
    /// tests to see.
    #[cfg(test)]
    pub(crate) fn project_told(&self) -> Option<&Overview> {
        let told = self.projects.told.get(self.project_shown()?)?;
        told.overview.as_ref()
    }

    /// Whether its daemon said that it does not know of projects.
    #[cfg(test)]
    pub(crate) fn project_has_trouble(&self) -> bool {
        let told = self
            .project_shown()
            .map(|name| self.projects.told.get(name));
        told.flatten().is_some_and(|told| told.trouble.is_some())
    }

    /// Shows the project that is open as with a daemon older than this
    /// window.
    #[cfg(test)]
    pub(crate) fn project_of_an_older_daemon(&mut self) {
        let told = Told {
            trouble: Some(Trouble::TooOld),
            ..Told::default()
        };
        self.projects
            .told
            .insert(self.place.repository.clone(), told);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blocks_of_the_readme_are_under_its_title() {
        let parts = |blocks: usize| -> Vec<Part> {
            (0..=SECTIONS.len() + blocks)
                .map_while(|row| part_at(row, blocks))
                .collect()
        };
        let sections = SECTIONS.map(Part::Section);
        assert_eq!(parts(0), sections);
        let with_two = parts(2);
        assert_eq!(with_two.len(), SECTIONS.len() + 2);
        let title = Part::Section(Section::Readme);
        let at = with_two.iter().position(|part| *part == title);
        let at = at.expect("it has its title");
        assert_eq!(with_two[at + 1..at + 3], [Part::Block(0), Part::Block(1)]);
    }
}
