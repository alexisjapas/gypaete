//! Whose way merging a worktree that is ready would be in: nobody's, or that
//! of the worktrees whose agents would have to adapt. The daemon tells it
//! from what they committed; here is how the line of the worktree says it,
//! and the question of its merge. It is told and prevents nothing.

use gypaete_client::{Readiness, SessionInfo};

use super::{End, Workspace};
use crate::places::{self, Place};
use crate::status::{self, Mark};
use crate::voices::Voices;

/// How many names a line has room for: beyond, how many there are.
const NAMED: usize = 2;

impl Workspace {
    /// What the line of a worktree that is ready says, when the daemon told
    /// whose way its merge is in. Its mark and its button already say that
    /// it is ready: the line has no room for both.
    pub(super) fn in_the_way_on_the_line(
        &self,
        place: &Place,
        tabs: &[&SessionInfo],
    ) -> Option<Voices> {
        // An agent that works there says more than what it committed.
        let at_work =
            |tab: &&SessionInfo| matches!(status::mark(tab), Mark::Working | Mark::Waiting);
        if tabs.iter().any(at_work) {
            return None;
        }
        // What its reviewer found comes first (ADR 0058): the question
        // says whose way it is in.
        if self.worktree(place)?.readiness.as_ref()?.review.is_some() {
            return None;
        }
        let names = self.in_the_way_of(place)?;
        let summary = self.worktree(place)?.readiness.as_ref()?.summary.clone();
        Some(
            match names.as_slice() {
                [] => Voices::ours("in nobody's way"),
                names if names.len() > NAMED => {
                    Voices::ours(format!("in the way of {} worktrees", names.len()))
                }
                names => Voices::ours("in the way of ").and_theirs(names.join(", ")),
            }
            .then_theirs(summary),
        )
    }

    /// What the question of its merge says of it, in a sentence that says
    /// that it is what is known so far.
    pub(crate) fn in_the_way_in_the_question(&self, place: &Place) -> Option<String> {
        let names = self.in_the_way_of(place)?;
        Some(match names.as_slice() {
            [] => "Its merge is in nobody's way, from what the others committed so far.".to_owned(),
            [one] => format!("Its merge is in the way of {one}, from what it committed so far."),
            [others @ .., last] => format!(
                "Its merge is in the way of {} and {last}, from what they committed so far.",
                others.join(", ")
            ),
        })
    }

    /// What the question of the merge of one worktree alone says of it
    /// after what it brings, when it is ready.
    pub(crate) fn in_the_way_before_merging(&self, place: &Place, end: End) -> String {
        match self.in_the_way_in_the_question(place) {
            Some(words) if end == End::Ready => format!(" {words}"),
            _ => String::new(),
        }
    }

    /// The names of the worktrees whose way the merge of this one is in, as
    /// the list calls them, when it is ready and the daemon told.
    fn in_the_way_of(&self, place: &Place) -> Option<Vec<String>> {
        let readiness: &Readiness = self.worktree(place)?.readiness.as_ref()?;
        if !readiness.is_ready() {
            return None;
        }
        let names = readiness.in_the_way_of.as_ref()?;
        let label = |name: &String| {
            let other = Place::new(&place.repository, name);
            places::name(&other, self.worktree(&other))
        };
        Some(names.iter().map(label).collect())
    }
}
