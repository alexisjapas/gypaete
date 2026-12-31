//! What should perhaps not leave this computer, as the daemon finds it in
//! what a merge or a push would add: it is shown in the question that is
//! asked, and the user decides. Nothing is refused for it.

use std::collections::HashMap;

use gpui::{AnyElement, ClickEvent, Context, Div, SharedString, Window, div, prelude::*, px};
use gypaete_client::{ClientError, Leak, LeakSettings, Leaks, LookForLeaks, Looked};

use super::look::{Look, small, tick_box};
use super::settings_page::{chooses, setting, settings_group, ticked_by_a_click};
use super::{End, Said, Workspace};
use crate::computers::Daemons;
use crate::drawn::Named as _;
use crate::places::Place;
use crate::voices::Voices;
use crate::{describe, settings};

/// What is known of the leaks of what the window asks about.
#[derive(Default)]
pub(super) struct Looks {
    /// What was found at a commit of a place. `None` while it is looked for.
    told: HashMap<(Place, String), Option<Leaks>>,
    /// The user agreed while it was looked for: it is merged once nothing is
    /// found.
    pub(super) goes_on: bool,
    /// Whether something looks for them, as it was last told.
    is_there: bool,
    /// Nothing does, and this is the one time where it is said.
    says_none_is: bool,
    /// How they are looked for on this computer, for the settings.
    settings: Option<LeakSettings>,
}

/// How many things were found.
fn count(leaks: &Leaks) -> usize {
    leaks.found.len() + leaks.more as usize
}

/// How many things are to be looked at, in a sentence.
pub(super) fn in_words(count: usize) -> String {
    match count {
        1 => "1 thing should perhaps not leave this computer".to_owned(),
        _ => format!("{count} things should perhaps not leave this computer"),
    }
}

/// Where something was found: the file and the line, or else the commit.
fn place_of(leak: &Leak) -> String {
    let commit: String = leak.commit.chars().take(7).collect();
    let place = match (leak.path.as_str(), leak.line) {
        ("", _) => String::new(),
        (path, 0) => path.to_owned(),
        (path, line) => format!("{path}:{line}"),
    };
    match (place.is_empty(), commit.is_empty()) {
        (false, false) => format!("{place} · {commit}"),
        (true, false) => format!("commit {commit}"),
        (_, true) => place,
    }
}

/// What was found, a line each: its kind, where it is, and dots in the place
/// of what it is, which is never told.
/// With the name of the worktree each is in, where there are several.
pub(super) fn listed<'a>(
    leaks: impl Iterator<Item = (Option<&'a str>, &'a Leak)>,
    more: usize,
    look: Look,
) -> Div {
    let colors = look.colors;
    let line = |(name, leak): (Option<&str>, &Leak)| {
        let place = match name {
            Some(name) => format!("{name} · {}", place_of(leak)),
            None => place_of(leak),
        };
        div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(210.))
                    .truncate()
                    .child(SharedString::from(leak.kind.clone())),
            )
            .child(small("••••••").flex_shrink_0().text_color(colors.dim))
            .child(
                small(place)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(colors.dim),
            )
    };
    div()
        .child(
            div()
                .id("leaks")
                // As many as there are, without the buttons going away.
                .max_h(px(150.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(leaks.map(line).collect::<Vec<_>>()),
        )
        .when(more > 0, |list| {
            list.child(small(format!("and {more} more")).text_color(colors.dim))
        })
}

/// What asks for a look, with the gold of what waits for the user.
fn to_look_at(title: String, list: Div, look: Look) -> Div {
    let colors = look.colors;
    div()
        .px(px(12.))
        .py(px(9.))
        .rounded(px(6.))
        .border_1()
        .border_color(colors.gold)
        .bg(colors.gold.opacity(0.12))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .text_color(colors.gold_text)
                .child(SharedString::from(title)),
        )
        .child(list)
}

impl Daemons {
    /// Asks what a merge or a push would add.
    pub(super) fn leaks(&self, place: &Place, push: bool) -> Result<Leaks, ClientError> {
        self.look_for_leaks(LookForLeaks {
            repository: place.repository.clone(),
            name: place.worktree.clone(),
            push,
        })
    }
}

impl Workspace {
    /// Has the daemon look at what is asked about, one after the other. What
    /// was known is forgotten: the rules can have changed since.
    pub(super) fn look_for_leaks(
        &mut self,
        asked: Vec<(Place, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.looks.told.clear();
        self.looks.goes_on = false;
        self.looks.says_none_is = false;
        let asked: Vec<_> = asked
            .into_iter()
            .filter(|(place, _)| self.looks_for_leaks(&place.repository))
            .collect();
        self.looks
            .told
            .extend(asked.iter().map(|asked| (asked.clone(), None)));
        let daemons = self.daemons();
        cx.spawn_in(window, async move |this, cx| {
            for (place, head) in asked {
                let (daemons, of) = (daemons.clone(), place.clone());
                let looking = cx.background_spawn(async move { daemons.leaks(&of, false) });
                // A daemon that does not know of it looked for nothing.
                let leaks = looking.await.unwrap_or_else(|error| Leaks {
                    trouble: if error.is_unsupported() {
                        String::new()
                    } else {
                        describe(&error)
                    },
                    ..Leaks::default()
                });
                let goes_on = this.update_in(cx, |this, window, cx| {
                    this.leaks_are_told((place, head), leaks, window, cx);
                    this.said.is_some()
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn leaks_are_told(
        &mut self,
        of: (Place, String),
        leaks: Leaks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Something else is asked since.
        let Some(told) = self.looks.told.get_mut(&of) else {
            return;
        };
        match leaks.looked {
            Looked::WithBetterleaks | Looked::WithScript => self.looks.is_there = true,
            Looked::WithoutScanner => {
                self.looks.is_there = false;
                if !settings::current(cx).knows_no_scanner {
                    self.looks.says_none_is = true;
                    settings::change(|settings| settings.knows_no_scanner = true, cx);
                }
            }
            Looked::Off | Looked::Unknown => {}
        }
        // The commit moved on: the question is about to be taken back.
        let is_of_it = leaks.head.is_empty() || leaks.head == of.1;
        *told = Some(if is_of_it { leaks } else { Leaks::default() });
        cx.notify();
        if self.looks.goes_on && !self.is_looking() {
            self.looks.goes_on = false;
            if self.count_of_leaks() == 0 {
                self.answer(true, window, cx);
            }
        }
    }

    /// Whether what the window asks would be merged at once, without the
    /// daemon looking at it again before the main working tree moves.
    fn is_merged_at_once(&self) -> bool {
        match &self.said {
            Some(Said::Ending {
                repository,
                worktree,
                ..
            }) => {
                let place = Place::new(repository, worktree);
                self.end_of(&place) == Some(End::Ready) && self.is_up_to_date(&place)
            }
            Some(Said::Together(picks)) => self.is_one_alone(picks),
            _ => false,
        }
    }

    /// The places the window asks about, at the commits it does.
    fn asked_about(&self) -> Vec<(Place, String)> {
        match &self.said {
            Some(Said::Ending {
                repository,
                worktree,
                head,
                ..
            }) => vec![(Place::new(repository, worktree), head.clone())],
            Some(Said::Together(picks)) => self.heads_that_go(picks),
            _ => Vec::new(),
        }
    }

    /// Some of it is still looked at.
    pub(crate) fn is_looking(&self) -> bool {
        let asked = self.asked_about();
        asked
            .iter()
            .any(|asked| matches!(self.looks.told.get(asked), Some(None)))
    }

    /// How many things were found in what the window asks to merge.
    pub(crate) fn count_of_leaks(&self) -> usize {
        let asked = self.asked_about();
        let told = asked
            .iter()
            .filter_map(|asked| self.looks.told.get(asked)?.as_ref());
        told.map(count).sum()
    }

    /// Whether what the user agrees to goes now. While it is looked at, what
    /// would be merged at once waits for that, unless they agree again.
    pub(super) fn goes_now(&mut self, cx: &mut Context<Self>) -> bool {
        if self.looks.goes_on || !self.is_merged_at_once() || !self.is_looking() {
            return true;
        }
        self.looks.goes_on = true;
        cx.notify();
        false
    }

    /// The commits among these whose leaks were shown to the user: agreeing
    /// was for them too.
    pub(super) fn seen_leaks(&self, repository: &str, heads: &[(String, String)]) -> Vec<String> {
        let was_shown = |(name, head): &&(String, String)| {
            let place = Place::new(repository, name);
            let told = self.looks.told.get(&(place, head.clone()));
            told.and_then(Option::as_ref)
                .is_some_and(|leaks| count(leaks) > 0)
        };
        let shown = heads.iter().filter(was_shown);
        shown.map(|(_, head)| head.clone()).collect()
    }

    /// What the button that agrees says, from what it says otherwise.
    pub(crate) fn agree_in_words(&self, words: &'static str) -> &'static str {
        if self.looks.goes_on {
            "Merge without waiting"
        } else if self.count_of_leaks() > 0 {
            if self.is_merged_at_once() {
                "Merge anyway"
            } else {
                "Check and merge anyway"
            }
        } else {
            words
        }
    }

    /// What was found in what the window asks to merge.
    pub(super) fn leaks_in_the_question(&self, look: Look) -> Option<AnyElement> {
        let asked = self.asked_about();
        let of_several = asked.len() > 1;
        let told: Vec<(&Place, &Leaks)> = asked
            .iter()
            .filter_map(|asked| Some((&asked.0, self.looks.told.get(asked)?.as_ref()?)))
            .collect();
        let named = |place: &Place, words: String| {
            if of_several {
                format!("{}: {words}", self.place_label(place))
            } else {
                words
            }
        };
        let found = told.iter().flat_map(|(place, leaks)| {
            let name = of_several.then_some(place.worktree.as_str());
            leaks.found.iter().map(move |leak| (name, leak))
        });
        let more = told.iter().map(|(_, leaks)| leaks.more as usize).sum();
        let count = self.count_of_leaks();
        let found =
            (count > 0).then(|| to_look_at(in_words(count), listed(found, more, look), look));
        let trouble = told
            .iter()
            .filter(|(_, leaks)| !leaks.trouble.is_empty())
            .map(|(place, leaks)| {
                named(
                    place,
                    format!("Not all of it was looked at: {}", leaks.trouble),
                )
            });
        let mut notes: Vec<String> = trouble.collect();
        if self.is_looking() && (self.looks.is_there || self.looks.goes_on) {
            notes.push("Looking for what should not leave this computer…".to_owned());
        } else if self.looks.says_none_is {
            notes.push(
                "Nothing looks for passwords or keys in it: Betterleaks is not installed. This \
                 is only said once."
                    .to_owned(),
            );
        } else if found.is_none()
            && notes.is_empty()
            && told.iter().any(|(_, leaks)| {
                matches!(leaks.looked, Looked::WithBetterleaks | Looked::WithScript)
            })
        {
            notes.push("Nothing was found that should not leave this computer.".to_owned());
        }
        if found.is_none() && notes.is_empty() {
            return None;
        }
        let notes = notes
            .into_iter()
            .map(|words| small(words).text_color(look.colors.dim));
        Some(
            div()
                .named(&self.drawn, || "leaks".to_owned())
                .relative()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(found)
                .children(notes)
                .into_any_element(),
        )
    }

    /// What was found in what is pushed, once it is asked about.
    pub(super) fn leaks_of_a_push(leaks: &Leaks, look: Look) -> Option<AnyElement> {
        (count(leaks) > 0).then(|| {
            let found = leaks.found.iter().map(|leak| (None, leak));
            let list = listed(found, leaks.more as usize, look);
            to_look_at(in_words(count(leaks)), list, look).into_any_element()
        })
    }

    #[cfg(test)]
    pub(crate) fn says_no_scanner_is_there(&self) -> bool {
        self.looks.says_none_is
    }

    /// Whether they are on this computer, once that was told.
    #[cfg(test)]
    pub(crate) fn leaks_are_looked_for(&self) -> Option<bool> {
        self.looks.settings.as_ref().map(|settings| settings.on)
    }

    // ------------------------------------------------------ The choices

    /// Whether they are looked for in a repository, as its user chose.
    pub(crate) fn looks_for_leaks(&self, repository: &str) -> bool {
        self.worktree(&Place::new(repository, ""))
            .is_none_or(|main| !main.leaks_off)
    }

    /// Has them looked for in a repository, or in none without a name, or no
    /// longer, away from the UI thread; a refusal is said.
    pub(crate) fn set_leaks(
        &mut self,
        repository: String,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let computer = self.computer_of(&repository);
        let setting = cx.background_spawn(async move { daemons.set_leaks(&repository, on) });
        cx.spawn_in(window, async move |this, cx| {
            let set = setting.await;
            let _ = this.update_in(cx, |this, window, cx| match set {
                Ok(()) => {
                    this.list_worktrees_of(computer, window, cx);
                    this.read_leak_settings(cx);
                }
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: "What is looked for before a merge is as it was".to_owned(),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Asks how they are looked for on this computer, for the settings.
    pub(super) fn read_leak_settings(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let reading = cx.background_spawn(async move { client.leak_settings() });
        cx.spawn(async move |this, cx| {
            let read: Result<LeakSettings, ClientError> = reading.await;
            let _ = this.update(cx, |this, cx| {
                // A daemon that does not know of them has no such settings.
                this.looks.settings = read.ok();
                cx.notify();
            });
        })
        .detach();
    }

    /// The settings of what is looked for before a merge or a push.
    pub(super) fn leak_settings(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let known = self.looks.settings.as_ref()?;
        let on = known.on;
        let switch = ticked_by_a_click(
            setting(
                "Look for what should not leave this computer",
                "Passwords, keys, addresses, home directories and words of yours, in what a merge \
                 or a push adds. What is found is shown, and you decide. The menu of a repository \
                 turns it off there.",
                look,
            ),
            look,
        )
        .id("leaks-on")
        .named(&self.drawn, || "leaks-on".to_owned())
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.set_leaks(String::new(), !on, window, cx);
        }))
        .child(chooses().child(tick_box(on, look)))
        .into_any_element();
        let scanner = if known.betterleaks.is_empty() {
            Voices::ours("Not installed: only words of yours are looked for")
        } else {
            Voices::theirs(in_home(&known.betterleaks))
        };
        let words = match known.words {
            0 => "None yet, one on each line of ".to_owned(),
            1 => "1, in ".to_owned(),
            count => format!("{count}, in "),
        };
        let words = Voices::ours(words).and_theirs(in_home(&known.words_file));
        let lines = vec![
            switch,
            setting("Betterleaks", scanner, look).into_any_element(),
            setting("Words of yours", words, look).into_any_element(),
        ];
        Some(settings_group(
            "Before a merge or a push",
            None,
            lines,
            look,
        ))
    }
}

/// A path of this computer, from the home directory when it is in it.
fn in_home(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_something_is_is_said_as_far_as_it_is_known() {
        let leak = |path: &str, line, commit: &str| {
            place_of(&Leak {
                path: path.to_owned(),
                line,
                kind: "key".to_owned(),
                commit: commit.to_owned(),
            })
        };
        assert_eq!(leak("a.rs", 3, "0123456789"), "a.rs:3 · 0123456");
        assert_eq!(leak("a.rs", 0, ""), "a.rs");
        assert_eq!(leak("", 0, "0123456789"), "commit 0123456");
        assert_eq!(leak("", 0, ""), "");
        assert_eq!(
            in_words(1),
            "1 thing should perhaps not leave this computer"
        );
    }
}
