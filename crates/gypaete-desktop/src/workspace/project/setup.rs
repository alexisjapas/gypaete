//! What is set up in a project and what could be, on its page: a line for
//! each thing, as the daemon tells it. The window decides nothing of it, and
//! nothing there waits for the user: there is no gold, no count and no mark
//! anywhere else.
//!
//! It is asked for when it is shown, and again when the page is.

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, SharedString, Window, div, prelude::*, px,
};
use gypaete_client::{Setup, SetupLine, SetupState};

use super::graph::half;
use super::{Section, Told, Trouble};
use crate::describe;
use crate::drawn::Named as _;
use crate::marks::{self, MARK, Sign};
use crate::places::Place;
use crate::status::Mark;
use crate::theme::Words as _;
use crate::voices::Voices;
use crate::workspace::look::{Look, button, small, small_said};
use crate::workspace::others::Listing;
use crate::workspace::{Said, Workspace};

/// What was told of what is set up in a project, as of the last time.
#[derive(Default)]
pub(super) struct Shown {
    listing: Listing,
    setup: Option<Setup>,
    trouble: Option<Trouble>,
    /// The line that is open, by its key.
    open: Option<String>,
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
        SetupState::NothingToDo | SetupState::NotAvailable => {
            sign(Sign::Aside, colors.quiet_line)
        }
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
                if again && this.projects.setup && this.project_open() == Some(&project) {
                    this.read_setup(project, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a line, or closes the one that is open.
    fn open_setup_line(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(told) = self.shown_project_mut() {
            let open = &mut told.setup.open;
            let was_open = open.as_deref() == Some(key);
            *open = (!was_open).then(|| key.to_owned());
            told.remeasure(Section::Setup);
        }
        cx.notify();
    }

    fn shown_project_mut(&mut self) -> Option<&mut Told> {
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
                .map(|line| self.setup_line(line, shown, look, cx).into_any_element())
                .collect();
            super::view::group(Voices::ours(title), drawn, look)
        });
        div()
            .named(&self.drawn, || "setup".to_owned())
            .relative()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(small(
                "What a project can have to be worked on with agents. None of it has to be there: \
                 Gypaete works without.",
            ))
            .children(trouble)
            .children(groups)
    }

    fn setup_line(
        &self,
        line: &SetupLine,
        shown: &Shown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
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
            .on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.open_setup_line(&key, cx)),
            )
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
            drawn.child(self.setup_opened(line, look, cx))
        })
    }

    /// What a line brings, what comes with it, and what can be done.
    fn setup_opened(&self, line: &SetupLine, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let heading = |words: &'static str| small(words).ours().text_color(colors.dim);
        let implies = line.implies.iter().map(|words| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().text_color(colors.dim).child("·"))
                .child(div().flex_1().min_w_0().child(words.clone()))
        });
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
            .child(div().pt(px(4.)).flex().flex_wrap().gap(px(8.)).child(skip))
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
}
