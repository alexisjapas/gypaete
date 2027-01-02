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

mod auto;
mod conversation;
mod graph;
mod home;
mod light;
mod setup;
pub(super) mod several;
mod topics;
mod tries;
mod version;
mod view;

pub(super) use conversation::Conversation;
pub(crate) use conversation::Spot;
pub(super) use home::HOME_CELL;
pub(crate) use several::Several;
pub(super) use view::{AROUND, NAME_PADDING, WIDE, name_shown};

use std::collections::HashMap;
use std::time::Instant;

use gpui::{AppContext as _, Context, ListAlignment, ListState, Pixels, Window};
use gypaete_client::{Overview, WorktreeInfo};

use self::home::Home;
use self::topics::Topics;
use self::tries::Tries;
use super::Workspace;
use crate::computers::computer_of;
use crate::describe;
use crate::places::Place;
use crate::prose::{self, Block};
use crate::tried::Tried;
use crate::zoom;
use gypaete_client::Listing;

/// How much is drawn beyond what is seen of the page.
const BEYOND: Pixels = gpui::px(800.);

/// What the page is made of, from its top to its bottom: this is the order
/// they are in, and what is not there now takes no room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Head,
    /// What is set up, in the place of all that follows.
    Setup,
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

const SECTIONS: [Section; 9] = [
    Section::Head,
    Section::Setup,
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
    /// What the README says it is, in one line.
    about: Option<String>,
    topics: Topics,
    /// When it was told the last time.
    read: Option<Instant>,
    /// Why it could not the last time.
    trouble: Option<Trouble>,
    setup: setup::Shown,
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
            about: None,
            read: None,
            topics: Topics::default(),
            trouble: None,
            setup: setup::Shown::default(),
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
    /// What is set up is shown in the place of the rest of the page.
    setup: bool,
    /// Agents are being started on several topics.
    starting: bool,
    /// The place it was opened from, which is shown again once it is closed.
    from: Option<Place>,
    /// By the name the window gives the repository.
    told: HashMap<String, Told>,
    /// The page of all of them.
    home: Home,
    /// What was found by trying what topics have the user try.
    pub(super) tries: Tries,
    /// The one with the agent of the main working tree, on the page.
    pub(super) conversation: Conversation,
}

impl Projects {
    /// The topics as a board, or as a graph, with what was tried of them, and
    /// the conversation as it was left: put away or not, and with its share of
    /// the room.
    pub(super) fn shown_as(board: bool, tried: Tried, away: bool, share: Option<f32>) -> Self {
        Self {
            board,
            tries: Tries::new(tried),
            conversation: Conversation::kept(away, share),
            ..Self::default()
        }
    }
}

impl Workspace {
    /// The project whose page is open, whether the settings are over it or
    /// not. There is none for a repository that is not where it was: what
    /// is shown then says so.
    pub(crate) fn project_open(&self) -> Option<&str> {
        self.project_beneath().filter(|_| !self.home_open())
    }

    /// The same, though the page of all projects is over it.
    pub(super) fn project_beneath(&self) -> Option<&str> {
        let place = &self.place;
        let is_one = self.projects.open && !place.is_loose() && !place.is_attached();
        (is_one && !self.is_missing(place)).then_some(place.repository.as_str())
    }

    /// The project whose page is shown.
    pub(crate) fn project_shown(&self) -> Option<&str> {
        self.project_open().filter(|_| !self.in_settings)
    }

    /// As if the page of a project had never been read.
    #[cfg(test)]
    pub(crate) fn forget_what_was_told(&mut self, repository: &str) {
        self.projects.told.remove(repository);
    }

    /// Whether a page is in the place of the terminals: the settings, the
    /// other computers, a project or all of them.
    pub(crate) fn in_page(&self) -> bool {
        self.in_settings || self.home_open() || self.project_shown().is_some()
    }

    /// Whether what is shown is a place itself, and not the page of its
    /// project, nor that of all of them.
    pub(crate) fn shows_place(&self, place: &Place) -> bool {
        self.place == *place && !self.home_open() && self.project_open().is_none()
    }

    /// Leaves the pages for something else that is shown.
    pub(super) fn leave_pages(&mut self) {
        self.in_settings = false;
        self.projects.open = false;
        self.projects.from = None;
        self.projects.home.leave();
        self.projects.conversation.leave();
        self.decisions.leave();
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
        // Closed, it goes back to where it was opened from.
        let through_home = self.home_open() || self.projects.home.is_behind();
        let from = match self.project_beneath() {
            Some(_) => self.projects.from.take(),
            None => Some(self.place.clone()),
        };
        self.leave_pages();
        self.projects.open = true;
        self.projects.setup = false;
        self.projects.from = from;
        self.projects.home.stay_behind(through_home);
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

    /// Closes the page of a project: the place it was opened from is shown,
    /// or the page of all of them.
    pub(super) fn close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.projects.from.take();
        let is_there = |place: &Place| {
            place.is_loose() || self.worktree(place).is_some() || self.last_look_at(place).is_some()
        };
        let place = from.filter(is_there).unwrap_or_else(|| self.place.clone());
        if self.projects.home.is_behind() {
            self.back_to_home(place, window, cx);
            return;
        }
        self.select_place(place, window, cx);
    }

    /// Asks the daemon again for what the page that is open shows, if one
    /// is.
    pub(super) fn refresh_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home_open() {
            self.refresh_home(window, cx);
        } else if let Some(repository) = self.project_open().map(str::to_owned) {
            self.read_decisions([repository.clone()], window, cx);
            if self.projects.setup {
                self.read_setup(repository.clone(), window, cx);
            }
            self.read_project(repository, window, cx);
        }
    }

    /// The user is back at the window: what is shown may have changed.
    pub(super) fn refresh_on_return(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read_old_decisions(window, cx);
        if self.home_open() {
            self.refresh_what_is_old(window, cx);
        } else {
            self.refresh_project(window, cx);
        }
    }

    /// Asks the daemon that has a repository for it at a glance, away from
    /// the UI thread. One question at a time for each. What it answers goes
    /// to its own project, whatever is shown by then.
    pub(super) fn read_project(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            let about = readme.as_ref().and_then(|it| home::about(&it.blocks));
            Ok((overview, readme, about))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read: Result<_, gypaete_client::ClientError> = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // It was forgotten meanwhile: nothing is kept of it.
                if this.worktree(&Place::new(&repository, "")).is_none() {
                    this.projects.told.remove(&repository);
                    this.read_next(window, cx);
                    return;
                }
                let told = this.projects.told.entry(repository.clone()).or_default();
                let again = told.listing.ends();
                match read {
                    Ok((overview, readme, about)) => {
                        told.take_readme(readme);
                        told.about = about;
                        told.read = Some(cx.background_executor().now());
                        let before = told.topics.names();
                        told.topics.take(overview.topics.as_ref());
                        let added = told.topics.added_to(before.as_deref());
                        told.overview = Some(overview);
                        told.trouble = None;
                        this.settle_the_topic(&repository);
                        this.settle_the_topics_asked_about();
                        this.settle_tries(&repository);
                        if this.project_open() == Some(&repository) {
                            this.look_for_a_new_topic(added, again, cx);
                        }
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
                if again && (this.home_open() || this.project_open() == Some(&repository)) {
                    this.read_project(repository.clone(), window, cx);
                }
                this.home_was_told(&repository);
                this.read_next(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A computer listed its worktrees again: asks for what the page that is
    /// open shows of them. `before` is what was known of all worktrees.
    pub(super) fn refresh_what_changed(
        &mut self,
        computer: Option<&str>,
        before: &[WorktreeInfo],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_decisions_where_it_changed(computer, before, window, cx);
        self.read_where_it_would_start(computer, window, cx);
        if self.home_open() {
            self.refresh_home_where_it_changed(computer, before, window, cx);
        } else if self
            .project_open()
            .is_some_and(|open| computer_of(open) == computer)
        {
            self.refresh_project(window, cx);
        }
    }

    /// What is asked about may be started on that computer, which may have
    /// other topics by now.
    fn read_where_it_would_start(
        &mut self,
        computer: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = match (&self.said, &self.naming) {
            (Some(super::Said::Several(several)), _) => several.on(),
            (_, Some(prompt)) if prompt.topic.is_some() => &prompt.repository,
            _ => return,
        };
        if computer_of(there) == computer && self.project_open() != Some(there) {
            self.read_project(there.to_owned(), window, cx);
        }
    }

    /// An agent stopped working in a repository: what it did may be
    /// committed.
    pub(super) fn refresh_where_it_worked(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.others.shown_as(repository).to_owned();
        if !project.is_empty() {
            self.read_decisions([project.clone()], window, cx);
        }
        if self.home_open() {
            self.read_for_home([project], window, cx);
        } else if self.project_open() == Some(repository) {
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
