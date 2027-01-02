//! Auto-mode on the page of a project (ADR 0070): how it is asked for, how far
//! it is, and what it came to. The daemon runs it, and the window only shows
//! what it says of it.

use gpui::{ClickEvent, Context, Div, SharedString, Window, div, prelude::*};
use gypaete_client::{
    Auto, AutoRequest, AutoRun, AutoState, AutoStep, AutoTopic, BeginAuto, MOST_OF_A_BATCH,
    WorktreeInfo,
};

use super::several::{Batches, Several};
use crate::computers::computer_of;
use crate::describe;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::status::{About, Mark, Notice};
use crate::workspace::look::{Look, button, chip, small};
use crate::workspace::together::start;
use crate::workspace::{Said, Workspace};
use crate::zoom::px;

/// What is said of an auto-mode, in a few words.
fn step_in_words(run: &AutoRun) -> String {
    let batch = format!("batch {}", run.batch.max(1));
    let step = match run.step {
        AutoStep::Foreseeing => "sees which topics go together",
        AutoStep::Working => "at work",
        AutoStep::Merging => "tests and merges",
        AutoStep::Limited => "waits for the limit of the subscription",
        AutoStep::Over => "over",
        AutoStep::Unknown => "does something this window does not know",
    };
    match run.step {
        AutoStep::Over | AutoStep::Foreseeing | AutoStep::Limited => step.to_owned(),
        _ => format!("{batch}, {step}"),
    }
}

fn mark_of(state: AutoState) -> Option<Mark> {
    match state {
        AutoState::Working => Some(Mark::Working),
        AutoState::NeedsYou | AutoState::LeftOut => Some(Mark::Waiting),
        AutoState::Ready | AutoState::Merged => Some(Mark::Done),
        AutoState::Later | AutoState::Unknown => None,
    }
}

fn state_in_words(topic: &AutoTopic) -> String {
    if !topic.words.is_empty() {
        return topic.words.clone();
    }
    let words = match topic.state {
        AutoState::Later => "for a later batch",
        AutoState::Working => "at work",
        AutoState::NeedsYou => "waits for you",
        AutoState::Ready => "ready, waits for the others",
        AutoState::Merged => "merged",
        AutoState::LeftOut => "left to you",
        AutoState::Unknown => "",
    };
    words.to_owned()
}

/// What is told once one is over, or once it cannot go on without the user.
fn notice_of(repository: &str, before: Option<&AutoRun>, now: &AutoRun) -> Option<Notice> {
    let before = before?;
    let title = if now.step == AutoStep::Over && before.step != AutoStep::Over {
        format!("Auto-mode is over in {repository}")
    } else if now.step == AutoStep::Merging
        && now.words.contains("waits for you")
        && now.words != before.words
    {
        format!("Auto-mode waits for you in {repository}")
    } else {
        return None;
    };
    let left = now.topics.iter().filter(|topic| {
        now.step == AutoStep::Over
            && matches!(topic.state, AutoState::LeftOut | AutoState::NeedsYou)
    });
    let left = left.map(|topic| format!("{}: {}", topic.name, state_in_words(topic)));
    let body: Vec<String> = std::iter::once(now.words.clone()).chain(left).collect();
    Some(Notice {
        about: About::Project(repository.to_owned()),
        title,
        body: body.join(". "),
    })
}

impl Workspace {
    /// What the daemon says of the auto-mode of a project.
    pub(super) fn auto_of(&self, project: &str) -> Option<&Auto> {
        self.worktree(&Place::new(project, ""))?.auto.as_ref()
    }

    /// The computer whose auto-mode is shown for a project, by the name the
    /// project has there: the one that leads, or else the one of the page if
    /// it has one that is over, or any other.
    fn leading(&self, project: &str) -> Option<String> {
        let run = |name: &String| self.auto_of(name)?.run.as_ref();
        let names = self.computers_with(project);
        let leads = names
            .iter()
            .find(|name| run(name).is_some_and(|run| run.step != AutoStep::Over));
        let has_one = || {
            let own = names
                .iter()
                .find(|name| *name == project && run(name).is_some());
            own.or_else(|| names.iter().find(|name| run(name).is_some()))
        };
        leads.or_else(has_one).cloned()
    }

    /// The most topics that are started at once in a project.
    pub(super) fn most_at_once(&self, project: &str) -> u32 {
        let most = self.auto_of(project).map(|auto| auto.most);
        most.unwrap_or(MOST_OF_A_BATCH).clamp(1, MOST_OF_A_BATCH)
    }

    /// What starts auto-mode, unless it runs or there is nothing for it.
    pub(super) fn auto_button(
        &self,
        project: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let leads = self.leading(project);
        let run = leads.and_then(|leads| self.auto_of(&leads)?.run.as_ref());
        if run.is_some_and(|run| run.step != AutoStep::Over)
            || self.where_to_start(project).is_none()
            || self.can_be_ticked(project).is_empty()
        {
            return None;
        }
        let button = button("topics-auto", "Auto-mode", false, look)
            .named(&self.drawn, || "topics-auto".to_owned())
            .flex_shrink_0()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.ask_to_begin_auto(window, cx);
            }));
        Some(button)
    }

    fn ask_to_begin_auto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_open().map(str::to_owned) else {
            return;
        };
        if !self.answers(&project) {
            self.reach_again(&project, window, cx);
            return;
        }
        let batches = Batches {
            keep_going: false,
            most: self.most_at_once(&project),
        };
        let rows = self.can_be_ticked(&project);
        self.ask_which_topics(project, rows, Some(batches), window, cx);
    }

    /// Why auto-mode cannot begin on the computer of a project.
    fn why_no_auto(&self, project: &str) -> Option<Said> {
        let refusal = |why: String| Said::Refusal {
            what: "Auto-mode cannot start".to_owned(),
            why,
        };
        if self.auto_of(project).is_none() {
            return Some(refusal(self.older_gypaete(computer_of(project))));
        }
        // One computer leads at a time.
        let leads = self.leading(project).filter(|leads| leads != project)?;
        let run = self.auto_of(&leads)?.run.as_ref()?;
        if run.step == AutoStep::Over {
            return None;
        }
        let on = computer_of(&leads).unwrap_or("this computer");
        Some(refusal(format!(
            "It runs on {on} already: one computer leads at a time."
        )))
    }

    /// Begins it: the user agreed.
    pub(super) fn begin_auto(
        &mut self,
        several: &Several,
        batches: Batches,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(why) = self.why_no_auto(several.on()) {
            self.say(why, window, cx);
            return;
        }
        let most = batches.most;
        let mut asked = Vec::new();
        if most != self.most_at_once(several.on()) {
            asked.push(AutoRequest::SetMost(most));
        }
        asked.push(AutoRequest::Begin(BeginAuto {
            topics: several.names(),
            choice: several.choice().clone(),
            keep_going: batches.keep_going,
            start: start(),
        }));
        self.ask_of_auto(several.on().to_owned(), asked, window, cx);
    }

    /// Asks the daemon of a project for these, one after the other, away from
    /// the UI thread.
    fn ask_of_auto(
        &mut self,
        project: String,
        asked: Vec<AutoRequest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let asking = cx.background_spawn(async move {
            asked
                .into_iter()
                .try_for_each(|asked| daemons.auto(&project, asked))
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = asking.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let refusal = Said::Refusal {
                        what: "Auto-mode did not do it".to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                });
            }
        })
        .detach();
    }

    /// How far it is, or what it came to, over the topics.
    pub(super) fn auto_strip(
        &self,
        project: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let leads = self.leading(project)?;
        let project = leads.as_str();
        let run = self.auto_of(project)?.run.as_ref()?;
        let colors = look.colors;
        let ask = |id: &'static str, label: &'static str, asked: AutoRequest| {
            let project = project.to_owned();
            button(id, label, false, look)
                .named(&self.drawn, || id.to_owned())
                .flex_shrink_0()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.ask_of_auto(project.clone(), vec![asked.clone()], window, cx);
                }))
        };
        let is_over = run.step == AutoStep::Over;
        let after = (run.keep_going && !run.stopping && !is_over).then(|| {
            ask(
                "auto-stop-after",
                "Stop after this batch",
                AutoRequest::Stop { now: false },
            )
        });
        let now = (!is_over).then(|| ask("auto-stop", "Stop now", AutoRequest::Stop { now: true }));
        let close = is_over.then(|| ask("auto-dismiss", "Close", AutoRequest::Dismiss));
        let on = computer_of(project).map_or_else(String::new, |name| format!(" on {name}"));
        let mut title = format!("Auto-mode{on}: {}", step_in_words(run));
        if run.stopping && !is_over {
            title.push_str(", the last one");
        }
        let words =
            (!run.words.is_empty()).then(|| small(run.words.clone()).text_color(colors.dim));
        // Those for later are only counted.
        let later = run
            .topics
            .iter()
            .filter(|one| one.state == AutoState::Later);
        let later = match later.count() {
            0 => None,
            1 => Some("1 topic for a later batch".to_owned()),
            count => Some(format!("{count} topics for later batches")),
        };
        let lines = run
            .topics
            .iter()
            .filter(|one| one.state != AutoState::Later);
        let lines: Vec<_> = lines
            .map(|topic| {
                let name = if topic.title.is_empty() {
                    &topic.name
                } else {
                    &topic.title
                };
                let mark = mark_of(topic.state).map(|mark| {
                    let color = match mark {
                        Mark::Waiting => colors.accent,
                        _ => colors.dim,
                    };
                    self.mark(mark, color, look)
                });
                // One that has a worktree is gone to by a click.
                let place = Place::new(project, &topic.worktree);
                let there = !topic.worktree.is_empty() && self.worktree(&place).is_some();
                div()
                    .id(SharedString::from(format!("auto:{}", topic.name)))
                    .named(&self.drawn, || format!("auto:{}", topic.name))
                    .relative()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .when(there, |line| {
                        line.cursor_pointer().on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.select_place(place.clone(), window, cx);
                            },
                        ))
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .h(px(20.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .children(mark),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x(px(8.))
                            .child(div().max_w_full().child(SharedString::from(name.clone())))
                            .child(
                                small(state_in_words(topic))
                                    .max_w_full()
                                    .text_color(colors.dim),
                            ),
                    )
            })
            .collect();
        Some(
            div()
                .named(&self.drawn, || "auto-strip".to_owned())
                .relative()
                .rounded(px(6.))
                .border_1()
                .border_color(colors.line)
                .bg(colors.raised)
                .px(px(12.))
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.))
                                .child(SharedString::from(title))
                                .children(words),
                        )
                        .children(after)
                        .children(now)
                        .children(close),
                )
                .children(lines)
                .children(later.map(|later| small(later).text_color(colors.dim))),
        )
    }

    /// What there is to choose of the batches, in the dialog.
    pub(super) fn batches_lines(
        &self,
        batches: Batches,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let set = |change: fn(&mut Batches, u32), value: u32| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                if let Some(Said::Several(several)) = &mut this.said
                    && let Some(batches) = several.batches_mut()
                {
                    change(batches, value);
                    cx.notify();
                }
            })
        };
        let line = |label: &'static str, chips: Vec<gpui::Stateful<Div>>| {
            div()
                .flex()
                .gap(px(6.))
                .child(small(label).w(px(44.)).text_color(look.colors.dim))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(chips),
                )
        };
        let how = [(false, "One batch"), (true, "Keep going")]
            .into_iter()
            .map(|(keep_going, label)| {
                chip(
                    ("auto-how", usize::from(keep_going)),
                    batches.keep_going == keep_going,
                    look,
                )
                .named(&self.drawn, || format!("auto-how:{label}"))
                .py(px(1.))
                .on_click(set(
                    |batches, value| batches.keep_going = value == 1,
                    u32::from(keep_going),
                ))
                .child(label)
            })
            .collect();
        let most = (1..=MOST_OF_A_BATCH)
            .map(|most| {
                chip(("auto-most", most as usize), batches.most == most, look)
                    .named(&self.drawn, || format!("auto-most:{most}"))
                    .py(px(1.))
                    .on_click(set(|batches, value| batches.most = value, most))
                    .child(SharedString::from(most.to_string()))
            })
            .collect();
        vec![line("Then", how), line("At most", most)]
    }

    /// Tells the user what became of the auto-modes of this computer, now
    /// that its worktrees were listed again.
    pub(in crate::workspace) fn tell_of_autos(
        &mut self,
        before: &[WorktreeInfo],
        cx: &mut Context<Self>,
    ) {
        let run_in = |worktrees: &[WorktreeInfo], repository: &str| {
            let mut all = worktrees.iter();
            let main = all.find(|one| one.repository == repository && one.auto.is_some());
            main.and_then(|main| main.auto.clone()?.run)
        };
        let here = (self.worktrees.iter())
            .filter(|one| one.auto.is_some())
            .filter(|one| computer_of(&one.repository).is_none());
        let notices: Vec<Notice> = here
            .filter_map(|main| {
                let now = main.auto.as_ref()?.run.as_ref()?;
                let before = run_in(before, &main.repository);
                notice_of(&main.repository, before.as_ref(), now)
            })
            .collect();
        for notice in notices {
            self.tell(notice, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(step: AutoStep, words: &str) -> AutoRun {
        AutoRun {
            step,
            words: words.to_owned(),
            batch: 1,
            topics: vec![
                AutoTopic {
                    name: "one".to_owned(),
                    state: AutoState::Merged,
                    ..AutoTopic::default()
                },
                AutoTopic {
                    name: "two".to_owned(),
                    state: AutoState::LeftOut,
                    words: "it changes AGENTS.md".to_owned(),
                    ..AutoTopic::default()
                },
            ],
            ..AutoRun::default()
        }
    }

    #[test]
    fn the_end_is_told_once_with_what_is_left() {
        let (works, over) = (
            run(AutoStep::Working, ""),
            run(AutoStep::Over, "1 topic merged, 1 left to you"),
        );
        let notice = notice_of("app", Some(&works), &over).expect("it is told");
        assert_eq!(notice.title, "Auto-mode is over in app");
        assert_eq!(
            notice.body,
            "1 topic merged, 1 left to you. two: it changes AGENTS.md"
        );
        assert_eq!(notice_of("app", Some(&over), &over), None);
        // A window that opens on one that is over says it on the page only.
        assert_eq!(notice_of("app", None, &over), None);
    }

    #[test]
    fn a_merge_that_waits_for_the_user_is_told_once() {
        let tests = run(AutoStep::Merging, "");
        let waits = run(AutoStep::Merging, "its merge waits for you: a key");
        assert!(notice_of("app", Some(&tests), &waits).is_some());
        assert_eq!(notice_of("app", Some(&waits), &waits), None);
    }
}
