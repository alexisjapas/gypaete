//! How what waits for the user is drawn, on the page of all projects and on
//! that of one: what they have to decide in gold and first, and beside it,
//! quieter, the work that can be merged and the agents that cannot go on. The
//! last two are under it where there is no room for both.

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, Hsla, MouseButton, MouseDownEvent, Pixels,
    SharedString, div, prelude::*, relative,
};

use super::{Group, Shown, Target, Waits};
use crate::computers::{bare, computer_of};
use crate::drawn::Named as _;
use crate::menu::Action;
use crate::prose;
use crate::replies;
use crate::status::{self, Mark};
use crate::theme::{TITLE_FONT, Words as _};
use crate::voices::Voices;
use crate::workspace::Workspace;
use crate::workspace::decisions::from_in_words;
use crate::workspace::look::{Look, TERMINALS, TITLE_SIZE, small, small_said};
use crate::workspace::project::topics::things;
use crate::zoom::{Px, px};

/// How wide the room is for the blocks to be side by side.
pub(super) const SIDE_BY_SIDE: Px = Px(780.);
/// How wide it is for the button of a decision to be beside it.
const BUTTON_BESIDE: Px = Px(480.);
/// How large what is to be decided is written.
const QUESTION: Px = Px(20.);

/// What waits for the user, in a sentence without its end. Empty when nothing
/// does.
pub(in crate::workspace::project) fn waits_in_words(
    decisions: usize,
    to_merge: usize,
    stopped: usize,
) -> String {
    let parts = [
        (decisions, "decision is yours", "decisions are yours"),
        (to_merge, "branch can be merged", "branches can be merged"),
        (stopped, "agent cannot go on", "agents cannot go on"),
    ];
    let parts = parts.into_iter().filter(|(count, ..)| *count > 0);
    let parts: Vec<String> = parts
        .map(|(count, one, several)| things(count, one, several))
        .collect();
    parts.join(", ")
}

/// What the tests ask a line by.
fn name_of(waits: &Waits) -> String {
    match waits {
        Waits::Agent(session) => format!("waits:{session}"),
        Waits::Question(id) => format!("waits:question:{id}"),
        Waits::Decision(about) => format!("waits:decision:{}", about.key),
        Waits::Ready(place) => format!("waits:{}/{}", place.repository, place.worktree),
    }
}

/// What a line of a block says.
struct Told {
    repository: String,
    title: String,
    /// What it is about, in a line; can be empty.
    about: String,
    /// Where it comes from, or what is to be done.
    from: String,
    /// The word of its button.
    act: &'static str,
}

impl Workspace {
    /// The blocks of what waits in a project, or in all, in a room of this
    /// width. Nothing when nothing waits.
    pub(in crate::workspace::project) fn blocks_of_what_waits(
        &self,
        project: Option<&str>,
        room: Pixels,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let mut decisions = None;
        let mut beside = Vec::new();
        for block in self.blocks(project) {
            if block.group == Group::ToDecide {
                decisions = Some(self.decisions_block(block, project, room, look, cx));
            } else {
                beside.push(self.quiet_block(block, project, look, cx));
            }
        }
        let left_out = self.not_looked_at_in_words(project);
        if decisions.is_none() && beside.is_empty() && left_out.is_none() {
            return None;
        }
        let gap = px(if look.compact { 10. } else { 20. });
        let blocks = div().w_full().flex().gap(gap);
        let wide = room >= SIDE_BY_SIDE;
        let blocks = match decisions {
            Some(decisions) if wide && !beside.is_empty() => blocks
                .items_start()
                .child(decisions.flex_grow(2.).flex_basis(px(0.)))
                .child(
                    div()
                        .flex_grow(1.)
                        .flex_basis(px(0.))
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .children(beside),
                ),
            None if wide => blocks.items_start().children(
                beside
                    .into_iter()
                    .map(|block| block.flex_grow(1.).flex_basis(px(0.))),
            ),
            decisions => blocks.flex_col().children(decisions).children(beside),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(blocks)
                .children(left_out.map(|words| small(words).text_color(look.colors.dim))),
        )
    }

    /// What the user has to decide, in gold.
    fn decisions_block(
        &self,
        block: Shown,
        project: Option<&str>,
        room: Pixels,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let (more, group) = (block.more, block.group);
        let rows: Vec<AnyElement> = block
            .waits
            .into_iter()
            .enumerate()
            .filter_map(|(at, waits)| {
                self.decision_line(waits, at == 0, project.is_none(), room, look, cx)
            })
            .collect();
        let around = px(if look.compact { 12. } else { 20. });
        div()
            .named(&self.drawn, || "to-decide".to_owned())
            .relative()
            .min_w_0()
            .px(around)
            .pt(px(if look.compact { 8. } else { 14. }))
            .pb(px(6.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(colors.wash_line)
            .bg(colors.wash)
            .child(
                div()
                    .pb(px(if look.compact { 6. } else { 11. }))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(self.sized_mark(px(22.), Mark::Waiting, colors.gold, look))
                    .child(
                        div()
                            .font_family(TITLE_FONT)
                            .text_size(TITLE_SIZE)
                            .child("To decide"),
                    ),
            )
            .children(rows)
            .children(self.more_line(more, group, colors.wash_line, look, cx))
    }

    /// One decision. All of the line leads to where it is answered.
    fn decision_line(
        &self,
        waits: Waits,
        first: bool,
        with_project: bool,
        room: Pixels,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        let told = self.told_of_what_waits(&waits)?;
        let chosen = self.projects.home.chosen == Some(Target::Waits(waits.clone()));
        let name = name_of(&waits);
        let to_put_away = match &waits {
            Waits::Question(id) => Some(*id),
            _ => None,
        };
        let (ground, ink) = if first {
            (colors.gold, colors.on_gold)
        } else {
            (gpui::transparent_black(), colors.text)
        };
        let button = div()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(if first { colors.gold } else { colors.wash_line })
            .bg(ground)
            .text_color(ink)
            .ours()
            .child(told.act);
        let project = with_project.then(|| {
            small_said(self.name_of_project_in(&told.repository)).text_color(colors.gold_text)
        });
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .children(project)
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(QUESTION)
                    .line_height(relative(1.25))
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(3)
                    .child(SharedString::from(told.title)),
            )
            .children((!told.about.is_empty()).then(|| {
                div()
                    .pt(px(1.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(SharedString::from(told.about))
            }))
            .child(small(told.from).pt(px(1.)).text_color(colors.gold_text));
        let beside = room >= BUTTON_BESIDE;
        let line = div()
            .id(ElementId::Name(name.clone().into()))
            .named(&self.drawn, || name)
            .relative()
            .mx(px(-10.))
            .my(px(3.))
            .px(px(10.))
            .py(px(if look.compact { 5. } else { 9. }))
            .rounded(px(6.))
            .cursor_pointer()
            .flex()
            .gap(px(if beside { 16. } else { 8. }))
            .map(|line| {
                if beside {
                    line.items_center()
                } else {
                    line.flex_col().items_start()
                }
            })
            .map(|line| {
                if chosen {
                    line.bg(colors.gold.opacity(0.24))
                } else {
                    line.hover(move |style| style.bg(colors.gold.opacity(0.1)))
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.go_to_what_waits(&waits, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(id) = to_put_away {
                        this.open_menu(event.position, vec![Action::PutAway(id)], window, cx);
                    }
                }),
            )
            .child(words.when(!beside, |words| words.flex_none().w_full()))
            .child(button);
        Some(
            div()
                .border_t_1()
                .border_color(colors.wash_line)
                .child(line)
                .into_any_element(),
        )
    }

    /// What can be merged, or the agents that cannot go on.
    fn quiet_block(
        &self,
        block: Shown,
        project: Option<&str>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let (more, group) = (block.more, block.group);
        let (title, name) = match group {
            Group::Stopped => ("Stopped", "stopped"),
            _ => ("To merge", "to-merge"),
        };
        let rows: Vec<AnyElement> = block
            .waits
            .into_iter()
            .filter_map(|waits| self.quiet_line(waits, project.is_none(), look, cx))
            .collect();
        div()
            .named(&self.drawn, || name.to_owned())
            .relative()
            .min_w_0()
            .px(px(if look.compact { 12. } else { 18. }))
            .pt(px(if look.compact { 7. } else { 12. }))
            .pb(px(5.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(colors.line)
            .bg(colors.raised)
            .child(
                div()
                    .pb(px(if look.compact { 5. } else { 9. }))
                    .font_family(TITLE_FONT)
                    .text_size(px(19.))
                    .child(title),
            )
            .children(rows)
            .children(self.more_line(more, group, colors.line, look, cx))
    }

    fn quiet_line(
        &self,
        waits: Waits,
        with_project: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = look.colors;
        let told = self.told_of_what_waits(&waits)?;
        let chosen = self.projects.home.chosen == Some(Target::Waits(waits.clone()));
        let name = name_of(&waits);
        // An agent that cannot go on is gold everywhere: it is here too.
        let ink = match waits {
            Waits::Agent(_) => colors.gold_text,
            _ => colors.dim,
        };
        let line = div()
            .id(ElementId::Name(name.clone().into()))
            .named(&self.drawn, || name)
            .relative()
            .mx(px(-8.))
            .my(px(3.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .map(|line| {
                if chosen {
                    line.bg(colors.chosen)
                } else {
                    line.hover(move |style| style.bg(colors.accent.opacity(0.1)))
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.go_to_what_waits(&waits, window, cx);
            }))
            .children(with_project.then(|| {
                small_said(self.name_of_project_in(&told.repository))
                    .truncate()
                    .text_color(colors.dim)
            }))
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(SharedString::from(told.title)),
            )
            .child(small(told.from).text_color(ink));
        Some(
            div()
                .border_t_1()
                .border_color(colors.line)
                .child(line)
                .into_any_element(),
        )
    }

    /// What shows the rest of a block, when it does not show all.
    fn more_line(
        &self,
        more: usize,
        group: Group,
        line: Hsla,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if more == 0 {
            return None;
        }
        let colors = look.colors;
        let chosen = self.projects.home.chosen == Some(Target::More(group));
        let name = match group {
            Group::ToDecide => "waits:more",
            Group::ToMerge => "waits:more-to-merge",
            Group::Stopped => "waits:more-stopped",
        };
        let words = div()
            .id(name)
            .named(&self.drawn, || name.to_owned())
            .relative()
            .mx(px(-8.))
            .my(px(3.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(chosen, |words| words.bg(colors.chosen))
            .hover(move |style| style.bg(colors.accent.opacity(0.1)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.show_all_that_waits(group, cx);
            }))
            .ours()
            .child(SharedString::from(format!("{more} more")));
        Some(div().border_t_1().border_color(line).child(words))
    }

    /// What a line says of something that waits. Nothing for what went
    /// meanwhile.
    fn told_of_what_waits(&self, waits: &Waits) -> Option<Told> {
        Some(match waits {
            Waits::Question(id) => {
                let question = self.pending().find(|question| question.id == *id)?;
                // With one question, the title says what the others are about.
                let about = match question.queries.as_slice() {
                    [query] => prose::inline(&query.text).text,
                    queries => things(queries.len(), "question", "questions"),
                };
                Told {
                    repository: question.repository.clone(),
                    title: question.title.clone(),
                    about: if about == question.title {
                        String::new()
                    } else {
                        about
                    },
                    from: self.asked_by_in_words(question),
                    act: "Answer",
                }
            }
            Waits::Decision(about) => {
                let decision = self.decision(about)?;
                let line = [&decision.changes, &decision.short, &decision.purpose];
                let line = line.into_iter().find(|words| !words.is_empty());
                Told {
                    repository: about.project.clone(),
                    title: replies::asked(decision),
                    about: line.cloned().unwrap_or_default(),
                    from: from_in_words(decision).to_owned(),
                    act: if decision.document.is_empty() {
                        "Answer"
                    } else {
                        "Read"
                    },
                }
            }
            Waits::Ready(place) => Told {
                repository: place.repository.clone(),
                title: self.title_of_place(place),
                about: String::new(),
                from: "Ready to be merged".to_owned(),
                act: "",
            },
            // What the agent is about to do is said where it is answered.
            Waits::Agent(session) => {
                let tab = self.session(session)?;
                Told {
                    repository: tab.repository.clone(),
                    title: status::label_without_sign(tab).to_owned(),
                    about: String::new(),
                    from: "Waits for you in its terminal".to_owned(),
                    act: "",
                }
            }
        })
    }

    /// The project a repository is, with the computer it is on when it is
    /// another one.
    pub(in crate::workspace) fn name_of_project_in(&self, repository: &str) -> Voices {
        let project = match self.others.shown_as(repository) {
            "" => Voices::ours(TERMINALS),
            project => Voices::theirs(bare(project)),
        };
        match computer_of(repository) {
            Some(computer) => project.and_ours(" on ").and_theirs(computer),
            None => project,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_is_said_in_one_sentence() {
        assert_eq!(waits_in_words(0, 0, 0), "");
        assert_eq!(
            waits_in_words(4, 1, 1),
            "4 decisions are yours, 1 branch can be merged, 1 agent cannot go on"
        );
        assert_eq!(
            waits_in_words(1, 0, 2),
            "1 decision is yours, 2 agents cannot go on"
        );
    }
}
