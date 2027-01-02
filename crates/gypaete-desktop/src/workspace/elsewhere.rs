//! On which computer something is started (ADR 0052): this one unless the user
//! chooses another that is paired with it and has the same project. Why one
//! cannot be chosen is said, and so is what it does not have yet.

use gpui::{ClickEvent, Context, Div, ElementId, SharedString, Window, div, prelude::*};
use gypaete_client::WorktreeInfo;

use super::Workspace;
use super::look::{Look, chip, small};
use crate::computers::computer_of;
use crate::drawn::Named as _;
use crate::menu::{self, Action, Runs};
use crate::places::Place;
use crate::status::commits_in_words;
use crate::theme::Words as _;
use crate::zoom::px;

/// What is done once a computer is chosen, given what the window calls the
/// project there.
pub(super) type Choose = fn(&mut Workspace, String, &mut Window, &mut Context<Workspace>);

/// Whether something can be started on a computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Can {
    Start,
    /// It does not answer now.
    Away,
    /// It does not have the project.
    WithoutProject,
    /// It did not tell which projects it has.
    Untold,
    /// It has no agent that takes a request as it starts.
    WithoutAgent,
}

/// A computer something could be started on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Candidate {
    /// `None` for this one.
    computer: Option<String>,
    /// What the window calls the project there, if it is known to have it.
    pub(super) repository: Option<String>,
    pub(super) can: Can,
}

impl Candidate {
    pub(super) fn is_this_one(&self) -> bool {
        self.computer.is_none()
    }

    /// What it is called where it is chosen.
    pub(super) fn label(&self) -> String {
        (self.computer.clone()).unwrap_or_else(|| "This computer".to_owned())
    }

    /// Why nothing can be started there.
    pub(super) fn why_not(&self) -> Option<String> {
        let name = self.label();
        Some(match self.can {
            Can::Start => return None,
            Can::Away => format!("{name} does not answer."),
            Can::WithoutProject => format!("{name} does not have this project."),
            Can::Untold => format!("{name} did not say which projects it has."),
            Can::WithoutAgent => {
                format!("{name} has no agent that can be asked something as it starts.")
            }
        })
    }
}

/// The computer of a name of the window, in the middle of a sentence.
fn in_a_sentence(name: &str) -> &str {
    computer_of(name).unwrap_or("this computer")
}

/// What the main branch of `to` is without that the one of `from` has, where
/// both are the main working trees of a project on two computers.
fn lacks(from: &WorktreeInfo, to: &WorktreeInfo) -> Option<String> {
    if from.head.is_empty() || to.head.is_empty() || from.head == to.head {
        return None;
    }
    let (there, here) = (
        in_a_sentence(&to.repository),
        in_a_sentence(&from.repository),
    );
    if from.branch != to.branch && !to.branch.is_empty() {
        return Some(format!(
            "The main working tree of {there} is on the branch {}: it starts from there.",
            to.branch
        ));
    }
    // Each says how far it is from those that have something it lacks. What
    // the other one calls this computer is not known here.
    let told = computer_of(&to.repository)
        .and_then(|name| from.mains.iter().find(|other| other.computer == name))
        .map(|other| other.ahead);
    let commits = told.or_else(|| match computer_of(&from.repository) {
        Some(name) => {
            let other = to.mains.iter().find(|other| other.computer == name);
            Some(other.map_or(0, |other| other.behind))
        }
        None => match &to.mains[..] {
            [only] => Some(only.behind),
            _ => None,
        },
    });
    match commits {
        // It is only ahead.
        Some(0) => None,
        Some(count) => Some(format!(
            "The main branch of {there} lacks {} of the one of {here}: it starts without them.",
            commits_in_words(count)
        )),
        None => Some(format!(
            "The main branches of {there} and {here} are not the same: it starts from the one of \
             {there}."
        )),
    }
}

impl Workspace {
    /// The computers something of a project could be started on, this one
    /// first. `can_run` says whether one that has it has what it takes.
    pub(super) fn candidates(
        &self,
        repository: &str,
        can_run: impl Fn(&str) -> bool,
    ) -> Vec<Candidate> {
        let names = self.computers_with(repository);
        let of = |computer: Option<&str>| {
            let found = names.iter().find(|name| computer_of(name) == computer);
            let can = match (found, computer.and_then(|name| self.others.of(name))) {
                (Some(name), _) if !self.answers(name) => Can::Away,
                (Some(name), _) if !can_run(name) => Can::WithoutAgent,
                (Some(_), _) => Can::Start,
                (None, Some(other)) if !other.answers() => Can::Away,
                (None, Some(other)) if !other.told_its_projects() => Can::Untold,
                (None, _) => Can::WithoutProject,
            };
            Candidate {
                computer: computer.map(str::to_owned),
                repository: found.cloned(),
                can,
            }
        };
        let others = self.others.computers.iter();
        std::iter::once(None)
            .chain(others.map(|other| other.computer.name()))
            .map(of)
            .collect()
    }

    /// The same for an agent that is asked something as it starts.
    pub(super) fn candidates_for_an_agent(&self, repository: &str) -> Vec<Candidate> {
        self.candidates(repository, |there| self.agent_to_start(there).is_some())
    }

    /// Where an agent of a project is started unless the user chooses: on the
    /// computer it is shown from, or on the first one where it can be.
    pub(super) fn where_to_start(&self, project: &str) -> Option<String> {
        if self.agent_to_start(project).is_some() {
            return Some(project.to_owned());
        }
        let candidates = self.candidates_for_an_agent(project);
        let able = candidates.into_iter().find(|one| one.can == Can::Start);
        able?.repository
    }

    /// What a worktree opens with on another computer, which has its own
    /// agents: the same one if it is there, or else the one it prefers.
    /// `None` when it is to be asked something and none can be.
    pub(super) fn runs_there(
        &self,
        runs: &Runs,
        asked: bool,
        from: &str,
        to: &str,
    ) -> Option<Runs> {
        let Runs::Agent { program, .. } = runs else {
            return Some(Runs::Terminal);
        };
        let here = (self.agents_of(from).iter()).find(|agent| agent.program == *program);
        let there = self.agents_of(to);
        let same = there.iter().find(|agent| {
            here.is_some_and(|here| here.name == agent.name)
                && agent.installed
                && agent.offered
                && (!asked || agent.takes_a_request)
        });
        if let Some(same) = same {
            return Some(Runs::agent(same));
        }
        if asked {
            return self.agent_to_start(to);
        }
        match menu::new_worktree(to, there) {
            Action::NewWorktree { runs, .. } => Some(runs),
            _ => None,
        }
    }

    /// What starts on `to` does not have of what `from` has, in words: each
    /// computer starts from its own main branch (ADR 0053).
    pub(super) fn lacks_there(&self, from: &str, to: &str) -> Option<String> {
        let main = |name: &str| self.worktree(&Place::new(name, ""));
        lacks(main(from)?, main(to)?)
    }

    /// The name of a project on the computer the window shows it from, which
    /// is what its other ones are compared with.
    pub(super) fn shown_from(&self, repository: &str) -> String {
        self.others.shown_as(repository).to_owned()
    }

    /// The next computer that can be chosen after that of `repository`, for
    /// the keys.
    pub(super) fn next_computer(&self, candidates: &[Candidate], repository: &str) -> String {
        let able = candidates.iter().filter(|one| one.can == Can::Start);
        let able: Vec<&String> = able.filter_map(|one| one.repository.as_ref()).collect();
        let at = able.iter().position(|name| *name == repository);
        let next = at.map_or(0, |at| (at + 1) % able.len());
        able.get(next)
            .map_or_else(|| repository.to_owned(), |name| (*name).clone())
    }

    /// The line where the computer is chosen, and below why others cannot be.
    /// Nothing while no computer is paired with this one.
    pub(super) fn computers_line(
        &self,
        candidates: &[Candidate],
        repository: &str,
        choose: Choose,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let colors = look.colors;
        if candidates.len() < 2 {
            return None;
        }
        let is_shown = |one: &&Candidate| !matches!(one.can, Can::WithoutProject | Can::Untold);
        let chips: Vec<_> = candidates
            .iter()
            .filter(is_shown)
            .map(|one| {
                let chosen = one.repository.as_deref() == Some(repository);
                let id = one.computer.clone().unwrap_or_default();
                let named = format!("start-on:{}", one.label());
                let label = SharedString::from(one.label());
                let shown = chip(ElementId::Name(named.clone().into()), chosen, look)
                    .named(&self.drawn, || named)
                    .py(px(1.))
                    .when(one.computer.is_some(), |chip| chip.theirs())
                    .child(label);
                match (one.can, one.repository.clone()) {
                    (Can::Start, Some(there)) => {
                        shown.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            choose(this, there.clone(), window, cx);
                            cx.notify();
                        }))
                    }
                    // A click on it tries it again.
                    (Can::Away, _) => shown.italic().opacity(0.6).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            let computer = this.daemons().computer(Some(&id));
                            this.reach(computer, window, cx);
                        },
                    )),
                    _ => shown.opacity(0.6).cursor_default(),
                }
            })
            .collect();
        let why: Vec<Div> = candidates
            .iter()
            // That this one lacks what only another has goes without saying.
            .filter(|one| one.computer.is_some() || one.can != Can::WithoutProject)
            .filter_map(Candidate::why_not)
            .map(|why| small(why).text_color(colors.dim))
            .collect();
        let line = (chips.len() > 1).then(|| {
            div()
                .flex()
                .gap(px(6.))
                .child(small("On").w(px(44.)).text_color(colors.dim))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(chips),
                )
        });
        if line.is_none() && why.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(line)
                .children(why),
        )
    }

    /// What can be opened in the main working trees that the other computers
    /// have of the same project: a tab is where its files are, so those of a
    /// worktree stay on its computer.
    pub(super) fn to_start_elsewhere(&self, place: &Place) -> Vec<Action> {
        if place.is_loose() || place.is_attached() {
            return Vec::new();
        }
        self.computers_with(&place.repository)
            .into_iter()
            .filter(|there| *there != place.repository && self.answers(there))
            .map(|there| Place::new(&there, ""))
            .filter(|there| self.worktree(there).is_some() && !self.is_missing(there))
            .flat_map(|there| menu::to_start(&there, self.agents_of(&there.repository)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::OtherMain;

    use super::*;

    fn main_of(repository: &str, head: &str, mains: &[(&str, u64, u64)]) -> WorktreeInfo {
        WorktreeInfo {
            repository: repository.to_owned(),
            branch: "main".to_owned(),
            head: head.to_owned(),
            mains: mains
                .iter()
                .map(|(computer, ahead, behind)| OtherMain {
                    computer: (*computer).to_owned(),
                    ahead: *ahead,
                    behind: *behind,
                    trouble: String::new(),
                })
                .collect(),
            ..WorktreeInfo::default()
        }
    }

    #[test]
    fn what_a_main_branch_lacks_is_said() {
        let here = main_of("app", "one", &[]);
        assert_eq!(lacks(&here, &main_of("desktop/app", "one", &[])), None);

        // It is late: only its own computer says so, under a name of its own
        // for this one.
        let late = main_of("desktop/app", "two", &[("laptop", 0, 2)]);
        assert_eq!(
            lacks(&here, &late).as_deref(),
            Some(
                "The main branch of desktop lacks 2 commits of the one of this computer: it \
                 starts without them."
            )
        );
        // The other way, this one is ahead of nothing.
        assert_eq!(lacks(&late, &here), None);

        // They parted: this one knows how many it has alone.
        let here = main_of("app", "one", &[("desktop", 1, 3)]);
        let there = main_of("desktop/app", "two", &[("laptop", 3, 1), ("other", 0, 9)]);
        assert!(lacks(&here, &there).is_some_and(|said| said.contains("lacks 1 commit of")));
        assert!(lacks(&there, &here).is_some_and(|said| said.starts_with(
            "The main branch of this computer lacks 3 commits of the one of desktop"
        )));

        // It is only ahead.
        let here = main_of("app", "one", &[("desktop", 0, 3)]);
        assert_eq!(lacks(&here, &main_of("desktop/app", "two", &[])), None);

        // Nobody counted yet.
        let here = main_of("app", "one", &[]);
        let there = main_of("desktop/app", "two", &[]);
        assert!(lacks(&here, &there).is_some_and(|said| said.contains("are not the same")));
    }

    #[test]
    fn a_main_working_tree_on_another_branch_is_said() {
        let here = main_of("app", "one", &[]);
        let there = WorktreeInfo {
            branch: "next".to_owned(),
            ..main_of("desktop/app", "two", &[])
        };
        assert_eq!(
            lacks(&here, &there).as_deref(),
            Some("The main working tree of desktop is on the branch next: it starts from there.")
        );
    }
}
