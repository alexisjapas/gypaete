//! The worktrees of a repository that is merged by pull request (ADR 0065):
//! what their line says and offers in the place of "Merge", and what their
//! page is made of. The daemon asks GitHub and does what is asked there.

use gpui::{Context, Window, prelude::*};
use gypaete_client::{PullRequest, SessionInfo};

use super::remotes::Exchange;
use super::review::HeldPull;
use super::{End, Said, Workspace};
use crate::describe;
use crate::places::Place;
use crate::pull_request::{self, Step};
use crate::review;
use crate::status::{self, Mark};
use crate::voices::Voices;

/// Where "Merge" merges on this computer.
const MERGE_TIP: &str = "Asks to merge it into main, as Merge on its line does";

impl Workspace {
    /// Whether the worktrees of a repository are merged by pull request: as
    /// the daemon said with them, and not until it says.
    pub(crate) fn merges_by_pull_request(&self, repository: &str) -> bool {
        self.worktree(&Place::new(repository, ""))
            .is_some_and(|main| main.by_pull_request)
    }

    /// The same for its menu: `None` where it has no remote, and so nothing
    /// to open a pull request on.
    pub(super) fn pull_requests_in_menu(&self, repository: &str) -> Option<bool> {
        let main = self.worktree(&Place::new(repository, ""))?;
        (main.remote.is_some() || main.by_pull_request).then_some(main.by_pull_request)
    }

    /// Has the work of the worktrees of a repository merged by pull request,
    /// or on this computer, away from the UI thread. What is missing for it,
    /// such as `gh`, is said.
    pub(super) fn set_pull_requests(
        &mut self,
        repository: String,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let computer = self.computer_of(&repository);
        let name = repository.clone();
        let setting = cx.background_spawn(async move { daemons.set_pull_requests(&name, on) });
        cx.spawn_in(window, async move |this, cx| {
            let set = setting.await;
            let _ = this.update_in(cx, |this, window, cx| match set {
                Ok(()) => this.list_worktrees_of(computer, window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: if on {
                            format!("{repository} cannot be merged by pull request")
                        } else {
                            format!("{repository} is still merged by pull request")
                        },
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// The pull request of a worktree, in a repository that is merged by
    /// them.
    pub(crate) fn pull_request_of(&self, place: &Place) -> Option<&PullRequest> {
        let known = self.worktree(place).filter(|known| known.by_pull_request)?;
        known.pull_request.as_ref()
    }

    /// What comes in the place of "Merge" on a worktree that is ready, in a
    /// repository that is merged by pull request.
    pub(crate) fn pull_step(&self, place: &Place) -> Option<Step> {
        let known = self.worktree(place).filter(|known| known.by_pull_request)?;
        let pushes = (known.remote.as_ref()).is_some_and(|remote| remote.can_be_pushed());
        Some(pull_request::step(
            known.pull_request.as_ref(),
            &known.head,
            pushes,
        ))
    }

    /// What the button that merges a worktree says, and why.
    pub(super) fn next_step(&self, place: &Place) -> (&'static str, &'static str) {
        match self.pull_step(place) {
            Some(step) => (step.label(), step.tip()),
            None => (super::look::MERGE, MERGE_TIP),
        }
    }

    /// Does what comes before the merge of a worktree that is ready. Returns
    /// whether there was something: it is asked about otherwise.
    pub(super) fn goes_by_pull_request(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.end_of(place) != Some(End::Ready) {
            return false;
        }
        match self.pull_step(place) {
            Some(Step::Open | Step::Follow) => self.show_pull_request(place, window, cx),
            Some(Step::Push) => self.exchange(place.clone(), Exchange::Push, window, cx),
            Some(Step::Merge) | None => return false,
        }
        true
    }

    /// Shows the pull request of a worktree, or what opening one would send,
    /// in the place of its changes.
    pub(crate) fn show_pull_request(
        &mut self,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_review(place, window, cx);
        if let Some(view) = self.review().cloned() {
            view.update(cx, |view, cx| view.want_pull(cx));
        }
    }

    /// What the line of a worktree says of its pull request, unless its
    /// agent works or waits, or it is being reviewed: that comes first.
    pub(super) fn pull_request_in_words(
        &self,
        place: &Place,
        tabs: &[&SessionInfo],
    ) -> Option<Voices> {
        let pull_request = self.pull_request_of(place)?;
        let goes_on = |tab: &&SessionInfo| {
            !review::is_reviewer(tab) && matches!(status::mark(tab), Mark::Working | Mark::Waiting)
        };
        if tabs.iter().any(goes_on) || self.review_at_work(place) {
            return None;
        }
        let known = self.worktree(place)?;
        let readiness = known.readiness.as_ref();
        // It is in the main working tree, which says more.
        if readiness.is_some_and(|readiness| readiness.is_merged()) {
            return None;
        }
        // One that was closed is nothing to follow.
        if self.pull_step(place) == Some(Step::Open) {
            return None;
        }
        let pushes = self.pull_step(place) == Some(Step::Push);
        let said = Voices::ours(pull_request::on_the_line(pull_request, &known.head, pushes));
        Some(match readiness {
            Some(readiness) => said.then_theirs(&readiness.summary),
            None => said,
        })
    }

    /// What the page of the pull request of a place is made of, where there
    /// is one or one can be opened.
    pub(super) fn held_pull(&self, place: &Place) -> Option<HeldPull> {
        let step = self.pull_step(place)?;
        if !place.is_attached() {
            return None;
        }
        let known = self.worktree(place)?;
        let end = self.end_of(place);
        let is_ready = end == Some(End::Ready);
        if end == Some(End::Merged) || (known.pull_request.is_none() && !is_ready) {
            return None;
        }
        let hindrance = if self.is_exchanging_at(place) {
            Some("Something is going on with GitHub already")
        } else if self.has_comments(place) {
            Some("Send or drop the comments on its changes first")
        } else if !is_ready && step != Step::Follow {
            Some("Its agent has not said that it is ready, or is at work")
        } else {
            None
        };
        let note = if step == Step::Follow {
            None
        } else if self.waits_for_an_answer(place).is_some() {
            Some("Its agent has not had your answer".to_owned())
        } else {
            (self.review_at_work(place)).then(|| "A second agent is still reading it".to_owned())
        };
        Some(HeldPull {
            pull_request: known.pull_request.clone(),
            head: known.head.clone(),
            branch: known.branch.clone(),
            step,
            hindrance: hindrance.map(str::to_owned),
            note,
        })
    }
}
