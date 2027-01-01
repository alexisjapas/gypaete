//! The main branch of a repository next to the ones the paired computers have
//! of it (ADR 0053). They follow each other by themselves while the computers
//! are connected: something is said only where they do not, and there a button
//! joins them.

use gpui::{AnyElement, ClickEvent, Context, Window, div, prelude::*};
use gypaete_client::{JoinedMain, OtherMain, SessionInfo, WorktreeInfo};

use super::look::{Look, Tip, small, under_the_pointer};
use super::{Said, Workspace, together};
use crate::computers::computer_of;
use crate::describe;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::status::{self, About, Mark, Notice};
use crate::theme::Words as _;
use crate::voices::Voices;
use crate::zoom::px;

/// What joins two main branches that parted.
const JOIN: &str = "Join";
/// What tries again to bring one forward that only lacks commits.
const FORWARD: &str = "Bring forward";

/// The other main branch that is spoken of, when there are several: one that
/// parted first, then one that could not be followed.
fn apart(worktree: &WorktreeInfo) -> Option<&OtherMain> {
    let mut mains = worktree.mains.iter();
    mains.find(|other| other.has_parted()).or_else(|| {
        worktree
            .mains
            .iter()
            .find(|other| !other.trouble.is_empty())
    })
}

/// What is said of it on the line of the main branch, which is on `computer`,
/// or on this one.
fn in_words(other: &OtherMain, computer: Option<&str>) -> Voices {
    if other.has_parted() {
        // The button says that they are commits: the line has little room.
        let ahead = other.ahead;
        let here = match computer {
            None => Voices::ours(format!("parted · {ahead} here")),
            Some(name) => Voices::ours(format!("parted · {ahead} on ")).and_theirs(name),
        };
        return here
            .and_ours(format!(", {} on ", other.behind))
            .and_theirs(&other.computer);
    }
    let said = if other.behind > 0 {
        let commits = status::commits_in_words(other.behind);
        Voices::ours(format!("{commits} behind "))
    } else {
        Voices::ours("does not follow ")
    };
    said.and_theirs(&other.computer)
        .and_ours(": ")
        .and_theirs(&other.trouble)
}

impl Workspace {
    fn apart_at(&self, place: &Place) -> Option<&OtherMain> {
        if place.is_attached() || place.is_loose() {
            return None;
        }
        apart(self.worktree(place)?)
    }

    /// What the line of a main working tree says of the main branches of the
    /// other computers. An agent that waits there comes first.
    pub(crate) fn mains_in_words(&self, place: &Place, tabs: &[&SessionInfo]) -> Option<Voices> {
        if status::mark_of_place(tabs) == Some(Mark::Waiting) {
            return None;
        }
        let other = self.apart_at(place)?;
        Some(in_words(other, computer_of(&place.repository)))
    }

    /// What the button that joins them says, where there is one: on the main
    /// branch of this computer, from which the other one follows. That of
    /// another computer has it in its menu.
    pub(crate) fn words_of_join(&self, place: &Place) -> Option<&'static str> {
        let other = self.apart_at(place)?;
        let here = computer_of(&place.repository).is_none();
        if !here || self.is_merging(&place.repository) || other.behind == 0 {
            return None;
        }
        Some(if other.has_parted() { JOIN } else { FORWARD })
    }

    /// That button.
    pub(super) fn join_button(
        &self,
        index: usize,
        place: &Place,
        selected: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let words = self.words_of_join(place)?;
        let other = self.apart_at(place)?;
        let computer = other.computer.clone();
        let tip = if other.has_parted() {
            let commits = status::commits_in_words(other.ahead);
            format!(
                "{commits} only here, {} only on {computer}: merge its main branch into this one",
                other.behind
            )
        } else {
            format!("Try again to bring it forward to {computer}")
        };
        let colors = look.colors;
        let (ground, written) = under_the_pointer(selected, &colors);
        let color = if selected {
            colors.on_accent
        } else {
            colors.text
        };
        let at_work = self.joining.contains(place);
        let of = place.clone();
        Some(
            div()
                .id(("join", index))
                .named(&self.drawn, || format!("join:{}", place.repository))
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
                .tooltip(Tip::of(tip, look))
                .map(|button| {
                    if at_work {
                        return button.opacity(0.5).cursor_default();
                    }
                    button
                        .cursor_pointer()
                        .hover(move |style| style.bg(ground).text_color(written))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            // The line under the button is not what was
                            // clicked.
                            cx.stop_propagation();
                            this.join_main(of.clone(), computer.clone(), window, cx);
                        }))
                })
                .child(small(words).ours())
                .into_any_element(),
        )
    }

    /// Joins the main branch `computer` has into the one of a place, away
    /// from the UI thread. The tests or the agent that it starts are shown.
    pub(crate) fn join_main(
        &mut self,
        place: Place,
        computer: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Once at a time for a place.
        if self.joining.contains(&place) {
            return;
        }
        self.joining.push(place.clone());
        self.await_merge(&place.repository);
        cx.notify();
        let daemons = self.daemons();
        let (repository, with) = (place.repository.clone(), computer.clone());
        let joining =
            cx.background_spawn(
                async move { daemons.join_main(&repository, &with, together::start()) },
            );
        cx.spawn_in(window, async move |this, cx| {
            let joined = joining.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.joining.retain(|joining| *joining != place);
                cx.notify();
                if !matches!(joined, Ok(JoinedMain::UnderTest)) {
                    this.no_merge_comes();
                }
                match joined {
                    Ok(JoinedMain::UnderTest) => {}
                    Ok(JoinedMain::Said(body)) => {
                        let title =
                            format!("{}: main branch of {computer}", this.heading_of(&place));
                        let about = About::Merge(place.repository.clone());
                        this.tell(Notice { about, title, body }, cx);
                    }
                    Ok(JoinedMain::ToAgent(session)) => {
                        let id = session.id.clone();
                        this.remember(*session);
                        this.select(id, window, cx);
                    }
                    Err(error) => {
                        let what = format!("It was not joined with {computer}");
                        let why = describe(&error);
                        this.say(Said::Refusal { what, why }, window, cx);
                    }
                }
                // The daemon says that its worktrees changed: asked without
                // waiting to be told.
                let computer = this.computer_of(&place.repository);
                this.list_worktrees_of(computer, window, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other(computer: &str, ahead: u64, behind: u64, trouble: &str) -> OtherMain {
        OtherMain {
            computer: computer.to_owned(),
            ahead,
            behind,
            trouble: trouble.to_owned(),
        }
    }

    #[test]
    fn main_branches_that_do_not_follow_each_other_say_so() {
        let said = |other: &OtherMain, on| in_words(other, on).to_string();
        let parted = other("desktop", 1, 3, "");
        assert_eq!(said(&parted, None), "parted · 1 here, 3 on desktop");
        assert_eq!(
            said(&other("laptop", 3, 1, ""), Some("desktop")),
            "parted · 3 on desktop, 1 on laptop"
        );
        let late = other("desktop", 0, 2, "README is in the way");
        assert_eq!(
            said(&late, None),
            "2 commits behind desktop: README is in the way"
        );
        assert_eq!(
            said(&other("desktop", 0, 0, "no such branch"), None),
            "does not follow desktop: no such branch"
        );
    }

    #[test]
    fn one_that_parted_is_spoken_of_first() {
        let of = |mains: Vec<OtherMain>| {
            let worktree = WorktreeInfo {
                mains,
                ..WorktreeInfo::default()
            };
            apart(&worktree).map(|other| other.computer.clone())
        };
        // It is being brought forward: there is nothing to say.
        assert_eq!(of(vec![other("desktop", 0, 2, "")]), None);
        let late = other("desktop", 0, 2, "why");
        assert_eq!(of(vec![late.clone()]).as_deref(), Some("desktop"));
        let parted = other("tablet", 1, 1, "");
        assert_eq!(of(vec![late, parted]).as_deref(), Some("tablet"));
    }
}
