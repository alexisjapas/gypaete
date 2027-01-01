//! Marking a version of a project, from the line of its versions: what it
//! would be called, what it would hold and what it starts are shown first,
//! as the daemon tells them, and only that is done.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, Focusable as _, SharedString, Subscription,
    Window, div, prelude::*,
};
use gypaete_client::{SetupAgent, VersionMade, VersionPlan};

use super::setup::Shown;
use super::{Section, Told};
use crate::describe;
use crate::drawn::Named as _;
use crate::text_box::{TextBox, TextBoxEvent};
use crate::theme::Words as _;
use crate::workspace::Workspace;
use crate::workspace::look::{Look, button, small, tick_box};
use crate::workspace::questions::box_inks;
use crate::zoom::px;
use gypaete_client::Listing;

/// The key of the line of the versions.
pub(super) const VERSIONS: &str = "versions";

/// A version that is about to be marked.
#[derive(Default)]
pub(super) struct Making {
    listing: Listing,
    plan: Option<VersionPlan>,
    trouble: Option<String>,
    name: Option<Written>,
    notes: Option<Written>,
    /// It goes online too: only once the user said so for this name.
    push: bool,
    being_made: bool,
    /// It was asked for from somewhere else: the page goes to it once it is
    /// drawn.
    reveal: Rc<Cell<bool>>,
}

/// What the user can write in.
struct Written {
    text: Entity<TextBox>,
    _subscription: Subscription,
}

impl Written {
    fn words(&self, cx: &Context<Workspace>) -> String {
        self.text.read(cx).text().trim().to_owned()
    }
}

impl Making {
    /// What an agent would be asked, with what tells it from what it would
    /// be for another name.
    pub(super) fn agent(&self) -> Option<(String, &SetupAgent)> {
        let plan = self.plan.as_ref()?;
        let agent = plan.agent.as_ref()?;
        Some((format!("{VERSIONS}:{}", plan.name), agent))
    }

    /// Why it cannot be marked as it is, where that is not said elsewhere.
    fn held_by(&self, cx: &Context<Workspace>) -> Option<&'static str> {
        let name = self.name.as_ref()?.words(cx);
        let plan = self.plan.as_ref()?;
        if name.is_empty() {
            Some("It needs a name to be marked")
        } else if self.listing.is_busy() || plan.name != name {
            Some("Looking…")
        } else if !plan.trouble.is_empty() {
            Some("It cannot be marked under this name")
        } else {
            None
        }
    }

    /// The plan, when it is the one of the name that is written.
    fn agreed_to(&self, cx: &Context<Workspace>) -> Option<&VersionPlan> {
        let name = self.name.as_ref()?.words(cx);
        let plan = self.plan.as_ref()?;
        let is_shown = plan.name == name && !self.listing.is_busy();
        (is_shown && plan.trouble.is_empty()).then_some(plan)
    }
}

impl Workspace {
    /// Opens the page of a project where a version of it is marked.
    pub(crate) fn show_new_version(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_project(repository, window, cx);
        if self.project_open() != Some(repository) {
            return;
        }
        self.show_setup(window, cx);
        self.open_the_versions();
        self.begin_version(window, cx);
        let told = self.projects.told.get(repository);
        if let Some(making) = told.and_then(|told| told.setup.making.as_ref()) {
            making.reveal.set(true);
        }
    }

    fn open_the_versions(&mut self) {
        if let Some(told) = self.shown_project_mut() {
            told.setup.open = Some(VERSIONS.to_owned());
            told.remeasure(Section::Setup);
        }
    }

    fn begin_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if let Some(told) = self.shown_project_mut() {
            told.setup.settled = None;
            told.setup.making.get_or_insert_default();
        }
        self.plan_version(project, window, cx);
    }

    fn leave_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(told) = self.shown_project_mut() {
            told.setup.making = None;
            told.remeasure(Section::Setup);
        }
        window.focus(&self.focus_handle, cx);
        self.write_the_request(window, cx);
        cx.notify();
    }

    /// Asks the daemon what marking a version with the name that is written
    /// would do, away from the UI thread. One question at a time.
    fn plan_version(&mut self, project: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        let told = self.projects.told.get_mut(&project);
        let Some(making) = told.and_then(|told| told.setup.making.as_mut()) else {
            return;
        };
        if !making.listing.begins() {
            return;
        }
        let name = making.name.as_ref().map(|name| name.words(cx));
        let name = name.unwrap_or_default();
        let daemons = self.daemons();
        let asked = project.clone();
        let planning = cx.background_spawn(async move { daemons.plan_version(&asked, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let planned = planning.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let told = this.projects.told.get_mut(&project);
                // It was given up meanwhile.
                let Some(making) = told.and_then(|told| told.setup.making.as_mut()) else {
                    return;
                };
                let again = making.listing.ends();
                match planned {
                    Ok(plan) => this.take_the_plan(&project, plan, window, cx),
                    Err(error) => making.trouble = Some(describe(&error)),
                }
                if let Some(told) = this.projects.told.get_mut(&project) {
                    told.remeasure(Section::Setup);
                }
                if this.project_open() == Some(&project) {
                    this.write_the_request(window, cx);
                }
                if again {
                    this.plan_version(project, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows a plan. What the user wrote stays; what was only proposed is
    /// proposed again for what is there now.
    fn take_the_plan(
        &mut self,
        project: &str,
        plan: VersionPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let told = self.projects.told.get(project);
        let Some(making) = told.and_then(|told| told.setup.making.as_ref()) else {
            return;
        };
        let before = making.plan.as_ref();
        let is_another =
            before.is_none_or(|before| before.name != plan.name || before.head != plan.head);
        let is_the_same = before.is_some_and(|before| before.seen == plan.seen);
        let is_as_proposed = match (&making.notes, before) {
            (Some(notes), Some(before)) => notes.words(cx) == before.notes.trim(),
            _ => true,
        };
        let name = making
            .name
            .is_none()
            .then(|| self.written(project, &plan.name, "Its name", true, window, cx));
        let notes = (is_as_proposed && is_another)
            .then(|| self.written(project, &plan.notes, "What it holds", false, window, cx));
        let told = self.projects.told.get_mut(project);
        let Some(making) = told.and_then(|told| told.setup.making.as_mut()) else {
            return;
        };
        if name.is_some() {
            making.name = name;
        }
        if notes.is_some() {
            making.notes = notes;
        }
        // What was agreed to was to send another one, or to send it to
        // another place.
        making.push &= is_the_same;
        making.trouble = None;
        making.plan = Some(plan);
    }

    /// A box with a text. The one of the name asks again what it would do
    /// with each change.
    fn written(
        &self,
        project: &str,
        words: &str,
        hint: &'static str,
        is_name: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Written {
        let inks = box_inks(self.look(window, cx));
        let text = cx.new(|cx| TextBox::new(words, hint, inks, cx));
        let project = project.to_owned();
        let subscription = cx.subscribe_in(&text, window, move |this, _, event, window, cx| {
            match event {
                TextBoxEvent::Changed => {
                    if let Some(told) = this.projects.told.get_mut(&project) {
                        told.remeasure(Section::Setup);
                    }
                    if is_name {
                        this.plan_version(project.clone(), window, cx);
                    }
                }
                TextBoxEvent::Done | TextBoxEvent::Cancelled => {
                    window.focus(&this.focus_handle, cx);
                }
            }
            cx.notify();
        });
        Written {
            text,
            _subscription: subscription,
        }
    }

    fn name_version(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        let written = self.written(&project, name, "Its name", true, window, cx);
        let making = self.shown_project_mut();
        if let Some(making) = making.and_then(|told| told.setup.making.as_mut()) {
            making.name = Some(written);
        }
        self.plan_version(project, window, cx);
    }

    /// Has the version marked that is shown, and sent if its box is ticked.
    fn make_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        let told = self.projects.told.get_mut(&project);
        let Some(making) = told.and_then(|told| told.setup.making.as_mut()) else {
            return;
        };
        let (Some(plan), Some(notes), false) =
            (making.agreed_to(cx), &making.notes, making.being_made)
        else {
            return;
        };
        let made = VersionMade {
            name: plan.name.clone(),
            seen: plan.seen.clone(),
            notes: notes.words(cx),
            push: making.push,
        };
        making.being_made = true;
        let daemons = self.daemons();
        let asked = project.clone();
        let doing = cx.background_spawn(async move { daemons.make_version(&asked, made) });
        cx.spawn_in(window, async move |this, cx| {
            let done = doing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(told) = this.projects.told.get_mut(&project) {
                    let key = VERSIONS.to_owned();
                    let is_done = done.is_ok();
                    told.setup.settled = Some(match done {
                        Ok(done) => (key, done.said, true),
                        Err(error) => (key, describe(&error), false),
                    });
                    if is_done {
                        told.setup.making = None;
                    } else if let Some(making) = &mut told.setup.making {
                        making.being_made = false;
                    }
                    told.remeasure(Section::Setup);
                }
                // Refused, what is shown is to be what there is now.
                this.plan_version(project.clone(), window, cx);
                if this.project_open() == Some(&project) {
                    this.write_the_request(window, cx);
                }
                this.read_setup(project, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What is about to be marked, under the line of the versions.
    pub(super) fn version_form(
        &self,
        told: &Told,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        let making = told.setup.making.as_ref()?;
        let heading = |words: &'static str| small(words).ours().text_color(colors.dim);
        let trouble = making.trouble.as_ref().map(|why| {
            div()
                .text_color(colors.failed)
                .child(SharedString::from(why.clone()))
        });
        let (Some(plan), Some(name), Some(notes)) = (&making.plan, &making.name, &making.notes)
        else {
            let looking = trouble.unwrap_or_else(|| div().child(heading("Looking…")));
            return Some(looking.into_any_element());
        };
        let names = plan.names.iter().enumerate().map(|(at, proposed)| {
            let is_this = proposed.name == name.words(cx);
            let called = proposed.name.clone();
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    button(("version-name", at), called.clone(), false, look)
                        .named(&self.drawn, || format!("version-name:{called}"))
                        .relative()
                        .min_w(px(84.))
                        .flex()
                        .justify_center()
                        .when(is_this, |it| {
                            it.border_color(colors.accent)
                                .bg(colors.accent.opacity(0.12))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.name_version(&called, window, cx);
                        })),
                )
                .child(small(proposed.what.clone()).text_color(colors.dim))
        });
        let since = if plan.last.is_empty() {
            "What it holds: all there is".to_owned()
        } else {
            format!("What it holds: what came since {}", plan.last)
        };
        let remarks = plan.remarks.iter().map(|remark| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().text_color(colors.dim).child("·"))
                .child(div().flex_1().min_w_0().child(remark.clone()))
        });
        let refused = (!plan.trouble.is_empty()).then(|| {
            div()
                .text_color(colors.failed)
                .child(SharedString::from(plan.trouble.clone()))
        });
        let form = div()
            .named(&self.drawn, || "version-form".to_owned())
            .relative()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(heading("Its name"))
                    .children(names)
                    .child(self.version_box("version-name", name, look, cx).w(px(240.)))
                    .children(refused),
            )
            .children(
                (!plan.remarks.is_empty())
                    .then(|| div().child(heading("Good to know")).children(remarks)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(small(since).ours().text_color(colors.dim))
                    .child(self.version_box("version-notes", notes, look, cx)),
            )
            .children(self.version_push(making, plan, look, cx))
            .children(trouble);
        let (reveal, rows) = (making.reveal.clone(), told.rows.clone());
        // Where it is on the page is known only once it is drawn.
        let form = div()
            .on_children_prepainted(move |bounds, window, cx| {
                let Some(form) = bounds.first().filter(|_| reveal.take()) else {
                    return;
                };
                let (top, rows) = (form.top(), rows.clone());
                window.defer(cx, move |window, _| {
                    rows.scroll_by(top - rows.viewport_bounds().top() - px(190.));
                    window.refresh();
                });
            })
            .child(form);
        Some(form.into_any_element())
    }

    fn version_box(
        &self,
        id: &'static str,
        written: &Written,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let text = written.text.clone();
        text.update(cx, |text, _| text.fit(box_inks(look)));
        let focus = text.focus_handle(cx);
        div().child(
            div()
                .id(id)
                .named(&self.drawn, || id.to_owned())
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
        )
    }

    /// The box that has it sent too, over what leaves and what it starts.
    fn version_push(
        &self,
        making: &Making,
        plan: &VersionPlan,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if plan.leaves.is_empty() {
            return None;
        }
        let dim = look.colors.dim;
        let tick = div()
            .id("version-push")
            .named(&self.drawn, || "version-push".to_owned())
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let told = this.shown_project_mut();
                if let Some(making) = told.and_then(|told| told.setup.making.as_mut()) {
                    making.push = !making.push;
                }
                cx.notify();
            }))
            .child(tick_box(making.push, look))
            .child(div().ours().child("Put it online too"));
        let told = div()
            .pl(px(28.))
            .child(small(plan.leaves.clone()).text_color(dim))
            .child(small(plan.starts.clone()).text_color(dim));
        Some(div().child(tick).child(told))
    }

    /// The buttons of the line of the versions.
    pub(super) fn version_buttons(
        &self,
        shown: &Shown,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(making) = &shown.making else {
            let new = button("version-new", "New version", true, look)
                .named(&self.drawn, || "version-new".to_owned())
                .relative()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.begin_version(window, cx);
                }));
            return vec![new.into_any_element()];
        };
        if making.being_made {
            let words = small("Being done…").ours().text_color(look.colors.dim);
            return vec![words.into_any_element()];
        }
        if let Some(why) = making.held_by(cx) {
            let words = small(why).ours().text_color(look.colors.dim);
            return vec![words.into_any_element(), self.leave_button(look, cx)];
        }
        let mark = making.agreed_to(cx).map(|plan| {
            let words = match making.push {
                true => format!("Mark {} and put it online", plan.name),
                false => format!("Mark {}", plan.name),
            };
            button("version-mark", words, true, look)
                .named(&self.drawn, || "version-mark".to_owned())
                .relative()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.make_version(window, cx);
                }))
                .into_any_element()
        });
        let leave = self.leave_button(look, cx);
        mark.into_iter().chain([leave]).collect()
    }

    fn leave_button(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        button("version-leave", "Not now", false, look)
            .named(&self.drawn, || "version-leave".to_owned())
            .relative()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.leave_version(window, cx);
            }))
            .into_any_element()
    }

    /// Whether this version is the one that is proposed to be marked, and
    /// sent or not.
    #[cfg(test)]
    pub(crate) fn version_can_be_marked(&self, name: &str, push: bool) -> bool {
        let making = self.version_made();
        let plan = making.and_then(|making| making.plan.as_ref());
        let is_this = plan.is_some_and(|plan| plan.name == name && plan.trouble.is_empty());
        is_this && making.is_some_and(|it| !it.listing.is_busy() && it.push == push)
    }

    /// Why the one that is written cannot be.
    #[cfg(test)]
    pub(crate) fn version_trouble(&self) -> &str {
        let plan = self.version_made().and_then(|making| making.plan.as_ref());
        plan.map_or("", |plan| &plan.trouble)
    }

    #[cfg(test)]
    fn version_made(&self) -> Option<&Making> {
        let told = self.projects.told.get(self.project_open()?)?;
        told.setup.making.as_ref()
    }
}
