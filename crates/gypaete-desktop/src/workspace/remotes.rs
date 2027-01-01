//! How far a place is from the branch it is pushed to, and what brings the
//! two together (ADR 0035): the daemon runs git. While the window is open it
//! has the remotes asked what they have every few minutes, unless the user
//! turned it off: nothing else tells what others pushed.

use std::time::Duration;

use gpui::{AnyElement, ClickEvent, Context, SharedString, Task, Window, div, prelude::*};
use gypaete_client::{ClientError, Leaks, RemoteBranch, WorktreeInfo};

use super::look::{Look, Tip, button, small, small_said};
use super::{Said, Workspace};
use crate::computers::Daemons;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::status::{About, Notice};
use crate::theme::Words as _;
use crate::voices::Voices;
use crate::zoom::px;
use crate::{describe, settings, status, too_old};

/// How long what a remote said is good for.
const FETCHED_EVERY: Duration = Duration::from_secs(5 * 60);

/// What goes on between the repositories and their remotes.
#[derive(Default)]
pub(super) struct Remotes {
    /// What the user asked for, and that is not done yet.
    asked: Vec<(Place, Exchange)>,
    /// The pushes the user is asked about, one after the other, with what
    /// was found in each.
    to_ask: Vec<(Place, Leaks)>,
    /// What asks the remotes from time to time.
    asking: Option<Task<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exchange {
    Push,
    Pull,
    /// For the whole repository of the place.
    Fetch,
}

/// What came of it.
enum Exchanged {
    Done {
        /// Who looked at what was pushed, if anybody was to.
        leaks: Option<Leaks>,
        /// How many commits the branch has since what was looked at.
        left: u64,
    },
    /// Nothing was pushed: this is to be looked at first.
    Found(Leaks),
}

/// What is done before a push.
enum Before {
    /// It is looked at.
    Look,
    /// Nothing, for the commit the user agreed to push: all of it when it is
    /// not known.
    Agreed(String),
}

impl Exchange {
    /// Returns how many commits come after `commit`, which is all that is
    /// pushed when it has a name.
    fn run(self, daemons: &Daemons, place: &Place, commit: &str) -> Result<u64, ClientError> {
        let (repository, name) = (&place.repository, &place.worktree);
        match self {
            Self::Push if !commit.is_empty() => daemons.push_commit(repository, name, commit),
            Self::Push => daemons.push_branch(repository, name).map(|()| 0),
            Self::Pull => daemons.pull_branch(repository, name).map(|()| 0),
            Self::Fetch => daemons.fetch_remotes(repository).map(|()| 0),
        }
    }

    fn going_on(self) -> &'static str {
        match self {
            Self::Push => "Pushing…",
            Self::Pull => "Pulling…",
            Self::Fetch => "Fetching…",
        }
    }

    fn failed(self, name: &str) -> String {
        match self {
            Self::Push => format!("{name} was not pushed"),
            Self::Pull => format!("{name} was not pulled"),
            Self::Fetch => format!("{name} was not fetched"),
        }
    }
}

/// What the line of a place says of the branch it is pushed to: how many
/// commits are to go each way. Nothing for a branch that is only here, as
/// most are until they are merged.
pub(super) fn on_the_line(worktree: Option<&WorktreeInfo>) -> Option<String> {
    let remote = worktree?.remote.as_ref()?;
    match (remote.ahead, remote.behind) {
        (0, 0) => None,
        (ahead, 0) => Some(format!("↑{ahead}")),
        (0, behind) => Some(format!("↓{behind}")),
        (ahead, behind) => Some(format!("↑{ahead} ↓{behind}")),
    }
}

/// The same in a sentence.
pub(super) fn in_a_sentence(remote: &RemoteBranch) -> String {
    let commits = status::commits_in_words;
    match (remote.ahead, remote.behind) {
        _ if !remote.exists => format!("not on {} yet", remote.remote),
        (0, 0) => "up to date".to_owned(),
        (ahead, 0) => format!("{} to push", commits(ahead)),
        (0, behind) => format!("{} to pull", commits(behind)),
        (ahead, behind) => format!("{} to push, {behind} to take in first", commits(ahead)),
    }
}

/// The same under the changes: the words of the application, and the name
/// of the remote as git has it.
fn in_voices(remote: &RemoteBranch) -> Voices {
    if remote.exists {
        Voices::ours(in_a_sentence(remote))
    } else {
        Voices::ours("not on ")
            .and_theirs(&remote.remote)
            .and_ours(" yet")
    }
}

impl Workspace {
    /// Pushes, pulls or fetches, away from the UI thread. What goes wrong is
    /// said.
    ///
    /// What a push would add is looked at first, and the user is asked when
    /// something in it should perhaps not leave this computer.
    pub(crate) fn exchange(
        &mut self,
        place: Place,
        exchange: Exchange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let looks =
            exchange == Exchange::Push && self.looks_for_leaks(&place.repository) != Some(false);
        let before = if looks {
            Before::Look
        } else {
            Before::Agreed(String::new())
        };
        self.exchange_after(before, place, exchange, window, cx);
    }

    /// Pushes what the user was asked about, and nothing that was committed
    /// since.
    pub(super) fn push_anyway(
        &mut self,
        place: Place,
        leaks: &Leaks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agreed = Before::Agreed(leaks.head.clone());
        self.exchange_after(agreed, place, Exchange::Push, window, cx);
    }

    fn exchange_after(
        &mut self,
        before: Before,
        place: Place,
        exchange: Exchange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        // One thing at a time for a place.
        if self.exchange_of(&place).is_some() {
            return;
        }
        self.remotes.asked.push((place.clone(), exchange));
        cx.notify();
        let of = place.clone();
        let running = cx.background_spawn(async move {
            let (leaks, commit) = match before {
                Before::Agreed(commit) => (None, commit),
                Before::Look => {
                    let leaks = daemons.leaks(&of, true);
                    if !leaks.found.is_empty() || !leaks.trouble.is_empty() {
                        return Ok(Exchanged::Found(leaks));
                    }
                    let commit = leaks.head.clone();
                    (Some(leaks), commit)
                }
            };
            let left = exchange.run(&daemons, &of, &commit)?;
            Ok::<_, ClientError>(Exchanged::Done { leaks, left })
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = running.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.remotes.asked.retain(|(asked, _)| *asked != place);
                cx.notify();
                // The daemon says that its worktrees changed: asked without
                // waiting to be told, all the same.
                let computer = this.computer_of(&place.repository);
                this.list_worktrees_of(computer, window, cx);
                match done {
                    Ok(Exchanged::Done { leaks, left }) => {
                        this.was_pushed(&place, leaks.as_ref(), left, cx);
                    }
                    Ok(Exchanged::Found(leaks)) => {
                        this.is_to_ask(place, leaks);
                        this.ask_about_pushes(cx);
                    }
                    Err(error) => {
                        let why = if error.is_unsupported() {
                            too_old(
                                &error,
                                "The daemon is of an earlier build, which does not talk to \
                                 remotes. Restart it: the sessions keep running.",
                            )
                        } else {
                            describe(&error)
                        };
                        let what = exchange.failed(&this.heading_of(&place));
                        this.say(Said::Refusal { what, why }, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Whether something was asked of the remote of a place, and is not done.
    pub(super) fn is_exchanging_at(&self, place: &Place) -> bool {
        self.exchange_of(place).is_some()
    }

    /// Says of a push what the user would not know otherwise: that it was not
    /// looked at, or not all of it, and what stays here.
    pub(crate) fn was_pushed(
        &mut self,
        place: &Place,
        leaks: Option<&Leaks>,
        left: u64,
        cx: &mut Context<Self>,
    ) {
        let not_looked_at =
            leaks.and_then(|leaks| self.without_a_look(&place.repository, leaks, cx));
        let stays = (left > 0).then(|| {
            let commits = status::commits_in_words(left);
            format!("{commits} made meanwhile, not looked at and left here: push again.")
        });
        let words: Vec<String> = not_looked_at.into_iter().chain(stays).collect();
        if words.is_empty() {
            return;
        }
        let notice = Notice {
            about: About::Push(place.repository.clone()),
            title: format!("{} was pushed", self.heading_of(place)),
            body: words.join(" "),
        };
        self.tell(notice, cx);
    }

    // What is found in a push comes by itself, up to half a minute after the
    // user asked for it: the question waits for its turn, and leaves the keys
    // to what they are used for.

    /// Has the user asked about a push, once nothing else is.
    fn is_to_ask(&mut self, place: Place, leaks: Leaks) {
        self.remotes.to_ask.retain(|(asked, _)| *asked != place);
        if matches!(&self.said, Some(Said::Pushing { place: asked, .. }) if *asked == place) {
            self.said = None;
        }
        self.remotes.to_ask.push((place, leaks));
    }

    /// Asks about the first push that waits for it, when nothing else is
    /// asked or typed over the window. It is still to be answered when
    /// something else takes its place.
    pub(super) fn ask_about_pushes(&mut self, cx: &mut Context<Self>) {
        let is_free = self.said.is_none()
            && self.prompt.is_none()
            && self.naming.is_none()
            && self.renaming.is_none()
            && self.menu.is_none();
        if let Some((place, leaks)) = self.remotes.to_ask.first()
            && is_free
        {
            let (place, leaks) = (place.clone(), leaks.clone());
            self.said = Some(Said::Pushing { place, leaks });
            cx.notify();
        }
    }

    /// The daemon went away, and what was found with it: the user is told what
    /// they are not asked about any more.
    pub(super) fn forget_pushes(&mut self, cx: &mut Context<Self>) {
        for (place, _) in std::mem::take(&mut self.remotes.to_ask) {
            if self.quitting {
                continue;
            }
            let notice = Notice {
                about: About::Push(place.repository.clone()),
                title: format!("{} was not pushed", self.heading_of(&place)),
                body: "The daemon stopped before you answered: push again.".to_owned(),
            };
            self.tell(notice, cx);
        }
    }

    /// What the window asks about a push is being answered.
    pub(super) fn push_is_answered(&mut self) {
        if let Some(Said::Pushing { place, .. }) = &self.said {
            self.remotes.to_ask.retain(|(asked, _)| asked != place);
        }
    }

    /// Whether what the window asks came by itself, and leaves the keys to
    /// what they were used for.
    pub(super) fn leaves_the_keys(&self) -> bool {
        matches!(self.said, Some(Said::Pushing { .. }))
    }

    /// Whether something the user asked of a remote is not done yet.
    #[cfg(test)]
    pub(crate) fn is_exchanging(&self) -> bool {
        !self.remotes.asked.is_empty()
    }

    fn exchange_of(&self, place: &Place) -> Option<Exchange> {
        let mut asked = self.remotes.asked.iter();
        let (_, exchange) = asked.find(|(asked, _)| asked == place)?;
        Some(*exchange)
    }

    /// Has the remotes asked now and then for as long as the window is
    /// connected, if that is what the user wants. The daemon leaves alone
    /// those that were asked for another window.
    pub(crate) fn keep_fetching(&mut self, cx: &mut Context<Self>) {
        self.remotes.asking = None;
        // The remotes of this computer: another one asks its own.
        let Some(client) = self.client.clone() else {
            return;
        };
        if !settings::current(cx).fetches {
            return;
        }
        self.remotes.asking = Some(cx.background_spawn({
            let executor = cx.background_executor().clone();
            async move {
                loop {
                    let client = client.clone();
                    let asking = executor
                        .spawn(async move { client.fetch_remotes("", Some(FETCHED_EVERY)) });
                    // A daemon that cannot, or that is gone: the next
                    // connection starts again.
                    if let Err(error) = asking.await {
                        log::info!("the remotes are not asked: {}", describe(&error));
                        return;
                    }
                    executor.timer(FETCHED_EVERY).await;
                }
            }
        }));
    }

    /// Where the place that is shown is compared with the branch it is
    /// pushed to, under its changes.
    pub(super) fn remote_bar(&self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let worktree = self.worktree(&self.place)?;
        let remote = worktree.remote.as_ref()?;
        let colors = look.colors;
        let going_on = self.exchange_of(&self.place);
        let does = |id: &'static str, words: String, main: bool, exchange: Exchange| {
            let place = self.place.clone();
            button(id, words, main && going_on.is_none(), look)
                .named(&self.drawn, || id.to_owned())
                .relative()
                .py(px(2.))
                .map(|button| match going_on {
                    Some(_) => button.opacity(0.5).cursor_default(),
                    None => {
                        button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.exchange(place.clone(), exchange, window, cx);
                        }))
                    }
                })
        };
        let said = match going_on {
            Some(exchange) => Voices::ours(exchange.going_on()),
            None => in_voices(remote),
        };
        let branches = format!(
            "{} → {}/{}",
            worktree.branch, remote.remote, worktree.branch
        );
        let main = if remote.can_be_pushed() {
            Some(does("push", "Push".to_owned(), true, Exchange::Push))
        } else if remote.can_be_pulled() {
            Some(does("pull", "Pull".to_owned(), true, Exchange::Pull))
        } else {
            None
        };
        let trouble = (!remote.trouble.is_empty()).then(|| {
            div()
                .id("remote-trouble")
                .flex_shrink_0()
                .tooltip(Tip::of(remote.trouble.clone(), look))
                .child(small("no answer").ours().text_color(colors.failed))
        });
        Some(
            div()
                .flex_shrink_0()
                .px(px(18.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .bg(colors.raised)
                .border_t_1()
                .border_color(colors.line)
                .child(
                    small(SharedString::from(branches))
                        .min_w_0()
                        .truncate()
                        .text_color(colors.dim),
                )
                .child(small_said(said).flex_shrink_0())
                .children(trouble)
                .child(div().flex_1())
                .child(does("fetch", "Fetch".to_owned(), false, Exchange::Fetch))
                .children(main)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_told_from_its_remote_in_a_few_words() {
        let told = |exists, ahead, behind| {
            let remote = RemoteBranch {
                remote: "origin".to_owned(),
                exists,
                ahead,
                behind,
                trouble: String::new(),
            };
            let sentence = in_a_sentence(&remote);
            let worktree = WorktreeInfo {
                remote: Some(remote),
                ..WorktreeInfo::default()
            };
            (on_the_line(Some(&worktree)).unwrap_or_default(), sentence)
        };
        let words = |line: &str, sentence: &str| (line.to_owned(), sentence.to_owned());
        assert_eq!(told(false, 0, 0), words("", "not on origin yet"));
        assert_eq!(told(true, 0, 0), words("", "up to date"));
        assert_eq!(told(true, 1, 0), words("↑1", "1 commit to push"));
        assert_eq!(told(true, 0, 3), words("↓3", "3 commits to pull"));
        assert_eq!(
            told(true, 2, 3),
            words("↑2 ↓3", "2 commits to push, 3 to take in first")
        );
        assert_eq!(on_the_line(Some(&WorktreeInfo::default())), None);
        assert_eq!(on_the_line(None), None);
    }
}
