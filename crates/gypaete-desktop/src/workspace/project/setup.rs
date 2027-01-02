//! What is set up in a project and what could be, on its page: a line for
//! each thing, as the daemon tells it. The window decides nothing of it, and
//! nothing there waits for the user: there is no gold, no count and no mark
//! anywhere else.
//!
//! It is asked for when it is shown, and again when the page is.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, Focusable as _, FontWeight, SharedString,
    Subscription, Window, div, prelude::*,
};
use gypaete_client::{Setup, SetupAgent, SetupLine, SetupState};

use super::graph::half;
use super::version::{Making, VERSIONS};
use super::{Section, Told, Trouble};
use crate::describe;
use crate::drawn::Named as _;
use crate::marks::{self, MARK, Sign};
use crate::places::Place;
use crate::status::Mark;
use crate::task_prompt::WorktreePrompt;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::Words as _;
use crate::voices::Voices;
use crate::workspace::look::{Look, SMALL_TEXT_SIZE, button, small, small_said};
use crate::workspace::questions::box_inks;
use crate::workspace::{Said, Workspace};
use crate::zoom::px;
use gypaete_client::Listing;

/// What was told of what is set up in a project, as of the last time.
#[derive(Default)]
pub(super) struct Shown {
    listing: Listing,
    setup: Option<Setup>,
    trouble: Option<Trouble>,
    /// The line that is open, by its key.
    pub(super) open: Option<String>,
    /// The version that is about to be marked.
    pub(super) making: Option<Making>,
    /// What its agent would be asked, where the user can change it.
    request: Option<Request>,
    /// What the user made of the requests, by the key of their line.
    changed: HashMap<String, String>,
    /// The lines Gypaete is settling, by their keys.
    settling: HashSet<String>,
    /// What came of it the last time, in a sentence, for a line; and
    /// whether it was done.
    pub(super) settled: Option<(String, String, bool)>,
}

struct Request {
    /// The key of its line.
    of: String,
    /// As the daemon told it.
    told: String,
    text: Entity<TextBox>,
    _subscription: Subscription,
}

/// How a line stands, in a word or two.
fn state_in_words(line: &SetupLine) -> &'static str {
    if line.skipped {
        return "Not for this project";
    }
    match line.state {
        SetupState::InPlace => "In place",
        SetupState::Missing => "Missing",
        SetupState::ToCorrect => "To correct",
        SetupState::Unknown => "Not known",
        SetupState::NothingToDo => "Nothing to do",
        SetupState::NotAvailable => "Not in this build",
    }
}

/// What came of what was asked for a line, or where it is being settled.
fn settled_in_words(line: &SetupLine, shown: &Shown, look: Look) -> Option<Div> {
    let colors = look.colors;
    if let Some((key, said, done)) = &shown.settled
        && *key == line.key
    {
        let color = if *done { colors.done } else { colors.failed };
        return Some(
            div()
                .text_color(color)
                .child(SharedString::from(said.clone())),
        );
    }
    (!line.under_way.is_empty()).then(|| {
        let words = format!(
            "There is a worktree for it, {}. This line changes once it is merged.",
            line.under_way
        );
        div().child(SharedString::from(words))
    })
}

fn mark_of(line: &SetupLine, look: Look) -> AnyElement {
    let colors = look.colors;
    let sign = |sign, color| marks::topic_sign(MARK, sign, color).into_any_element();
    if line.skipped {
        return sign(Sign::Aside, colors.quiet_line);
    }
    match line.state {
        SetupState::InPlace => {
            marks::mark(MARK, Mark::Done, colors.done, colors.done, 0.).into_any_element()
        }
        SetupState::Missing => sign(Sign::ToDo, colors.text),
        SetupState::ToCorrect => sign(Sign::Dropped, colors.failed),
        SetupState::Unknown => div()
            .w(MARK)
            .text_center()
            .line_height(MARK)
            .text_color(colors.dim)
            .child("?")
            .into_any_element(),
        SetupState::NothingToDo | SetupState::NotAvailable => sign(Sign::Aside, colors.quiet_line),
    }
}

impl Shown {
    fn open_line(&self) -> Option<&SetupLine> {
        let open = self.open.as_ref()?;
        let mut lines = self.setup.as_ref()?.lines.iter();
        lines.find(|line| line.key == *open)
    }

    /// The agent that can settle a line, and what its request is kept
    /// under.
    fn agent_of<'a>(&'a self, line: &'a SetupLine) -> Option<(String, &'a SetupAgent)> {
        if line.skipped {
            return None;
        }
        let making = self.making.as_ref().filter(|_| line.key == VERSIONS);
        let agent = line.agent.as_ref().map(|agent| (line.key.clone(), agent));
        making.and_then(Making::agent).or(agent)
    }
}

impl Workspace {
    /// What the page of a project can show: how its topics stand, in two
    /// ways, or the page at a glance without them; and what is set up.
    pub(super) fn views_switch(&self, has_topics: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let (setup, board) = (self.projects.setup, self.projects.board);
        let mut views = Vec::new();
        if has_topics {
            views.push(("topics-graph", "Graph", !setup && !board));
            views.push(("topics-board", "Board", !setup && board));
        } else {
            views.push(("project-overview", "Overview", !setup));
        }
        views.push(("project-setup", "Setup", setup));
        let last = views.len() - 1;
        let views = views.into_iter().enumerate();
        div()
            .flex_shrink_0()
            .flex()
            .rounded(px(6.))
            .border_1()
            .border_color(look.colors.quiet_line)
            .children(views.map(|(at, (id, words, shown))| {
                half(id, words, shown, (at == 0, at == last), look)
                    .named(&self.drawn, || id.to_owned())
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| match id {
                            "project-setup" => this.show_setup(window, cx),
                            "project-overview" => this.leave_setup(cx),
                            _ => {
                                this.leave_setup(cx);
                                this.show_board(id == "topics-board", cx);
                            }
                        }),
                    )
            }))
    }

    /// Shows what is set up in the project that is open.
    pub(super) fn show_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.projects.setup {
            self.projects.setup = true;
            self.the_page_is_another(&project);
        }
        self.read_setup(project, window, cx);
        cx.notify();
    }

    fn leave_setup(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.projects.setup)
            && let Some(project) = self.project_open().map(str::to_owned)
        {
            self.the_page_is_another(&project);
        }
        cx.notify();
    }

    fn the_page_is_another(&mut self, project: &str) {
        if let Some(told) = self.projects.told.get_mut(project) {
            told.rows.remeasure();
            told.rows.scroll_to(gpui::ListOffset::default());
        }
    }

    /// Asks the daemon that has a project what is set up in it, away from
    /// the UI thread. One question at a time.
    pub(super) fn read_setup(
        &mut self,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.answers(&project) {
            return;
        }
        let told = self.projects.told.entry(project.clone()).or_default();
        if !told.setup.listing.begins() {
            return;
        }
        let daemons = self.daemons();
        let asked = project.clone();
        let reading = cx.background_spawn(async move { daemons.read_setup(&asked) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // It was forgotten meanwhile: nothing is kept of it.
                if this.worktree(&Place::new(&project, "")).is_none() {
                    this.projects.told.remove(&project);
                    return;
                }
                let told = this.projects.told.entry(project.clone()).or_default();
                let again = told.setup.listing.ends();
                match read {
                    Ok(setup) => {
                        told.setup.setup = Some(setup);
                        told.setup.trouble = None;
                    }
                    Err(error) if error.is_unsupported() => {
                        told.setup.trouble = Some(Trouble::TooOld);
                    }
                    Err(error) => told.setup.trouble = Some(Trouble::Failed(describe(&error))),
                }
                told.remeasure(Section::Setup);
                if this.project_open() == Some(&project) {
                    this.write_the_request(window, cx);
                    if again && this.projects.setup {
                        this.read_setup(project, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a line, or closes the one that is open.
    fn open_setup_line(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(told) = self.shown_project_mut() {
            let open = &mut told.setup.open;
            let was_open = open.as_deref() == Some(key);
            *open = (!was_open).then(|| key.to_owned());
            told.remeasure(Section::Setup);
        }
        // What was typed is not in the box of another line.
        window.focus(&self.focus_handle, cx);
        self.write_the_request(window, cx);
        cx.notify();
    }

    /// Puts what the agent of the line that is open would be asked in a box,
    /// as the user left it. The one that is there stays while nothing else
    /// is told.
    pub(super) fn write_the_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inks = box_inks(self.look(window, cx));
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        let Some(told) = self.projects.told.get_mut(&project) else {
            return;
        };
        let shown = &mut told.setup;
        let wanted = shown.open_line().and_then(|line| {
            let (key, agent) = shown.agent_of(line)?;
            Some((key, agent.request.clone()))
        });
        let Some((key, request)) = wanted else {
            shown.request = None;
            return;
        };
        let is_there = |it: &Request| it.of == key && it.told == request;
        if shown.request.as_ref().is_some_and(is_there) {
            return;
        }
        let words = shown.changed.get(&key).unwrap_or(&request).clone();
        let text = cx.new(|cx| TextBox::new(&words, "What the agent is asked", inks, cx));
        let of = key.clone();
        let subscription = cx.subscribe_in(&text, window, move |this, text, event, window, cx| {
            match event {
                TextBoxEvent::Changed => {
                    let words = text.read(cx).text().to_owned();
                    if let Some(told) = this.projects.told.get_mut(&project) {
                        told.setup.changed.insert(of.clone(), words);
                        told.remeasure(Section::Setup);
                    }
                }
                TextBoxEvent::Done | TextBoxEvent::Cancelled => {
                    window.focus(&this.focus_handle, cx);
                }
            }
            cx.notify();
        });
        shown.request = Some(Request {
            of: key,
            told: request,
            text,
            _subscription: subscription,
        });
    }

    /// Has the daemon do what a line says it can, as the user was just shown
    /// it.
    fn settle_setup(&mut self, key: &str, seen: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        let Some(told) = self.projects.told.get_mut(&project) else {
            return;
        };
        if !told.setup.settling.insert(key.to_owned()) {
            return;
        }
        told.setup.settled = None;
        told.remeasure(Section::Setup);
        cx.notify();
        let daemons = self.daemons();
        let (asked, key, seen) = (project.clone(), key.to_owned(), seen.to_owned());
        let settling = cx.background_spawn(async move {
            let done = daemons.settle_setup(&asked, &key, &seen);
            (key, done)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (key, done) = settling.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(told) = this.projects.told.get_mut(&project) {
                    told.setup.settling.remove(&key);
                    told.setup.settled = Some(match done {
                        Ok(done) => (key, done.said, true),
                        Err(error) => (key, describe(&error), false),
                    });
                    told.remeasure(Section::Setup);
                }
                this.read_setup(project, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks what to call the worktree of the agent that settles the line
    /// that is open: nothing starts until the user agrees.
    fn start_on_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        let shown = self.projects.told.get(&project).map(|told| &told.setup);
        let asked = shown.and_then(|shown| {
            let (_, agent) = shown.agent_of(shown.open_line()?)?;
            Some((agent.branch.clone(), shown.request.as_ref()?.text.clone()))
        });
        let (Some((branch, text)), Some(there)) = (asked, self.where_to_start(&project)) else {
            return;
        };
        let Some(runs) = self.agent_to_start(&there) else {
            return;
        };
        let request = text.read(cx).text().trim().to_owned();
        let prompt = WorktreePrompt::new(there, runs, &branch).asking(request);
        self.ask_for_a_worktree(prompt, window, cx);
    }

    pub(super) fn shown_project_mut(&mut self) -> Option<&mut Told> {
        let project = self.project_open()?.to_owned();
        self.projects.told.get_mut(&project)
    }

    /// Says that a line is not for the project that is open, or takes it
    /// back.
    fn skip_setup(
        &mut self,
        key: &str,
        skipped: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        let daemons = self.daemons();
        let (asked, key) = (project.clone(), key.to_owned());
        let saying = cx.background_spawn(async move { daemons.skip_setup(&asked, &key, skipped) });
        cx.spawn_in(window, async move |this, cx| {
            let said = saying.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = said {
                    let refusal = Said::Refusal {
                        what: "What is for this project is as it was".to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
                this.read_setup(project, window, cx);
            });
        })
        .detach();
    }

    /// The lines, under what goes together.
    pub(super) fn project_setup(
        &self,
        project: &str,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let shown = &told.setup;
        let quiet = |words: Voices| small_said(words).text_color(colors.dim);
        // The one of another computer can be further, or behind.
        let shown_as = self.others.shown_as(project);
        let has_another = self.worktrees.iter().any(|known| {
            known.repository != project && self.others.shown_as(&known.repository) == shown_as
        });
        let copy = match self.computer_label(project) {
            Some(computer) => format!(" This is what the copy on {computer} says."),
            None if has_another => {
                " This is what the copy on this computer says; the project is on another one too."
                    .to_owned()
            }
            None => String::new(),
        };
        let trouble = match (&shown.trouble, &shown.setup) {
            (Some(Trouble::TooOld), _) => Some(quiet(Voices::theirs(
                "Its daemon is older than this window, and does not tell what is set up. \
                 \u{201c}gypaete daemon restart\u{201d} replaces it, and the sessions keep \
                 running.",
            ))),
            (Some(Trouble::Failed(why)), _) => Some(
                small(format!("What is set up cannot be read: {why}")).text_color(colors.failed),
            ),
            (None, None) if self.answers(project) => Some(quiet(Voices::ours("Looking…"))),
            (None, None) => Some(quiet(Voices::ours("Its computer does not answer"))),
            (None, Some(_)) => None,
        };
        let lines = shown.setup.as_ref().map_or(&[][..], |setup| &setup.lines);
        let groups = lines.chunk_by(|one, next| one.group == next.group);
        let groups = groups.map(|lines| {
            let title = lines.first().map_or("", |line| &line.group);
            let drawn = lines
                .iter()
                .map(|line| {
                    let line = self.setup_line(project, line, told, look, cx);
                    line.into_any_element()
                })
                .collect();
            super::view::group(Voices::ours(title), drawn, look)
        });
        div()
            .named(&self.drawn, || "setup".to_owned())
            .relative()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(small(format!(
                "What a project can have to be worked on with agents. None of it has to be there: \
                 Gypaete works without.{copy}"
            )))
            .children(trouble)
            .children(groups)
    }

    fn setup_line(
        &self,
        project: &str,
        line: &SetupLine,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let shown = &told.setup;
        let is_open = shown.open.as_ref() == Some(&line.key);
        let key = line.key.clone();
        let stands_back = line.skipped || line.state == SetupState::NotAvailable;
        let state = small(state_in_words(line)).ours().map(|state| {
            if !line.skipped && line.state == SetupState::ToCorrect {
                state.text_color(colors.failed)
            } else {
                state.text_color(colors.dim)
            }
        });
        let title = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(10.))
            .child(
                div()
                    .ours()
                    .when(is_open, |title| title.font_weight(FontWeight::SEMIBOLD))
                    .child(SharedString::from(line.title.clone())),
            )
            .child(small(line.technical.clone()).text_color(colors.dim));
        let head = div()
            .id(SharedString::from(format!("setup-line-{}", line.key)))
            .named(&self.drawn, || format!("setup:{}", line.key))
            .relative()
            .px(px(14.))
            .py(px(9.))
            .flex()
            .items_start()
            .gap(px(12.))
            .cursor_pointer()
            .hover(move |style| style.bg(colors.accent.opacity(0.06)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_setup_line(&key, window, cx);
            }))
            .child(div().flex_shrink_0().pt(px(3.)).child(mark_of(line, look)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(stands_back, |words| words.text_color(colors.dim))
                    .child(title)
                    .child(small(line.found.clone()).text_color(colors.dim)),
            )
            .child(state.flex_shrink_0().pt(px(2.)));
        div().child(head).when(is_open, |drawn| {
            drawn.child(self.setup_opened(project, line, told, look, cx))
        })
    }

    /// What a line brings, what comes with it, and what can be done.
    fn setup_opened(
        &self,
        project: &str,
        line: &SetupLine,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let shown = &told.setup;
        let heading = |words: &'static str| small(words).ours().text_color(colors.dim);
        let implies = line.implies.iter().map(|words| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().text_color(colors.dim).child("·"))
                .child(div().flex_1().min_w_0().child(words.clone()))
        });
        let versions = (line.key == VERSIONS).then(|| self.version_buttons(shown, look, cx));
        let versions = versions.into_iter().flatten();
        let form = (line.key == VERSIONS).then(|| self.version_form(told, look, cx));
        let form = form.flatten();
        let (key, skipped) = (line.key.clone(), line.skipped);
        let words = if skipped {
            "Bring it back"
        } else {
            "Not for this project"
        };
        let skip = button("setup-skip", words, false, look)
            .named(&self.drawn, || "setup-skip".to_owned())
            .relative()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.skip_setup(&key, !skipped, window, cx);
            }));
        div()
            // Under the words of the line, and not under its mark.
            .pl(px(42.))
            .pr(px(14.))
            .pt(px(2.))
            .pb(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .child(heading("What it brings"))
                    .child(SharedString::from(line.brings.clone())),
            )
            .child(div().child(heading("What it implies")).children(implies))
            .children((!line.needs.is_empty()).then(|| {
                div()
                    .child(heading("What it takes"))
                    .child(SharedString::from(line.needs.clone()))
            }))
            .children(self.setup_places(line, look))
            .children(self.setup_direct(line, look))
            .children(form)
            .children(self.setup_agent(project, line, shown, look, cx))
            .children(settled_in_words(line, shown, look))
            .child(
                div()
                    .pt(px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(self.setup_worktree(project, line, look, cx))
                    .children(self.setup_settle(line, shown, look, cx))
                    .children(versions)
                    .children(self.setup_start(project, line, shown, look, cx))
                    .child(skip),
            )
    }

    /// Where something was found.
    fn setup_places(&self, line: &SetupLine, look: Look) -> Option<Div> {
        let dim = look.colors.dim;
        let places = line.places.iter();
        let places = places.map(|place| small(place.clone()).text_color(dim));
        (!line.places.is_empty()).then(|| {
            div()
                .named(&self.drawn, || "setup-places".to_owned())
                .relative()
                .child(small("What was found").ours().text_color(dim))
                .child(
                    div()
                        .id("setup-places")
                        // As many as there are, without the rest going away.
                        .max_h(px(150.))
                        .overflow_y_scroll()
                        .children(places),
                )
        })
    }

    /// What Gypaete would do for a line: what it writes and runs, and what
    /// leaves the computer.
    fn setup_direct(&self, line: &SetupLine, look: Look) -> Option<Div> {
        let colors = look.colors;
        let direct = line.direct.as_ref()?;
        let font = self.prose_inks(look).code;
        let code = |text: &str| {
            div()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.background)
                .font_family(font.clone())
                .text_size(SMALL_TEXT_SIZE)
                .child(SharedString::from(text.to_owned()))
        };
        let writes = direct.writes.iter().map(|write| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(SharedString::from(write.what.clone()))
                .children((!write.text.is_empty()).then(|| code(&write.text)))
        });
        let runs = (!direct.runs.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child("This is run:")
                .child(code(&direct.runs.join("\n")))
        });
        let leaves = (!direct.leaves.is_empty()).then(|| {
            div()
                .child(
                    small("What leaves this computer")
                        .ours()
                        .text_color(colors.dim),
                )
                .child(SharedString::from(direct.leaves.clone()))
        });
        Some(
            div()
                .named(&self.drawn, || "setup-direct".to_owned())
                .relative()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .child(small("Without an agent").ours().text_color(colors.dim))
                        .child(SharedString::from(direct.what.clone())),
                )
                .children(writes)
                .children(runs)
                .children(leaves),
        )
    }

    /// The button that has it done, or that it is being done.
    fn setup_settle(
        &self,
        line: &SetupLine,
        shown: &Shown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let direct = line.direct.as_ref()?;
        if shown.settling.contains(&line.key) {
            let words = small("Being done…").ours().text_color(look.colors.dim);
            return Some(words.into_any_element());
        }
        // What is under way, or in place, is not to be changed by mistake.
        let main = line.under_way.is_empty() && line.state != SetupState::InPlace;
        let (key, seen) = (line.key.clone(), direct.seen.clone());
        let settle = button("setup-settle", direct.label.clone(), main, look)
            .named(&self.drawn, || "setup-settle".to_owned())
            .relative()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.settle_setup(&key, &seen, window, cx);
            }));
        Some(settle.into_any_element())
    }

    /// What leads to the worktree where a line is being settled.
    fn setup_worktree(
        &self,
        project: &str,
        line: &SetupLine,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let place = Place::new(project, &line.under_way);
        if line.under_way.is_empty() || self.worktree(&place).is_none() {
            return None;
        }
        let words = format!("Go to {}", line.under_way);
        let main = line.state != SetupState::InPlace;
        let go = button("setup-worktree", words, main, look)
            .named(&self.drawn, || "setup-worktree".to_owned())
            .relative()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select_place(place.clone(), window, cx);
            }));
        Some(go)
    }

    /// What an agent would be asked to settle a line. Nothing for a line
    /// that is not for the project.
    fn setup_agent(
        &self,
        project: &str,
        line: &SetupLine,
        shown: &Shown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = look.colors;
        let (key, _) = shown.agent_of(line)?;
        let request = shown.request.as_ref().filter(|it| it.of == key)?;
        if self.where_to_start(project).is_none() {
            let words = "An agent can do it, and none that can be asked as it starts is found on \
                         the computers that have this project.";
            return Some(small(words).text_color(colors.dim));
        }
        let text = request.text.clone();
        text.update(cx, |text, _| text.fit(box_inks(look)));
        let focus = text.focus_handle(cx);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    small(if line.key == VERSIONS {
                        "An agent can make the project say the same, in a worktree of its own. \
                         It is asked:"
                    } else {
                        "An agent can do it, in a worktree of its own. It is asked:"
                    })
                    .ours()
                    .text_color(colors.dim),
                )
                .child(
                    div()
                        .id("setup-request")
                        .named(&self.drawn, || "setup-request".to_owned())
                        .relative()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(colors.line)
                        .bg(colors.background)
                        .cursor_text()
                        .on_click(move |_, window, cx| window.focus(&focus, cx))
                        .child(text),
                ),
        )
    }

    /// What starts the agent of a line, where one can be.
    fn setup_start(
        &self,
        project: &str,
        line: &SetupLine,
        shown: &Shown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        shown.agent_of(line)?;
        self.where_to_start(project)?;
        let is_main = line.under_way.is_empty() && line.direct.is_none() && line.key != VERSIONS;
        let start = button("setup-start", "Start an agent", is_main, look)
            .named(&self.drawn, || "setup-start".to_owned())
            .relative()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.start_on_setup(window, cx);
            }));
        Some(start)
    }

    /// What is said of the lines of the project that is shown, by key.
    #[cfg(test)]
    pub(crate) fn setup_told(&self) -> Vec<(String, SetupState, bool)> {
        let told = self.project_open().map(|name| self.projects.told.get(name));
        let setup = told.flatten().and_then(|told| told.setup.setup.as_ref());
        let lines = setup.map_or(&[][..], |setup| &setup.lines).iter();
        lines
            .map(|line| (line.key.clone(), line.state, line.skipped))
            .collect()
    }

    /// What came of what was done last, and whether it was done.
    #[cfg(test)]
    pub(crate) fn setup_settled(&self) -> Option<(&str, bool)> {
        let told = self.projects.told.get(self.project_open()?)?;
        let (_, said, done) = told.setup.settled.as_ref()?;
        Some((said, *done))
    }

    /// The worktree where a line is being settled.
    #[cfg(test)]
    pub(crate) fn setup_under_way(&self, key: &str) -> String {
        let told = self
            .project_open()
            .and_then(|name| self.projects.told.get(name));
        let setup = told.and_then(|told| told.setup.setup.as_ref());
        let mut lines = setup.map_or(&[][..], |setup| &setup.lines).iter();
        let line = lines.find(|line| line.key == key);
        line.map_or_else(String::new, |line| line.under_way.clone())
    }
}
