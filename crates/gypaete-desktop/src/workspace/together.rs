//! The worktrees of a repository that are merged at once (ADR 0044), as the
//! window has it: which go together, the question about them, and the line
//! and the page of a merge that is under way.
//!
//! The window knows what the user reviewed and the daemon what conflicts:
//! the daemon is asked each time the first changes, and never otherwise.

use std::collections::HashMap;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, Pixels, SharedString, Window, div, prelude::*,
};
use gypaete_client::{
    Candidate, Client, ClientError, Combination, Conflict, Leaks, MergeTogether, MergedTogether,
    Outcome, Question, ReviewStep, SessionId, SessionInfo, StartSession, Together, TogetherMember,
    TogetherRequest, TogetherStep, WorktreeInfo,
};

use super::dialogs::TAKES_A_CLICK;
use super::leaks;
use super::list::{tie, tree_line};
use super::look::{
    Look, Tip, asked, button, main_button, small, small_said, tick_box, under_the_pointer,
};
use super::repositories::Removing;
use super::{End, Said, Selection, Workspace};
use crate::describe;
use crate::drawn::Named as _;
use crate::places::{self, Line, Place};
use crate::review;
use crate::status::{self, About, Mark, Notice};
use crate::theme::Colors;
use crate::theme::Words as _;
use crate::voices::Voices;
use crate::zoom::{Px, px};

/// The worktree where an agent writes the script that runs the tests.
const SCRIPT_WORKTREE: &str = "check-script";

/// How many names are told before there are only so many of them.
const NAMED: usize = 3;

/// What the daemon says of the worktrees that are ready, by repository.
#[derive(Default)]
pub(super) struct Groups {
    tried: HashMap<String, Tried>,
    /// The repository whose button the pointer is on.
    lit: Option<String>,
    /// This window asked for a merge in this repository, from this place: it
    /// is shown once it is there.
    awaited: Option<(String, Place)>,
    /// The question about them, set aside while the user looks into one of
    /// them: asked again, it is as it was left.
    aside: Option<Box<Picks>>,
}

/// What was asked, and the answer once it is there.
struct Tried {
    /// The commit of the main working tree.
    main: String,
    candidates: Vec<Candidate>,
    answer: Option<Combination>,
}

/// The worktrees that the window asks about, in the order of the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Picks {
    pub(crate) repository: String,
    pub(crate) rows: Vec<Pick>,
    /// A box that is ticked unless the user unticks it.
    pub(crate) delete_branches: bool,
    /// The same, for those that conflict to go after, once their agents
    /// resolved it and the check passes (ADR 0056).
    pub(crate) carry_on: bool,
    /// It was asked from the button that merges them one after the other
    /// (ADR 0063): without the script that runs the tests, it is offered to
    /// have it written rather than to merge the first one alone.
    pub(crate) in_turn: bool,
    /// The box that Space is for, once the arrows were used: a row or, past
    /// the last one, the box of the branches.
    at: Option<usize>,
    /// What the daemon last said, and of which.
    told: Option<(Vec<Candidate>, Combination)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) name: String,
    /// The commit it had when it was asked: what the user agrees to.
    pub(crate) head: String,
    /// The user has not unticked it.
    pub(crate) wanted: bool,
    /// Gypaete unticked it, for what its agent asks. The user can tick it all
    /// the same.
    pub(crate) held: bool,
}

/// What becomes of one of them if the user agrees.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fate {
    Goes,
    /// The user unticked it.
    Stays,
    /// It cannot go, for this reason.
    Out(String),
}

/// How a worktree is drawn in the tree when some go together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Thread {
    /// It goes. Others that do can follow.
    Goes { last: bool },
    /// It stays, and one that is under it goes.
    Passes,
}

impl Picks {
    /// The boxes of the user, for the daemon.
    fn wanted(&self) -> Vec<Candidate> {
        let wanted = self.rows.iter().filter(|pick| pick.wanted);
        wanted
            .map(|pick| Candidate {
                name: pick.name.clone(),
                head: pick.head.clone(),
            })
            .collect()
    }

    /// Goes to the next box, or to the one before. The first time, it is to
    /// the first one, or to the last.
    pub(super) fn step(&mut self, down: bool) {
        let boxes = self.rows.len() + 1;
        self.at = Some(match (self.at, down) {
            (None, true) => 0,
            (None, false) => boxes - 1,
            (Some(at), true) => (at + 1) % boxes,
            (Some(at), false) => (at + boxes - 1) % boxes,
        });
    }
}

/// These names, or how many there are when they are too many for a line.
fn names_in_words(names: &[&str]) -> String {
    if names.len() > NAMED {
        format!("{} worktrees", names.len())
    } else {
        names.join(", ")
    }
}

/// The branch something is merged into, in a sentence.
fn base_in_words(base: &str) -> &str {
    if base.is_empty() { "main" } else { base }
}

fn names_of(together: &Together) -> Vec<&str> {
    let members = together.members.iter();
    members.map(|member| member.branch.as_str()).collect()
}

/// What a worktree conflicts with. `label` is what the list calls one.
fn conflict_in_words(conflict: &Conflict, base: &str, label: impl Fn(&str) -> String) -> String {
    conflict_in_voices(conflict, base, label).to_string()
}

/// The same, where the names are told from the words of the application.
fn conflict_in_voices(conflict: &Conflict, base: &str, label: impl Fn(&str) -> String) -> Voices {
    let with: Vec<String> = conflict.with.iter().map(|name| label(name)).collect();
    let said = Voices::ours("conflicts with ");
    match with.as_slice() {
        [] => said.and_theirs(base_in_words(base)),
        [one] => said.and_theirs(one),
        [others @ .., last] => said
            .and_theirs(others.join(", "))
            .and_ours(" and ")
            .and_theirs(last),
    }
}

/// These names in the voice of git, or how many there are, in that of the
/// application, when they are too many for a line.
fn names_in_voices(names: &[&str]) -> Voices {
    if names.len() > NAMED {
        Voices::ours(names_in_words(names))
    } else {
        Voices::theirs(names_in_words(names))
    }
}

/// The names of these files, without where they are.
fn files_in_words(files: &[String]) -> String {
    let name = |file: &String| file.rsplit('/').next().unwrap_or(file).to_owned();
    match files {
        [] => String::new(),
        [one] => name(one),
        [one, others @ ..] => format!("{} and {} more", name(one), others.len()),
    }
}

/// What the page of a merge says of it: a title, then what is known more.
/// `reviewed` is whether the user has seen what an agent repaired.
fn told_of(together: &Together, reviewed: bool) -> (String, String) {
    let base = base_in_words(&together.base);
    let has_not_moved = format!("{base} has not moved");
    match &together.step {
        TogetherStep::Unknown | TogetherStep::Testing => (
            match together.members.len() {
                1 => format!("{} is being merged", together.members[0].name),
                count => format!("{count} worktrees are being merged"),
            },
            format!("{has_not_moved} yet"),
        ),
        TogetherStep::Merging => (
            "The tests passed".to_owned(),
            format!("{base} is being brought forward, and their folders are removed"),
        ),
        TogetherStep::Failed(why) => (
            "The tests failed".to_owned(),
            format!("{has_not_moved} · {why}"),
        ),
        TogetherStep::Repairing => (
            "An agent looks for what is wrong".to_owned(),
            format!("The tests failed · {has_not_moved}"),
        ),
        TogetherStep::Reviewing => (
            "Fixed: what was repaired is being reviewed".to_owned(),
            format!("The tests pass · {has_not_moved}"),
        ),
        TogetherStep::Passed(why) => {
            let to_review = (together.repairs > 0).then(|| {
                let commits = status::commits_in_words(together.repairs);
                // What its reviewer found is said in its place (ADR 0058).
                if let Some(review) = together.review.as_ref().filter(|review| review.is_over()) {
                    return format!("{commits} {}", review.in_words());
                }
                let state = if reviewed { "reviewed" } else { "to review" };
                format!("{commits} {state}")
            });
            let title = match to_review {
                Some(_) => "Fixed: the tests pass",
                None => "The tests pass",
            };
            let why = (!why.is_empty()).then(|| why.clone());
            let leaks = together.leaks.len() + together.more_leaks as usize;
            let leaks = (leaks > 0).then(|| leaks::in_words(leaks));
            let more: Vec<String> = to_review
                .into_iter()
                .chain(leaks)
                .chain(why)
                .chain([has_not_moved])
                .collect();
            (title.to_owned(), more.join(" · "))
        }
        TogetherStep::Stopped(why) => (
            "They cannot be merged like this".to_owned(),
            format!("{why} · {has_not_moved}"),
        ),
    }
}

/// What the dry run of merges without the user says of one (ADR 0058):
/// nothing when it needed them, as most do.
fn would_have_gone(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        names => Some(format!(
            "Dry run: {} would have gone without you",
            names.join(", ")
        )),
    }
}

/// Whether the reviewer of what an agent repaired found nothing against it,
/// so that the user does not have to read it (ADR 0058).
fn is_repair_cleared(merge: &Together) -> bool {
    merge.review.as_ref().is_some_and(|review| {
        let verdict = review.verdict.as_ref();
        review.step == ReviewStep::Over
            && verdict.is_some_and(|verdict| verdict.outcome == Outcome::Clear)
            && review.points_open() == 0
    })
}

/// What is said to a user who is not looking, when a merge comes to a step
/// where nothing goes on without them.
fn news(repository: &str, together: &Together) -> Option<Notice> {
    let waits = matches!(
        together.step,
        TogetherStep::Failed(_) | TogetherStep::Passed(_) | TogetherStep::Stopped(_)
    );
    let (title, more) = told_of(together, false);
    waits.then(|| Notice {
        about: About::Merge(repository.to_owned()),
        title,
        body: format!("{} · {more}", names_in_words(&names_of(together))),
    })
}

/// How much further than the others the line of a worktree is, when it is
/// drawn under that of a merge.
pub(super) fn further(line: &Line) -> Pixels {
    match line.merge {
        Some(merge) if !merge.folder => UNDER.on_screen(),
        _ => Pixels::ZERO,
    }
}

/// How much further the worktrees of a merge are than its line: under its
/// mark.
const UNDER: Px = Px(28.);

/// Where the green of a merge goes down, from under its mark: the room
/// around the list, the tie, and the room in the line before the mark.
const UNDER_THE_MARK: Px = Px(8. + 28. + 1. + 9. + 8. - 1.5);

/// What ties the line of a merge, or of one of its worktrees, to the tree:
/// the thin line of the repository as for every worktree, and the thick
/// green one from the merge to each of them.
pub(super) fn ties(line: &Line, colors: &Colors) -> Option<Vec<AnyElement>> {
    let merge = line.merge?;
    let green = || div().absolute().w(px(3.)).bg(colors.done);
    let thin = colors.title_on_stone;
    if merge.folder {
        let tie = tie(!merge.others_follow, thin).into_any_element();
        let down = (!merge.last).then(|| green().left(UNDER_THE_MARK).top(px(24.)).bottom_0());
        return Some(vec![
            tie,
            div().absolute().inset_0().children(down).into_any_element(),
        ]);
    }
    // The line of the repository goes on past them to the others.
    let passes = div()
        .flex_shrink_0()
        .ml(px(16.))
        .w(px(12.))
        .when(merge.others_follow, |passes| {
            passes.border_l_1().border_color(thin)
        });
    let from = UNDER_THE_MARK - px(8. + 28.);
    let down = green().left(from).top_0();
    let down = if merge.last {
        down.h(px(16.))
    } else {
        down.bottom_0()
    };
    let across = green().left(from).top(px(13.)).w(UNDER - from).h(px(3.));
    let branch = div()
        .relative()
        .flex_shrink_0()
        .w(UNDER)
        .child(down)
        .child(across);
    Some(vec![passes.into_any_element(), branch.into_any_element()])
}

/// What marks, in a folded list, the merge and the worktrees it puts
/// together: the green of the tree under each.
pub(super) fn under_the_cell(line: &Line, colors: &Colors) -> Option<impl IntoElement + use<>> {
    line.merge?;
    Some(
        div()
            .absolute()
            .left(px(3.))
            .right(px(3.))
            .bottom(px(-1.))
            .h(px(3.))
            .rounded(px(1.))
            .bg(colors.done),
    )
}

/// What a session that is started for a merge is given.
pub(super) fn start() -> StartSession {
    StartSession {
        env: crate::environment::for_a_session(),
        ..StartSession::default()
    }
}

impl Workspace {
    // ------------------------------------------------------ What is known

    /// The merge that is under way in a repository, with its place.
    fn merging(&self, repository: &str) -> Option<(Place, &Together)> {
        let mut worktrees = self.worktrees.iter();
        worktrees.find_map(|worktree| {
            let together = worktree.together.as_ref()?;
            (worktree.repository == repository).then(|| (Place::of_worktree(worktree), together))
        })
    }

    pub(super) fn is_merging(&self, repository: &str) -> bool {
        self.merging(repository).is_some()
    }

    /// Whether a worktree is one of those that are being merged.
    pub(super) fn is_being_merged(&self, place: &Place) -> bool {
        self.member_of_merge(place).is_some()
    }

    /// What the merge under way knows of a worktree that it puts together
    /// with others.
    fn member_of_merge(&self, place: &Place) -> Option<&TogetherMember> {
        let (_, merge) = self.merging(&place.repository)?;
        let mut members = merge.members.iter();
        members.find(|member| place.is_attached() && member.name == place.worktree)
    }

    /// The worktrees of a repository in their order, without those that a
    /// merge puts together: they are under its line while it lasts.
    pub(super) fn in_their_place<'a>(&'a self, repository: &str) -> Vec<&'a str> {
        let mut order = places::attached(&self.worktrees, repository);
        order.retain(|name| !self.is_being_merged(&Place::new(repository, name)));
        order
    }

    /// Whether the worktrees of a merge are all in the list, where they are
    /// drawn under its line.
    fn are_listed(&self, repository: &str, merge: &Together) -> bool {
        let mut members = merge.members.iter();
        members.all(|member| {
            self.worktree(&Place::new(repository, &member.name))
                .is_some()
        })
    }

    /// The merge a place is the folder of.
    pub(crate) fn merge_at(&self, place: &Place) -> Option<&Together> {
        self.worktree(place)?.together.as_ref()
    }

    /// Why a worktree that was said to be ready is not to be merged with
    /// others as things are. Nothing when it can be.
    fn kept_aside(&self, place: &Place) -> Option<&'static str> {
        let goes_on = self.sessions_of(place).any(|session| {
            !review::is_reviewer(session)
                && matches!(status::mark(session), Mark::Working | Mark::Waiting)
        });
        if goes_on {
            Some("an agent is at work there")
        } else if self.has_comments(place) {
            // The user's own words, that wait for an agent.
            Some("send or drop its comments first")
        } else {
            None
        }
    }

    /// Why a worktree is not ticked at first: its review says so. The user
    /// can tick it all the same.
    fn held_by_its_review(&self, place: &Place) -> Option<&'static str> {
        let review = self.review_of(place)?;
        review::holds_back(review, self.review_at_work(place))
    }

    /// Why a worktree is not ticked at first: its agent has not had an
    /// answer, or its review says so.
    fn held_back(&self, place: &Place) -> Option<&'static str> {
        (self.waits_for_an_answer(place)).or_else(|| self.held_by_its_review(place))
    }

    /// Unticks the worktrees that ask something new, in the question about
    /// several, and ticks those again that were unticked for what is not
    /// asked any more.
    pub(super) fn hold_what_asks(&mut self, news: &[Question], cx: &mut Context<Self>) {
        let Some(Said::Together(picks)) = &self.said else {
            return;
        };
        let changes: Vec<(usize, bool)> = (picks.rows.iter().enumerate())
            .filter_map(|(at, pick)| {
                let place = Place::new(&picks.repository, &pick.name);
                let is_there = |question: &&Question| {
                    question.repository == place.repository && question.worktree == place.worktree
                };
                if news.iter().any(|question| is_there(&question)) {
                    pick.wanted.then_some((at, false))
                } else {
                    let is_free =
                        self.held_back(&place).is_none() && self.kept_aside(&place).is_none();
                    (pick.held && is_free).then_some((at, true))
                }
            })
            .collect();
        if changes.is_empty() {
            return;
        }
        if let Some(Said::Together(picks)) = &mut self.said {
            for (at, wanted) in changes {
                picks.rows[at].wanted = wanted;
                picks.rows[at].held = !wanted;
            }
        }
        self.try_picks(cx);
        cx.notify();
    }

    /// The questions of these worktrees whose agents have not had an answer:
    /// what the user agrees to pass over.
    fn passed_over<'a>(
        &self,
        repository: &str,
        names: impl Iterator<Item = &'a String>,
    ) -> Vec<u64> {
        let of = |name: &String| {
            let unanswered = self.unanswered_in(&Place::new(repository, name));
            let ids: Vec<u64> = unanswered.iter().map(|question| question.id).collect();
            ids
        };
        names.flat_map(of).collect()
    }

    /// The worktrees of a repository that were said to be ready and are not
    /// merged, in the order of the list. One that is only late is among them:
    /// what is tested is the result. Those that are merged by pull request are
    /// not: GitHub tests them (ADR 0065).
    fn said_ready<'a>(&'a self, repository: &'a str) -> impl Iterator<Item = &'a WorktreeInfo> {
        self.worktrees.iter().filter(move |worktree| {
            let readiness = worktree.readiness.as_ref();
            worktree.repository == repository
                && !worktree.name.is_empty()
                && !worktree.branch.is_empty()
                && !worktree.missing
                && !worktree.locked
                && worktree.together.is_none()
                && !worktree.by_pull_request
                && readiness.is_some_and(|readiness| !readiness.is_merged())
        })
    }

    /// What there is to ask the daemon about a repository, when two could go
    /// together.
    fn to_try(&self, repository: &str) -> Option<(String, Vec<Candidate>)> {
        let main = self.worktree(&Place::new(repository, ""))?;
        if main.missing || main.branch.is_empty() || self.is_merging(repository) {
            return None;
        }
        let candidates: Vec<Candidate> = self
            .said_ready(repository)
            .filter(|worktree| {
                // One that waits for an answer goes with others only if the
                // user ticks it.
                let place = Place::of_worktree(worktree);
                self.kept_aside(&place).is_none() && self.waits_for_an_answer(&place).is_none()
            })
            .map(|worktree| Candidate {
                name: worktree.name.clone(),
                head: worktree.head.clone(),
            })
            .collect();
        (candidates.len() > 1).then(|| (main.head.clone(), candidates))
    }

    /// Asks the daemon which worktrees go together, where what could changed
    /// since it was asked.
    pub(super) fn try_groups(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        // Those of this computer: another one puts its own together.
        let to_try: Vec<_> = places::repositories(&self.worktrees)
            .into_iter()
            .filter(|repository| crate::computers::computer_of(repository).is_none())
            .map(|repository| (repository.to_owned(), self.to_try(repository)))
            .collect();
        let is_known = |known: &String| to_try.iter().any(|(repository, _)| repository == known);
        self.groups.tried.retain(|known, _| is_known(known));
        for (repository, asked) in to_try {
            let Some((main, candidates)) = asked else {
                self.groups.tried.remove(&repository);
                continue;
            };
            let known = self.groups.tried.get(&repository);
            if known.is_some_and(|tried| tried.main == main && tried.candidates == candidates) {
                continue;
            }
            self.groups.tried.insert(
                repository.clone(),
                Tried {
                    main: main.clone(),
                    candidates: candidates.clone(),
                    answer: None,
                },
            );
            let client = client.clone();
            let of = (repository.clone(), candidates.clone());
            let trying = cx.background_spawn(async move { client.try_together(&of.0, &of.1) });
            cx.spawn(async move |this, cx| {
                let answer = trying.await;
                let _ = this.update(cx, |this, cx| {
                    let tried = this.groups.tried.get_mut(&repository);
                    // Something else was asked since.
                    let Some(tried) =
                        tried.filter(|tried| tried.main == main && tried.candidates == candidates)
                    else {
                        return;
                    };
                    match answer {
                        Ok(answer) => tried.answer = Some(answer),
                        // One that is older than this window does not know the
                        // question: there is no button.
                        Err(error) => {
                            log::warn!("cannot tell what goes together: {}", describe(&error));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The names of the worktrees of a repository that the button merges:
    /// those that go together, when at least two do, or else all of them,
    /// one after the other (ADR 0063).
    pub(crate) fn group_of(&self, repository: &str) -> Option<Vec<&str>> {
        let answer = self.answer_of(repository)?;
        if answer.base.is_empty() {
            return None;
        }
        let names = || answer.members.iter().map(|member| member.name.as_str());
        let going = answer.members.iter();
        let going: Vec<&str> = going
            .filter(|member| member.conflict.is_none())
            .map(|member| member.name.as_str())
            .collect();
        match going.len() {
            0 => None,
            1 if answer.members.len() > 1 => Some(names().collect()),
            1 => None,
            _ => Some(going),
        }
    }

    /// What the daemon said of a repository, while it is still about what
    /// would be asked now: until it is asked again, a worktree whose agent
    /// began to work since is not among them any more.
    fn answer_of(&self, repository: &str) -> Option<&Combination> {
        let tried = self.groups.tried.get(repository)?;
        let (main, candidates) = self.to_try(repository)?;
        (tried.main == main && tried.candidates == candidates)
            .then_some(tried.answer.as_ref())
            .flatten()
    }

    /// Whether none of them go together: the button merges one, and the
    /// others after it once their agents resolved their conflicts (ADR 0063).
    pub(crate) fn is_in_turn(&self, repository: &str) -> bool {
        let answer = self.answer_of(repository);
        answer.is_some_and(|answer| {
            let going = answer.members.iter();
            going.filter(|member| member.conflict.is_none()).count() == 1
        }) && self.group_of(repository).is_some()
    }

    /// What the list calls a worktree, by its name.
    fn label_of(&self, repository: &str, name: &str) -> String {
        let place = Place::new(repository, name);
        places::name(&place, self.worktree(&place))
    }

    // ---------------------------------------------------------- The list

    /// What the line of a worktree has to do with others that are merged at
    /// once, or could be.
    pub(super) fn together_in_words(&self, place: &Place) -> Option<Voices> {
        if !place.is_attached() {
            return None;
        }
        if let Some(merge) = self.merge_at(place) {
            // The names are not told again when their lines are right under.
            let names = (!self.are_listed(&place.repository, merge))
                .then(|| names_in_voices(&names_of(merge)));
            let state = match merge.step {
                TogetherStep::Failed(_) => "the tests failed",
                TogetherStep::Repairing => "being repaired",
                TogetherStep::Reviewing => "being reviewed",
                TogetherStep::Passed(_) => "waits for you",
                TogetherStep::Stopped(_) => "stopped",
                TogetherStep::Unknown | TogetherStep::Testing | TogetherStep::Merging => {
                    return names;
                }
            };
            return Some(match names {
                Some(names) => Voices::ours(format!("{state} · ")).and(names),
                None => Voices::ours(state),
            });
        }
        let goes_on = self
            .sessions_of(place)
            .any(|session| matches!(status::mark(session), Mark::Working | Mark::Waiting));
        if let Some(member) = self.member_of_merge(place) {
            // Under the line of the merge, it says what it brings.
            let brings = (!member.summary.is_empty()).then(|| Voices::theirs(&member.summary));
            return (!goes_on).then(|| brings.unwrap_or_else(|| Voices::ours("being merged")));
        }
        let mut ready = self.said_ready(&place.repository);
        let is_ready = ready.any(|worktree| worktree.name == place.worktree);
        if !is_ready || goes_on {
            return None;
        }
        if self.is_merging(&place.repository) {
            return Some(Voices::ours("to update after this merge"));
        }
        // Said whether others go or not: that is why there is no button.
        let answer = self.answer_of(&place.repository)?;
        if answer.base.is_empty() {
            return None;
        }
        let mut members = answer.members.iter();
        let member = members.find(|member| member.name == place.worktree)?;
        let label = |name: &str| self.label_of(&place.repository, name);
        let conflict = conflict_in_voices(member.conflict.as_ref()?, &answer.base, label);
        Some(Voices::ours("ready to merge · ").and(conflict))
    }

    /// The mark of the line of a merge.
    pub(super) fn mark_of_merge(&self, place: &Place) -> Option<Mark> {
        Some(match self.merge_at(place)?.step {
            TogetherStep::Failed(_) | TogetherStep::Stopped(_) => Mark::Failed,
            TogetherStep::Passed(_) => Mark::Waiting,
            // As its agent is, which can wait for the user.
            TogetherStep::Repairing | TogetherStep::Reviewing => {
                let tabs: Vec<&SessionInfo> = places::tabs(&self.sessions, place).collect();
                status::mark_of_place(&tabs).unwrap_or(Mark::Working)
            }
            TogetherStep::Unknown | TogetherStep::Testing | TogetherStep::Merging => Mark::Working,
        })
    }

    /// How a worktree is drawn in the tree, when some of its repository go
    /// together and it is one of them or above one.
    pub(super) fn thread_of(&self, place: &Place) -> Option<Thread> {
        if !place.is_attached() {
            return None;
        }
        let group = self.group_of(&place.repository)?;
        let order = places::attached(&self.worktrees, &place.repository);
        let at = order.iter().position(|name| *name == place.worktree)?;
        let last = order.iter().rposition(|name| group.contains(name))?;
        if group.contains(&place.worktree.as_str()) {
            Some(Thread::Goes { last: at == last })
        } else {
            (at < last).then_some(Thread::Passes)
        }
    }

    /// Whether the pointer is on the button that merges this one with others.
    pub(super) fn is_lit(&self, place: &Place) -> bool {
        self.groups.lit.as_ref() == Some(&place.repository)
            && matches!(self.thread_of(place), Some(Thread::Goes { .. }))
    }

    /// What the button on the line of the main working tree says, when some
    /// worktrees go together.
    pub(crate) fn words_of_group(&self, place: &Place) -> Option<String> {
        if place.is_attached() || place.is_loose() {
            return None;
        }
        let group = self.group_of(&place.repository)?;
        Some(if self.is_in_turn(&place.repository) {
            format!("Merge {} one after the other", group.len())
        } else {
            format!("Merge {} together", group.len())
        })
    }

    /// That button.
    pub(super) fn group_button(
        &self,
        index: usize,
        place: &Place,
        selected: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let words = self.words_of_group(place)?;
        let colors = look.colors;
        let (ground, written) = under_the_pointer(selected, &colors);
        let names: Vec<String> = self
            .group_of(&place.repository)?
            .into_iter()
            .map(|name| self.label_of(&place.repository, name))
            .collect();
        let (asked, lit) = (place.repository.clone(), place.repository.clone());
        Some(
            div()
                .id(("together", index))
                .named(&self.drawn, || format!("together:{}", place.repository))
                .relative()
                .flex_shrink_0()
                .h(px(20.))
                .px(px(7.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .border_2()
                .border_color(tree_line(&colors, selected))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .hover(move |style| style.bg(ground).text_color(written))
                .tooltip(Tip::of(names.join(", "), look))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.groups.lit = over.then(|| lit.clone());
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    // The line under the button is not what was clicked.
                    cx.stop_propagation();
                    this.ask_to_merge_together(&asked, window, cx);
                }))
                .child(small(words).ours())
                .into_any_element(),
        )
    }

    // ------------------------------------------------------ The question

    /// What leads from the question about a worktree to what it holds: its
    /// changes, and what its agent said last, with a gold dot while that was
    /// not read (ADR 0055). `at` tells it from the others of a question.
    pub(super) fn details(
        &self,
        at: usize,
        place: &Place,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let unread = self.unread(place).is_some();
        // Where no agent said anything, there is nothing to lead to.
        let has_words = unread || self.who_said_ready(place).is_some();
        let link = |id: (&'static str, usize), part: String, words: &'static str| {
            div()
                .id(id)
                .named(&self.drawn, || part)
                .flex_shrink_0()
                .h(px(20.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.line)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.accent))
                .child(small(words).ours())
        };
        let (to_changes, to_words) = (place.clone(), place.clone());
        // A worktree that is ready has its review in words there (ADR 0059).
        let ready = self.end_of(place) == Some(End::Ready);
        let changes = link(
            ("changes", at),
            format!("changes:{}", place.worktree),
            if ready { "Review" } else { "Changes" },
        )
        .when(ready && self.has_unseen_words(place), |link| {
            link.child(div().size(px(6.)).rounded_full().bg(colors.gold))
        })
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            // The box of the row is not what was clicked.
            cx.stop_propagation();
            this.look_into(&to_changes, true, window, cx);
        }));
        let words = link(
            ("last-words", at),
            format!("last-words:{}", place.worktree),
            "Last words",
        )
        .when(unread, |link| {
            link.child(div().size(px(6.)).rounded_full().bg(colors.gold))
        })
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.look_into(&to_words, false, window, cx);
        }));
        div()
            .flex_shrink_0()
            .flex()
            .gap(px(6.))
            .child(changes)
            .when(has_words, |links| links.child(words))
    }

    /// Leaves the question for a worktree it is about: its changes, or the
    /// tab of the agent that said something last there. The question is set
    /// aside, and asked again as it was left by the same button.
    pub(super) fn look_into(
        &mut self,
        place: &Place,
        changes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Said::Together(picks)) = self.said.take() {
            self.groups.aside = Some(picks);
        }
        if changes {
            self.open_review(place, window, cx);
            if self.review().is_none() || self.place != *place {
                self.select_place(place.clone(), window, cx);
            }
            return;
        }
        match self.unread(place).or_else(|| self.who_said_ready(place)) {
            Some(session) => self.select(session, window, cx),
            None => self.select_place(place.clone(), window, cx),
        }
        self.show_selection(window, cx);
    }

    /// The tab of the agent that said a worktree is ready, while it is open.
    fn who_said_ready(&self, place: &Place) -> Option<SessionId> {
        let readiness = self.worktree(place)?.readiness.as_ref()?;
        let session = readiness.session.as_ref()?;
        self.session(session).map(|tab| tab.id.clone())
    }

    /// Asks whether to merge the worktrees of a repository that go together.
    pub(crate) fn ask_to_merge_together(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.group_of(repository).is_none() {
            return;
        }
        self.groups.lit = None;
        let rows = self.said_ready(repository).map(|worktree| {
            let place = Place::of_worktree(worktree);
            Pick {
                name: worktree.name.clone(),
                head: worktree.head.clone(),
                wanted: self.kept_aside(&place).is_none() && self.held_back(&place).is_none(),
                held: self.waits_for_an_answer(&place).is_some(),
            }
        });
        let mut picks = Picks {
            repository: repository.to_owned(),
            rows: rows.collect(),
            delete_branches: true,
            carry_on: true,
            in_turn: self.is_in_turn(repository),
            ..Picks::default()
        };
        // As it was left, for those that are still what they were.
        let aside = self.groups.aside.take();
        if let Some(aside) = aside.filter(|aside| aside.repository == repository) {
            for pick in &mut picks.rows {
                let mut was = aside.rows.iter();
                let was = was.find(|was| was.name == pick.name && was.head == pick.head);
                if let Some(was) = was {
                    pick.wanted &= was.wanted;
                }
            }
            picks.delete_branches = aside.delete_branches;
            picks.carry_on = aside.carry_on;
        }
        let answer = self.groups.tried.get(repository);
        let answer = answer.and_then(|tried| tried.answer.clone());
        picks.told = answer.map(|answer| (picks.wanted(), answer));
        let asked = (picks.rows.iter())
            .map(|pick| (Place::new(repository, &pick.name), pick.head.clone()))
            .collect();
        self.say(Said::Together(Box::new(picks)), window, cx);
        self.look_for_leaks(asked, window, cx);
        // The script that runs the tests can have been written since.
        self.try_picks(cx);
        // And what was committed since the last listing is noticed.
        self.list_worktrees(window, cx);
    }

    /// Asks the daemon about the boxes that are ticked.
    fn try_picks(&mut self, cx: &mut Context<Self>) {
        let (Some(Said::Together(picks)), Some(client)) = (&self.said, self.client.clone()) else {
            return;
        };
        let (repository, wanted) = (picks.repository.clone(), picks.wanted());
        let of = wanted.clone();
        let trying = cx.background_spawn(async move { client.try_together(&repository, &of) });
        cx.spawn(async move |this, cx| {
            let answer = trying.await;
            let _ = this.update(cx, |this, cx| {
                let Some(Said::Together(picks)) = &mut this.said else {
                    return;
                };
                if let Ok(answer) = answer
                    && picks.wanted() == wanted
                {
                    picks.told = Some((wanted, answer));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What becomes of one of the worktrees that are asked about.
    fn fate(&self, picks: &Picks, pick: &Pick) -> Fate {
        let place = Place::new(&picks.repository, &pick.name);
        if self.head_of(&place) != pick.head {
            return Fate::Out("it has changed since".to_owned());
        }
        if let Some(why) = self.kept_aside(&place) {
            return Fate::Out(why.to_owned());
        }
        if !pick.wanted {
            return Fate::Stays;
        }
        let told = picks.told.as_ref().and_then(|(_, answer)| {
            let mut members = answer.members.iter();
            let member = members.find(|member| member.name == pick.name)?;
            Some((member.conflict.as_ref()?, &answer.base))
        });
        match told {
            Some((conflict, base)) => {
                let label = |name: &str| self.label_of(&picks.repository, name);
                let mut why = conflict_in_words(conflict, base, label);
                let files = files_in_words(&conflict.files);
                if !files.is_empty() {
                    why = format!("{why}: {files}");
                }
                Fate::Out(why)
            }
            None => Fate::Goes,
        }
    }

    /// Those that are merged if the user agrees.
    fn going<'a>(&self, picks: &'a Picks) -> Vec<&'a Pick> {
        let rows = picks.rows.iter();
        rows.filter(|pick| self.fate(picks, pick) == Fate::Goes)
            .collect()
    }

    /// Whether it is one worktree, which has all that the main one has: it is
    /// merged as from its own line, without another test.
    fn is_alone(&self, picks: &Picks, going: &[&Pick]) -> bool {
        let [only] = going else {
            return false;
        };
        let known = self.worktree(&Place::new(&picks.repository, &only.name));
        known
            .and_then(|known| known.readiness.as_ref())
            .is_some_and(gypaete_client::Readiness::is_up_to_date)
    }

    /// Whether agreeing would merge one worktree at once, without a test.
    pub(super) fn is_one_alone(&self, picks: &Picks) -> bool {
        let going = self.going(picks);
        self.is_alone(picks, &going) && !self.goes_in_turn(picks, &going)
    }

    /// The commits that are merged if the user agrees, now or once their
    /// agents resolved a conflict.
    pub(super) fn heads_that_go(&self, picks: &Picks) -> Vec<(Place, String)> {
        let going = self.going(picks).into_iter().chain(self.to_carry_on(picks));
        going
            .map(|pick| {
                let place = Place::new(&picks.repository, &pick.name);
                (place, pick.head.clone())
            })
            .collect()
    }

    /// Whether a worktree has all that the main working tree has, so that
    /// this one is only brought forward to it.
    pub(super) fn is_up_to_date(&self, place: &Place) -> bool {
        let readiness = self
            .worktree(place)
            .and_then(|known| known.readiness.as_ref());
        readiness.is_some_and(gypaete_client::Readiness::is_up_to_date)
    }

    /// Merges alone a worktree that is ready, but that the main working tree
    /// moved on from: the two are put together and tested first, as
    /// worktrees merged at once are (ADR 0057).
    pub(super) fn merge_with_main(
        &mut self,
        repository: String,
        name: String,
        head: String,
        delete_branches: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mut close, inactive) = self.inside(&repository, &name);
        close.extend(inactive);
        let unanswered = self.passed_over(&repository, [&name].into_iter());
        let seen = self.seen_leaks(&repository, &[(name.clone(), head.clone())]);
        let merge = TogetherRequest::Merge(MergeTogether {
            worktrees: vec![Candidate { name, head }],
            close,
            delete_branches,
            start: start(),
            then: Vec::new(),
            unanswered,
            seen,
        });
        self.groups.awaited = Some((repository.clone(), self.place.clone()));
        self.ask_of_the_merge(repository, "It was not merged", merge, window, cx);
    }

    /// Agrees to merge a worktree by itself once its review ends well, at
    /// the commit it has, or takes that back (ADR 0064). The daemon keeps
    /// it: it holds while no window is open.
    pub(super) fn agree_ahead(
        &mut self,
        place: &Place,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let worktree = Candidate {
            name: place.worktree.clone(),
            head: self.head_of(place),
        };
        let asked = if on {
            TogetherRequest::OnceReviewed {
                worktree,
                start: start(),
            }
        } else {
            TogetherRequest::NotOnceReviewed(worktree)
        };
        let failed = if on {
            "It is not merged once reviewed"
        } else {
            "It is still merged once reviewed"
        };
        self.ask_of_the_merge(place.repository.clone(), failed, asked, window, cx);
    }

    /// Whether the user can agree: at least one goes, and the daemon has
    /// answered about these very boxes.
    pub(super) fn can_merge_together(&self, picks: &Picks) -> bool {
        let is_told = picks
            .told
            .as_ref()
            .is_some_and(|(of, _)| *of == picks.wanted());
        is_told && !self.going(picks).is_empty()
    }

    /// Ticks a box of the question, or unticks it: that of a row, or that of
    /// the branches past the last one.
    fn toggle_pick(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(Said::Together(picks)) = &self.said else {
            return;
        };
        let fixed = picks.rows.get(at).is_some_and(|pick| {
            // One that conflicts is freed by unticking the other.
            matches!(self.fate(picks, pick), Fate::Out(_))
        });
        if fixed {
            return;
        }
        if let Some(Said::Together(picks)) = &mut self.said {
            match picks.rows.get_mut(at) {
                Some(pick) => {
                    pick.wanted = !pick.wanted;
                    pick.held = false;
                }
                None => picks.delete_branches = !picks.delete_branches,
            }
        }
        self.try_picks(cx);
        cx.notify();
    }

    /// Ticks or unticks the box for those that conflict.
    fn toggle_carry(&mut self, cx: &mut Context<Self>) {
        if let Some(Said::Together(picks)) = &mut self.said {
            picks.carry_on = !picks.carry_on;
        }
        cx.notify();
    }

    /// The same for the box that Space is for.
    pub(super) fn toggle_pick_shown(&mut self, cx: &mut Context<Self>) {
        if let Some(Said::Together(picks)) = &self.said {
            self.toggle_pick(picks.at.unwrap_or(picks.rows.len()), cx);
        }
    }

    /// Takes back what is asked about worktrees that are merged at once when
    /// there is nothing left to ask.
    pub(super) fn withdraw_what_is_merged(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_over = match &self.said {
            Some(Said::Together(picks)) => {
                let is_out = |pick: &Pick| matches!(self.fate(picks, pick), Fate::Out(_));
                self.is_merging(&picks.repository) || picks.rows.iter().all(is_out)
            }
            Some(Said::GivingUp { repository }) => !self.is_merging(repository),
            _ => return,
        };
        if is_over {
            self.said = None;
            self.show_selection(window, cx);
            return;
        }
        // One that cannot go any more leaves its place to another.
        let Some(Said::Together(picks)) = &self.said else {
            return;
        };
        let gone: Vec<usize> = (picks.rows.iter().enumerate())
            .filter(|(_, pick)| {
                let place = Place::new(&picks.repository, &pick.name);
                pick.wanted
                    && (self.head_of(&place) != pick.head || self.kept_aside(&place).is_some())
            })
            .map(|(at, _)| at)
            .collect();
        if gone.is_empty() {
            return;
        }
        if let Some(Said::Together(picks)) = &mut self.said {
            for at in gone {
                picks.rows[at].wanted = false;
            }
        }
        self.try_picks(cx);
    }

    /// Does what the user agreed to.
    pub(super) fn merge_together(
        &mut self,
        picks: &Picks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let going = self.going(picks);
        let repository = picks.repository.clone();
        let has_check = picks.told.as_ref().is_some_and(|(_, told)| told.has_check);
        let then = self.to_carry_on(picks);
        if self.is_alone(picks, &going) && !self.goes_in_turn(picks, &going) {
            let (name, head) = (going[0].name.clone(), going[0].head.clone());
            let delete = picks.delete_branches;
            self.remove_worktree(repository, name, Removing::Merge(head), delete, window, cx);
            return;
        }
        if !has_check {
            self.have_the_check_written(repository, window, cx);
            return;
        }
        // Those that go after too, with the agents that resolve them.
        let close = going
            .iter()
            .chain(then.iter())
            .flat_map(|pick| {
                let (mut active, inactive) = self.inside(&repository, &pick.name);
                active.extend(inactive);
                active
            })
            .collect();
        let agreed = going.iter().chain(then.iter()).map(|pick| &pick.name);
        let unanswered = self.passed_over(&repository, agreed);
        let heads: Vec<_> = (going.iter().chain(then.iter()))
            .map(|pick| (pick.name.clone(), pick.head.clone()))
            .collect();
        let seen = self.seen_leaks(&repository, &heads);
        let worktrees = going
            .iter()
            .map(|pick| Candidate {
                name: pick.name.clone(),
                head: pick.head.clone(),
            })
            .collect();
        let merge = TogetherRequest::Merge(MergeTogether {
            worktrees,
            close,
            delete_branches: picks.delete_branches,
            start: start(),
            then: (then.iter())
                .map(|pick| Candidate {
                    name: pick.name.clone(),
                    head: pick.head.clone(),
                })
                .collect(),
            unanswered,
            seen,
        });
        self.groups.awaited = Some((repository.clone(), self.place.clone()));
        self.ask_of_the_merge(repository, "They were not merged", merge, window, cx);
    }

    /// Those that conflict, that go after the others once their agents
    /// resolved it, if the box for it is ticked (ADR 0056).
    fn conflicting<'a>(&self, picks: &'a Picks) -> Vec<&'a Pick> {
        let Some((_, told)) = &picks.told else {
            return Vec::new();
        };
        (picks.rows.iter())
            .filter(|pick| {
                let place = Place::new(&picks.repository, &pick.name);
                let mut members = told.members.iter();
                pick.wanted
                    && self.head_of(&place) == pick.head
                    && self.kept_aside(&place).is_none()
                    && members.any(|member| member.name == pick.name && member.conflict.is_some())
            })
            .collect()
    }

    /// Whether one goes, and those that conflict after it, once their agents
    /// resolved it (ADR 0063).
    fn goes_in_turn(&self, picks: &Picks, going: &[&Pick]) -> bool {
        let has_check = picks.told.as_ref().is_some_and(|(_, told)| told.has_check);
        going.len() == 1
            && picks.carry_on
            && (has_check || picks.in_turn)
            && !self.conflicting(picks).is_empty()
    }

    fn to_carry_on<'a>(&self, picks: &'a Picks) -> Vec<&'a Pick> {
        // Without the script that runs the tests, nothing goes by itself.
        let has_check = picks.told.as_ref().is_some_and(|(_, told)| told.has_check);
        if picks.carry_on && has_check {
            self.conflicting(picks)
        } else {
            Vec::new()
        }
    }

    /// Has an agent write the script that runs the tests, or shows where one
    /// does already.
    fn have_the_check_written(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = Place::new(&repository, SCRIPT_WORKTREE);
        if self.worktree(&there).is_some() {
            self.select_place(there, window, cx);
            return;
        }
        self.start_with(
            "No agent was started",
            move |client| client.write_check(&repository, start()).map(Some),
            window,
            cx,
        );
    }

    /// Asks the daemon for something about a merge, away from the UI thread.
    fn ask_of_the_merge(
        &mut self,
        repository: String,
        failed: &'static str,
        asked: TogetherRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_with(
            failed,
            move |client| client.together(&repository, asked),
            window,
            cx,
        );
    }

    /// The same, for anything that can start a session, which is then shown.
    fn start_with(
        &mut self,
        failed: &'static str,
        ask: impl FnOnce(&Client) -> Result<Option<SessionInfo>, ClientError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let asking = cx.background_spawn(async move { ask(&client) });
        cx.spawn_in(window, async move |this, cx| {
            let done = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match done {
                    Ok(Some(session)) => {
                        let id = session.id.clone();
                        this.remember(session);
                        this.select(id, window, cx);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        this.groups.awaited = None;
                        let refusal = Said::Refusal {
                            what: failed.to_owned(),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                    }
                }
                // The daemon says that its worktrees changed: asked without
                // waiting to be told.
                this.list_worktrees(window, cx);
            });
        })
        .detach();
    }

    // -------------------------------------------------- What it comes to

    /// Takes in how far the merges are, now that the worktrees were listed
    /// again. `before` is what they were.
    pub(super) fn follow_merges(
        &mut self,
        before: &[WorktreeInfo],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of = |worktrees: &[WorktreeInfo]| -> Vec<(String, Together)> {
            let merges = worktrees.iter();
            merges
                .filter_map(|known| Some((known.repository.clone(), known.together.clone()?)))
                .collect()
        };
        let (before, now) = (of(before), of(&self.worktrees));
        let places = |(repository, merge): &(String, Together)| -> Vec<Place> {
            let members = merge.members.iter();
            members
                .map(|member| Place::new(repository, &member.name))
                .collect()
        };
        let members: Vec<Place> = now.iter().flat_map(places).collect();
        for place in before.iter().flat_map(places) {
            if !members.contains(&place) {
                self.bones.stays(&place);
            }
        }
        for place in members {
            self.bones.may_leave(place);
        }
        for (repository, merge) in &now {
            let known = before.iter().find(|(known, _)| known == repository);
            let is_new = known.is_some_and(|(_, known)| known.step != merge.step);
            let place = self.merging(repository).map(|(place, _)| place);
            let is_shown = window.is_window_active() && place.as_ref() == Some(&self.place);
            if is_new
                && !is_shown
                && let Some(notice) = news(repository, merge)
            {
                self.tell(notice, cx);
            }
        }
        // What this window asked for is shown, unless the user went elsewhere
        // meanwhile.
        if let Some((repository, from)) = &self.groups.awaited
            && let Some((place, _)) = self.merging(repository)
        {
            let stayed = *from == self.place;
            self.groups.awaited = None;
            if stayed {
                self.select_place(place, window, cx);
            }
        }
    }

    /// Shows the session that a merge started on the page of that merge, when
    /// the page has none on it: the page can be there before the tests are, and
    /// tests that are run again have another session.
    pub(super) fn show_what_a_merge_started(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_empty = matches!(self.selection, Selection::Nothing);
        if is_empty && self.merge_at(&self.place).is_some() {
            self.selection = self.tab_to_show(&self.place);
            if !matches!(self.selection, Selection::Nothing) {
                self.show_selection(window, cx);
            }
        }
    }

    /// Worktrees were merged at once: their lines fall, and it is said.
    pub(super) fn were_merged(&mut self, merged: &MergedTogether, cx: &mut Context<Self>) {
        for name in &merged.names {
            self.bones.left(Place::new(&merged.repository, name), true);
        }
        let base = base_in_words(&merged.base);
        let names: Vec<&str> = merged.names.iter().map(String::as_str).collect();
        // A set that went by itself, once its agents resolved their
        // conflicts (ADR 0056).
        let then = if merged.round > 0 {
            " after their conflicts"
        } else {
            ""
        };
        let title = match names[..] {
            [one] => format!("{one} merged into {base}{then}"),
            _ => format!("{} merged into {base}{then}", names.len()),
        };
        let not_looked_at = self.without_a_look(
            &merged.repository,
            &Leaks {
                looked: merged.looked,
                trouble: merged.trouble.clone(),
                ..Leaks::default()
            },
            cx,
        );
        let body: Vec<String> = [names.join(", ")]
            .into_iter()
            .chain(merged.resolved.iter().cloned())
            .chain(merged.left.iter().cloned())
            .chain(would_have_gone(&merged.would_go))
            .chain(not_looked_at)
            .collect();
        let notice = Notice {
            about: About::Merge(merged.repository.clone()),
            title,
            body: body.join(". "),
        };
        self.tell(notice, cx);
    }

    /// Has the page of the merge that is asked for in a repository shown once
    /// it is there, unless the user goes elsewhere meanwhile.
    pub(super) fn await_merge(&mut self, repository: &str) {
        self.groups.awaited = Some((repository.to_owned(), self.place.clone()));
    }

    /// No merge comes of what was asked.
    pub(super) fn no_merge_comes(&mut self) {
        self.groups.awaited = None;
    }

    /// Where a notification about the merges of a repository leads.
    pub(super) fn place_of_merge(&self, repository: &str) -> Place {
        self.merging(repository)
            .map_or_else(|| Place::new(repository, ""), |(place, _)| place)
    }

    /// Gives a merge up. It is asked first when an agent worked for it: what
    /// it did is thrown away.
    fn ask_to_give_up(&mut self, repository: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, merge)) = self.merging(repository) else {
            return;
        };
        let repository = repository.to_owned();
        if merge.agent.is_some() || merge.repairs > 0 {
            self.say(Said::GivingUp { repository }, window, cx);
        } else {
            self.give_up(repository, window, cx);
        }
    }

    pub(super) fn give_up(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = TogetherRequest::Cancel;
        self.ask_of_the_merge(repository, "The merge was not given up", asked, window, cx);
    }

    // ---------------------------------------------------------- Drawing

    /// The question about worktrees that go together.
    pub(super) fn together_dialog(&self, picks: &Picks, look: Look, cx: &mut Context<Self>) -> Div {
        let colors = look.colors;
        let going = self.going(picks);
        let told = picks.told.as_ref().map(|(_, told)| told);
        let base = base_in_words(told.map_or("", |told| &told.base));
        let in_turn = self.goes_in_turn(picks, &going);
        let alone = self.is_alone(picks, &going) && !in_turn;
        let has_check = alone || told.is_none_or(|told| told.has_check);
        let after = self.conflicting(picks).len();
        let title = match going[..] {
            [] => "Merge together?".to_owned(),
            [_] if in_turn => format!("Merge {} one after the other?", after + 1),
            [one] => format!("Merge {}?", self.label_of(&picks.repository, &one.name)),
            _ => format!("Merge {} together?", going.len()),
        };
        let runs = going.iter().any(|pick| {
            let (active, _) = self.inside(&picks.repository, &pick.name);
            let mut active = active.iter().filter_map(|id| self.session(id));
            active.any(|session| status::mark(session) == Mark::Program)
        });
        // Nothing is merged when the script is to be written.
        let agreed = going.iter().copied().chain(self.to_carry_on(picks));
        let agreed: Vec<Place> = agreed
            .filter(|_| has_check)
            .map(|pick| Place::new(&picks.repository, &pick.name))
            .collect();
        let without_answer = self.without_answer_shown(&agreed, look, cx);
        let ends = match (runs, going.len() == 1) {
            (false, _) => "",
            (true, true) => " What runs in its terminals is ended.",
            (true, false) => " What runs in their terminals is ended.",
        };
        let (first, text, agree) = if !has_check {
            (
                match going[..] {
                    [_] if in_turn => format!(
                        "Each has to be tested with {base} first, and {} does not say how.",
                        picks.repository
                    ),
                    [_] => format!(
                        "It is behind {base} and has to be tested with it first, and {} does not say how.",
                        picks.repository
                    ),
                    _ => format!(
                        "They have to be tested as one first, and {} does not say how.",
                        picks.repository
                    ),
                },
                "Gypaete runs the script .gypaete/check for it. An agent can write that script in \
                 a worktree of its own, which you review and merge like the others."
                    .to_owned(),
                "Have an agent write it",
            )
        } else if alone {
            (
                "The others stay as they are.".to_owned(),
                format!(
                    "Nothing is pushed. Once it is merged into {base}, its folder is removed.{ends}"
                ),
                "Merge and remove",
            )
        } else if in_turn {
            // Two rounds after the first, at most (ADR 0056).
            let beyond = if after > 2 {
                " After the first, two go that way at most: those left stay ready, or late, as \
                 usual."
            } else {
                ""
            };
            (
                format!(
                    "These conflict and cannot be merged at once. {} is merged first.",
                    self.label_of(&picks.repository, &going[0].name)
                ),
                format!(
                    "Then the agents of the others take it in, resolve the conflict and run \
                     their tests, and each is merged once the check passes, without you coming \
                     back.{beyond} Nothing is pushed, and their folders are removed.{ends}"
                ),
                "Check and merge",
            )
        } else if going.len() == 1 {
            // Late, so it is not what was tested that would be merged.
            (
                format!("It is put together with {base} in a folder apart, and checked there."),
                format!(
                    "If the check succeeds, {base} moves by itself and its folder is removed. \
                     Nothing is pushed.{ends}"
                ),
                "Check and merge",
            )
        } else {
            (
                "They are put together in a folder apart, and checked there.".to_owned(),
                format!(
                    "If the check succeeds, {base} moves by itself and their folders are removed. \
                     Nothing is pushed.{ends}"
                ),
                "Check and merge",
            )
        };

        let rows = picks.rows.iter().enumerate().map(|(at, pick)| {
            let fate = self.fate(picks, pick);
            let place = Place::new(&picks.repository, &pick.name);
            let about = self
                .worktree(&place)
                .and_then(|known| known.readiness.as_ref());
            let name = places::name(&place, self.worktree(&place));
            let name = match about {
                Some(about) => format!("{name} · {}", status::commits_in_words(about.ahead)),
                None => name,
            };
            let more = match &fate {
                Fate::Out(why) => why.clone(),
                Fate::Stays => self
                    .held_back(&place)
                    .map_or_else(String::new, |why| format!("Not ticked: {why}")),
                Fate::Goes => String::new(),
            };
            // What it asks, whatever its box is.
            let asks = self.unanswered_in(&place);
            let asks = asks.first().map(|question| question.title.clone());
            let more = match (asks, more.is_empty()) {
                (None, _) => more,
                (Some(title), true) => format!("Without your answer: {title}"),
                (Some(title), false) if fate == Fate::Stays => format!("{more} · {title}"),
                (Some(_), false) => more,
            };
            let is_out = matches!(fate, Fate::Out(_));
            // As its review in words says it (ADR 0059).
            let said = (!is_out).then(|| self.ready_row(&place, look)).flatten();
            let in_the_way = (!is_out)
                .then(|| self.in_the_way_in_the_question(&place))
                .flatten();
            div()
                .id(("pick", at))
                .named(&self.drawn, || format!("pick:{}", pick.name))
                .relative()
                .flex()
                .items_start()
                .gap(px(10.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(
                    colors
                        .accent
                        .opacity(if picks.at == Some(at) { 0.6 } else { 0. }),
                )
                .when(is_out, |row| row.text_color(colors.dim))
                .when(!is_out, |row| {
                    row.cursor_pointer().on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.toggle_pick(at, cx);
                        },
                    ))
                })
                .child(if is_out {
                    tick_box(false, look).border_color(colors.line)
                } else {
                    tick_box(fate == Fate::Goes, look)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(SharedString::from(name)))
                        .when(!more.is_empty(), |row| {
                            row.child(small(more).line_clamp(2).text_color(colors.dim))
                        })
                        .children(said)
                        .children(in_the_way.map(|words| {
                            small(words)
                                .named(&self.drawn, || format!("in the way:{}", pick.name))
                                .line_clamp(2)
                                .text_color(colors.dim)
                        })),
                )
                .child(self.details(at, &place, look, cx))
        });
        let rows: Vec<AnyElement> = rows.map(IntoElement::into_any_element).collect();
        let branches = has_check.then(|| {
            let words = if alone {
                "Delete its branch too"
            } else {
                "Delete their branches too"
            };
            let is_at = picks.at == Some(picks.rows.len());
            div()
                .id("tick")
                .named(&self.drawn, || "tick".to_owned())
                .relative()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.accent.opacity(if is_at { 0.6 } else { 0. }))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_pick(usize::MAX, cx);
                }))
                .child(tick_box(picks.delete_branches, look))
                .child(words)
        });
        // Those that conflict go after, once their agents resolved it.
        let conflicting = self.conflicting(picks).len();
        let carry = (has_check && conflicting > 0).then(|| {
            let words = match conflicting {
                1 => {
                    "Then merge the one that conflicts, once its agent resolved it and the check \
                      passes"
                }
                _ => {
                    "Then merge those that conflict, once their agents resolved it and the check \
                      passes"
                }
            };
            div()
                .id("carry")
                .named(&self.drawn, || "carry".to_owned())
                .relative()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .border_1()
                .border_color(colors.accent.opacity(0.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_carry(cx);
                }))
                .child(tick_box(picks.carry_on, look))
                .child(div().flex_1().min_w_0().child(words))
        });
        let agree = if has_check {
            self.agree_in_words(agree)
        } else {
            agree
        };
        let agree = main_button("agree", agree, self.can_agree(), false, look)
            .named(&self.drawn, || "agree".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(true, window, cx);
            }));
        let refuse = button("refuse", "Not yet", false, look)
            .named(&self.drawn, || "refuse".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.answer(false, window, cx);
            }));
        Self::dialog_content(
            title,
            asked(look)
                .children(without_answer)
                .child(div().child(SharedString::from(first)))
                .child(
                    // As many as there are, without the buttons going away.
                    div()
                        .id("picks")
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(rows),
                )
                .children(self.leaks_in_the_question(look))
                .child(div().text_color(colors.dim).child(SharedString::from(text)))
                .children(carry)
                .children(branches),
            if self.takes_a_click() {
                TAKES_A_CLICK
            } else {
                "Enter agrees, Space ticks"
            },
            [Some(refuse), Some(agree)],
            look,
        )
    }

    /// Where a merge is and what each worktree brings, above the terminal
    /// that shows its tests, with what the user can do.
    pub(super) fn together_shown(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let elsewhere = crate::computers::computer_of(&self.place.repository).is_some();
        if self.in_page() || self.client.is_none() || elsewhere {
            return None;
        }
        let merge = self.merge_at(&self.place)?;
        let colors = look.colors;
        let repository = self.place.repository.clone();
        let (title, more) = told_of(merge, !self.is_repair_unreviewed(merge));
        let mut answers = div().flex().flex_shrink_0().gap(px(8.));
        if merge.step != TogetherStep::Merging {
            let repository = repository.clone();
            answers = answers.child(
                button("give-up", "Cancel", false, look)
                    .named(&self.drawn, || "give-up".to_owned())
                    .relative()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.ask_to_give_up(&repository, window, cx);
                    })),
            );
        }
        let next = match merge.step {
            TogetherStep::Failed(_) => Some("Ask an agent to fix it"),
            TogetherStep::Passed(_) if self.is_repair_unreviewed(merge) => Some("Review"),
            TogetherStep::Passed(_) if !merge.leaks.is_empty() => Some("Merge anyway"),
            TogetherStep::Passed(_) => Some("Merge"),
            TogetherStep::Reviewing => Some("Merge without waiting"),
            _ => None,
        };
        answers = answers.children(next.map(|words| {
            button("next-step", words, true, look)
                .named(&self.drawn, || "next-step".to_owned())
                .relative()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.go_on_with_the_merge(window, cx);
                }))
        }));
        let goes_on = matches!(
            merge.step,
            TogetherStep::Unknown | TogetherStep::Testing | TogetherStep::Merging
        );
        // Where the user can merge, whatever else it waits for them for.
        let can_be = matches!(
            merge.step,
            TogetherStep::Passed(_) | TogetherStep::Reviewing
        );
        let members: Vec<Place> = (merge.members.iter())
            .filter(|_| can_be)
            .map(|member| Place::new(&repository, &member.name))
            .collect();
        let without_answer = self.without_answer_shown(&members, look, cx);
        Some(
            div()
                .flex_shrink_0()
                .px(px(20.))
                .py(px(8.))
                .bg(colors.raised)
                .border_b_1()
                .border_color(colors.line)
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::BOLD)
                                        .child(SharedString::from(title)),
                                )
                                .child(small(more).line_clamp(2).text_color(colors.dim)),
                        )
                        .child(answers),
                )
                .when(!merge.leaks.is_empty(), |shown| {
                    shown.child(leaks::listed(
                        merge.leaks.iter().map(|leak| (None, leak)),
                        merge.more_leaks as usize,
                        look,
                    ))
                })
                .when(goes_on && !look.compact, |shown| {
                    shown
                        .child(Self::brought(merge, look))
                        .child(self.steps(merge, look))
                })
                .children(without_answer)
                .children(self.found_of_the_repair(merge, look))
                .into_any_element(),
        )
    }

    /// What each worktree brings.
    fn brought(merge: &Together, look: Look) -> impl IntoElement + use<> {
        let lines = merge.members.iter().map(|member| {
            let commits = status::commits_in_words(member.commits);
            let more = if member.summary.is_empty() {
                commits
            } else {
                format!("{commits} · {}", member.summary)
            };
            div()
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(SharedString::from(member.branch.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(look.colors.dim)
                        .child(SharedString::from(format!("· {more}"))),
                )
        });
        let lines: Vec<Div> = lines.collect();
        div()
            .id("brought")
            .max_h(px(130.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(lines)
    }

    /// The steps of a merge, and which it is at.
    fn steps(&self, merge: &Together, look: Look) -> impl IntoElement + use<> {
        let colors = look.colors;
        let at = match merge.step {
            TogetherStep::Merging => 2,
            _ => 1,
        };
        let words = [
            Voices::ours("Put together"),
            Voices::ours("Running the tests"),
            Voices::ours("Move ").and_theirs(base_in_words(&merge.base)),
            Voices::ours("Remove their folders"),
        ];
        let steps = words.into_iter().enumerate().map(|(step, words)| {
            let mark = match step.cmp(&at) {
                std::cmp::Ordering::Less => {
                    Some(self.mark(Mark::Done, colors.done, look).into_any_element())
                }
                std::cmp::Ordering::Equal => Some(
                    self.mark(Mark::Working, colors.working, look)
                        .into_any_element(),
                ),
                std::cmp::Ordering::Greater => None,
            };
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .children(mark)
                .child(small_said(words))
                .when(step > at, |later| later.text_color(colors.dim))
        });
        let steps: Vec<Div> = steps.collect();
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(18.))
            .gap_y(px(4.))
            .children(steps)
    }

    /// Whether an agent repaired something that nobody else has seen: neither
    /// the user, nor a reviewer that found nothing against it.
    fn is_repair_unreviewed(&self, merge: &Together) -> bool {
        merge.repairs > 0 && !is_repair_cleared(merge) && self.is_unreviewed(&self.place)
    }

    /// What the reviewer of a repair found, for the user: what it does, and
    /// each point that is left open, with what its author answered.
    fn found_of_the_repair(
        &self,
        merge: &Together,
        look: Look,
    ) -> Option<impl IntoElement + use<>> {
        let review = merge.review.as_ref();
        let over = review.filter(|review| review.step == ReviewStep::Over);
        let verdict = over.and_then(|review| review.verdict.as_ref())?;
        if !matches!(merge.step, TogetherStep::Passed(_)) {
            return None;
        }
        let colors = look.colors;
        let points = verdict.blocking().map(|point| {
            let answer = (!point.answer.is_empty())
                .then(|| small(format!("Its author: “{}”", point.answer)).italic());
            div()
                .flex()
                .flex_col()
                .pl(px(10.))
                .border_l_2()
                .border_color(colors.gold)
                .child(SharedString::from(point.what.clone()))
                .children(answer.map(|answer| answer.text_color(colors.dim)))
        });
        let points: Vec<Div> = points.collect();
        let does =
            (!verdict.does.is_empty()).then(|| small(verdict.does.clone()).text_color(colors.dim));
        Some(
            div()
                .id("found-of-the-repair")
                .named(&self.drawn, || "found-of-the-repair".to_owned())
                .max_h(px(130.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(does)
                .children(points),
        )
    }

    /// Does what the main button of the page of a merge says.
    fn go_on_with_the_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place.clone();
        let Some(merge) = self.merge_at(&place) else {
            return;
        };
        let repository = place.repository.clone();
        match merge.step {
            TogetherStep::Failed(_) => {
                let agent = merge.agent.clone();
                let repair = TogetherRequest::Repair(start());
                self.ask_of_the_merge(repository, "No agent was asked", repair, window, cx);
                // The one that is there already is asked again.
                if let Some(agent) = agent.filter(|agent| self.session(agent).is_some()) {
                    self.select(agent, window, cx);
                }
            }
            TogetherStep::Passed(_) if self.is_repair_unreviewed(merge) => {
                self.open_review(&place, window, cx);
            }
            TogetherStep::Passed(_) | TogetherStep::Reviewing => {
                let agree = TogetherRequest::Agree {
                    head: self.head_of(&place),
                };
                self.ask_of_the_merge(repository, "They were not merged", agree, window, cx);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Point, Review, TogetherMember, Verdict};

    use super::*;

    fn merge(step: TogetherStep, names: &[&str], repairs: u64) -> Together {
        let member = |name: &&str| TogetherMember {
            name: (*name).to_owned(),
            branch: (*name).to_owned(),
            ..TogetherMember::default()
        };
        Together {
            step,
            base: "main".to_owned(),
            members: names.iter().map(member).collect(),
            repairs,
            ..Together::default()
        }
    }

    #[test]
    fn few_are_named_and_many_are_counted() {
        assert_eq!(names_in_words(&["a", "b", "c"]), "a, b, c");
        assert_eq!(names_in_words(&["a", "b", "c", "d"]), "4 worktrees");
    }

    #[test]
    fn what_conflicts_is_said_with_whom() {
        let conflict = |with: &[&str]| Conflict {
            with: with.iter().map(|name| (*name).to_owned()).collect(),
            files: Vec::new(),
        };
        let said = |with: &[&str]| conflict_in_words(&conflict(with), "trunk", str::to_uppercase);
        assert_eq!(said(&[]), "conflicts with trunk");
        assert_eq!(said(&["a"]), "conflicts with A");
        assert_eq!(said(&["a", "b", "c"]), "conflicts with A, B and C");
        let files = ["src/look.rs", "tests/a.rs", "b"].map(str::to_owned);
        assert_eq!(files_in_words(&files[..1]), "look.rs");
        assert_eq!(files_in_words(&files), "look.rs and 2 more");
    }

    #[test]
    fn a_merge_is_told_at_each_step_and_news_only_when_it_waits() {
        let told = |step, repairs| {
            let merge = merge(step, &["a", "b"], repairs);
            let (title, more) = told_of(&merge, false);
            (title, more, news("app", &merge).is_some())
        };
        let is = |title: &str, more: &str, news| (title.to_owned(), more.to_owned(), news);
        let why = || "exit code 1".to_owned();
        assert_eq!(
            told(TogetherStep::Testing, 0),
            is(
                "2 worktrees are being merged",
                "main has not moved yet",
                false
            )
        );
        assert_eq!(
            told(TogetherStep::Failed(why()), 0),
            is("The tests failed", "main has not moved · exit code 1", true)
        );
        assert_eq!(
            told(TogetherStep::Passed(String::new()), 1),
            is(
                "Fixed: the tests pass",
                "1 commit to review · main has not moved",
                true
            )
        );
        assert_eq!(
            told(TogetherStep::Passed("main moved on".to_owned()), 0),
            is("The tests pass", "main moved on · main has not moved", true)
        );
        assert!(!told(TogetherStep::Merging, 0).2);
        // It is not for the user yet.
        assert!(!told(TogetherStep::Reviewing, 1).2);
        assert!(told(TogetherStep::Stopped(why()), 0).2);
    }

    #[test]
    fn a_merge_says_which_would_have_gone_without_the_user() {
        assert_eq!(would_have_gone(&[]), None);
        let names = ["docs-fix".to_owned(), "more-tests".to_owned()];
        assert_eq!(
            would_have_gone(&names).as_deref(),
            Some("Dry run: docs-fix, more-tests would have gone without you")
        );
    }

    #[test]
    fn a_repair_that_its_reviewer_cleared_is_not_for_the_user_to_read() {
        let review = |outcome, step| Review {
            step,
            verdict: Some(Verdict {
                outcome,
                points: vec![Point {
                    blocking: outcome == Outcome::Blocking,
                    ..Point::default()
                }],
                ..Verdict::default()
            }),
            ..Review::default()
        };
        let mut fixed = merge(TogetherStep::Passed(String::new()), &["a", "b"], 1);
        assert!(!is_repair_cleared(&fixed));
        fixed.review = Some(review(Outcome::Clear, ReviewStep::Over));
        assert!(is_repair_cleared(&fixed));
        assert_eq!(
            told_of(&fixed, true).1,
            "1 commit reviewed · nothing blocks · main has not moved"
        );
        for (outcome, step) in [
            (Outcome::Blocking, ReviewStep::Over),
            (Outcome::Unable, ReviewStep::Over),
            (Outcome::Clear, ReviewStep::Void("it ended".to_owned())),
            (Outcome::Clear, ReviewStep::Running),
        ] {
            fixed.review = Some(review(outcome, step));
            assert!(!is_repair_cleared(&fixed), "{:?}", fixed.review);
        }
    }

    #[test]
    fn the_arrows_go_round_the_boxes() {
        let pick = |name: &str| Pick {
            name: name.to_owned(),
            head: String::new(),
            wanted: true,
            held: false,
        };
        let mut picks = Picks {
            rows: vec![pick("a"), pick("b")],
            ..Picks::default()
        };
        let mut went = Vec::new();
        for down in [true, true, true, true, false] {
            picks.step(down);
            went.push(picks.at);
        }
        assert_eq!(went, [0, 1, 2, 0, 2].map(Some));
    }
}
