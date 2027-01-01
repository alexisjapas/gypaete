//! What should perhaps not leave this computer, as the daemon finds it in
//! what a merge or a push would add: it is shown in the question that is
//! asked, and the user decides. Nothing is refused for it.

use std::collections::HashMap;

use gpui::{AnyElement, App, ClickEvent, Context, Div, SharedString, Window, div, prelude::*};
use gypaete_client::{ClientError, Leak, LeakSettings, Leaks, LookForLeaks, Looked};

use super::look::{Look, small, tick_box};
use super::settings_page::{chooses, setting, settings_group, ticked_by_a_click};
use super::{End, Said, Workspace};
use crate::computers::{Daemons, computer_of};
use crate::drawn::Named as _;
use crate::places::Place;
use crate::status::{About, Notice};
use crate::voices::Voices;
use crate::zoom::px;
use crate::{describe, settings};

/// What is known of the leaks of what the window asks about.
#[derive(Default)]
pub(super) struct Looks {
    /// What was found at a commit of a place. `None` while it is looked for.
    told: HashMap<(Place, String), Option<Leaks>>,
    /// The user agreed while it was looked for: it is merged once nothing is
    /// found.
    pub(super) goes_on: bool,
    /// They agreed, and are asked again for what came of it since.
    pub(super) came_back: bool,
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

/// Whether it could be looked at, all of it. Without a scanner, there is
/// nothing to try.
fn could_look(leaks: &Leaks) -> bool {
    leaks.trouble.is_empty() && leaks.looked != Looked::Unknown
}

/// What is said once where nothing looks for them.
const NO_SCANNER: &str = "Nothing looks for passwords or keys in it: Betterleaks is not \
                          installed. This is only said once.";

/// How many files that were not read are named.
const NAMED: usize = 3;

/// Which files were not read.
fn unread_in_words(leaks: &Leaks) -> String {
    let named = leaks.unread.iter().take(NAMED);
    let more = leaks.unread.len().saturating_sub(NAMED) + leaks.more_unread as usize;
    let mut named: Vec<String> = named.cloned().collect();
    if more > 0 {
        named.push(format!("{more} more"));
    }
    match named.split_last() {
        Some((last, before)) if !before.is_empty() => {
            format!("{} and {last}", before.join(", "))
        }
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// Who looked, by whose rules, and what they did not read or could not: so
/// that nothing found is never taken for more than it is. Nothing where the
/// user turned it off, and without a scanner, which is said once.
fn who_looked(leaks: &Leaks) -> Option<String> {
    if !leaks.trouble.is_empty() {
        let trouble = &leaks.trouble;
        return Some(if leaks.looked == Looked::Unknown {
            format!("It could not be looked at: {trouble}.")
        } else {
            format!("Not all of it was looked at: {trouble}.")
        });
    }
    let who = match leaks.looked {
        Looked::Off | Looked::WithoutScanner => return None,
        Looked::Unknown => {
            return Some(
                "Nothing looked for passwords or keys in it: the daemon is of another build. \
                 Restart it: the sessions keep running."
                    .to_owned(),
            );
        }
        Looked::WithBetterleaks => "Betterleaks",
        Looked::WithScript => "The script of this project (.gypaete/scan)",
    };
    let rules = (!leaks.rules.is_empty())
        .then(|| format!(" by the rules of this project ({})", leaks.rules.join(", ")));
    let left_out = match leaks.left_out {
        0 => "",
        1 => ", which leave 1 thing out",
        left_out => &format!(", which leave {left_out} things out"),
    };
    // Never that nothing was found in what was not read.
    let unread = if leaks.unread.is_empty() {
        String::new()
    } else {
        format!(" did not read {}", unread_in_words(leaks))
    };
    let looked = if count(leaks) == 0 {
        " found nothing"
    } else if leaks.looked == Looked::WithScript || rules.is_some() {
        " looked"
    } else {
        // What it found is there to be seen.
        return (!unread.is_empty()).then(|| format!("{who}{unread}."));
    };
    let rules = rules.unwrap_or_default();
    let and = match (unread.is_empty(), left_out.is_empty()) {
        (true, _) => "",
        (false, true) => " and",
        (false, false) => ", and",
    };
    Some(format!("{who}{looked}{rules}{left_out}{and}{unread}."))
}

/// The same where it is asked about, which says how not to be asked again
/// when it cannot be looked at.
fn who_looked_and(leaks: &Leaks) -> Option<String> {
    let who = who_looked(leaks)?;
    if leaks.trouble.is_empty() || leaks.looked == Looked::Unknown {
        return Some(who);
    }
    Some(format!(
        "{who} \u{201c}Stop looking for leaks\u{201d}, in the menu of the repository, ends this."
    ))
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
    /// Asks what a merge or a push would add. When it cannot be known, that
    /// is told in its place.
    pub(super) fn leaks(&self, place: &Place, push: bool) -> Leaks {
        // The script that looks has the environment of the others, on this
        // computer: that of this window is not for another one.
        let env = match computer_of(&place.repository) {
            None => crate::environment::for_a_session(),
            Some(_) => Vec::new(),
        };
        let leaks = self.look_for_leaks(LookForLeaks {
            repository: place.repository.clone(),
            name: place.worktree.clone(),
            push,
            env,
        });
        leaks.unwrap_or_else(|error| Leaks {
            // A daemon that does not know of it says who looked: nobody.
            trouble: if error.is_unsupported() {
                String::new()
            } else {
                describe(&error)
            },
            ..Leaks::default()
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
            .filter(|(place, _)| self.looks_for_leaks(&place.repository) != Some(false))
            .collect();
        self.looks
            .told
            .extend(asked.iter().map(|asked| (asked.clone(), None)));
        let daemons = self.daemons();
        cx.spawn_in(window, async move |this, cx| {
            for (place, head) in asked {
                let (daemons, of) = (daemons.clone(), place.clone());
                let looking = cx.background_spawn(async move { daemons.leaks(&of, false) });
                let leaks = looking.await;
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
        if !self.looks.told.contains_key(&of) {
            return;
        }
        match leaks.looked {
            Looked::WithBetterleaks | Looked::WithScript => self.looks.is_there = true,
            Looked::WithoutScanner => {
                self.looks.is_there = false;
                self.looks.says_none_is |= says_none_is(&of.0.repository, cx);
            }
            Looked::Off | Looked::Unknown => {}
        }
        if leaks.head.is_empty() || leaks.head == of.1 {
            self.looks.told.insert(of.clone(), Some(leaks));
        } else {
            // The commit moved on: the question is about to be taken back.
            self.looks.told.remove(&of);
        }
        cx.notify();
        if self.looks.goes_on && !self.is_looking() {
            self.looks.goes_on = false;
            if self.count_of_leaks() > 0 || !self.could_look() {
                self.looks.came_back = true;
                return;
            }
            // The question goes, with what it says.
            if self.looks.says_none_is {
                let place = &of.0;
                let notice = Notice {
                    about: About::Merge(place.repository.clone()),
                    title: format!("{} was not looked at", self.place_label(place)),
                    body: NO_SCANNER.to_owned(),
                };
                self.tell(notice, cx);
            }
            self.answer(true, window, cx);
        }
    }

    /// Whether all that the window asks to merge could be looked at, as far
    /// as it is known.
    fn could_look(&self) -> bool {
        let asked = self.asked_about();
        let mut told = asked
            .iter()
            .filter_map(|asked| self.looks.told.get(asked)?.as_ref());
        told.all(could_look)
    }

    /// Whether only a click agrees to what the window asks: it was not there,
    /// or not like this, when a key could be on its way.
    pub(super) fn takes_a_click(&self) -> bool {
        self.leaves_the_keys() || self.looks.came_back
    }

    /// What the user is told of what went without a question, when it was not
    /// looked at, or not all of it.
    pub(super) fn without_a_look(
        &mut self,
        repository: &str,
        leaks: &Leaks,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if leaks.looked == Looked::WithoutScanner && leaks.trouble.is_empty() {
            return says_none_is(repository, cx).then(|| NO_SCANNER.to_owned());
        }
        // Nobody expects a picture or a lock file to be read: it would be
        // told of most pushes.
        let is_whole = could_look(leaks) && leaks.unusual == 0 && leaks.left_out == 0;
        (!is_whole).then(|| who_looked(leaks)).flatten()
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
        } else if self.count_of_leaks() > 0 || (self.looks.came_back && !self.could_look()) {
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
        let who = told
            .iter()
            .filter_map(|(place, leaks)| Some((*place, who_looked_and(leaks)?)));
        let who: Vec<(&Place, String)> = who.collect();
        // The same of all of them is said once.
        let is_the_same =
            who.len() == asked.len() && who.windows(2).all(|two| two[0].1 == two[1].1);
        let mut notes: Vec<String> = if is_the_same {
            who.into_iter().take(1).map(|(_, words)| words).collect()
        } else {
            let who = who.into_iter();
            who.map(|(place, words)| named(place, words)).collect()
        };
        if self.is_looking() && (self.looks.is_there || self.looks.goes_on) {
            notes.push("Looking for what should not leave this computer…".to_owned());
        } else if self.looks.says_none_is {
            notes.push(NO_SCANNER.to_owned());
        }
        if found.is_none() && notes.is_empty() {
            return None;
        }
        Some(self.found_and_noted(found, notes, look))
    }

    fn found_and_noted(&self, found: Option<Div>, notes: Vec<String>, look: Look) -> AnyElement {
        let notes = notes
            .into_iter()
            .map(|words| small(words).text_color(look.colors.dim));
        div()
            .named(&self.drawn, || "leaks".to_owned())
            .relative()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(found)
            .children(notes)
            .into_any_element()
    }

    /// What was found in what is pushed, once it is asked about, and what was
    /// not looked at.
    pub(super) fn leaks_of_a_push(&self, leaks: &Leaks, look: Look) -> AnyElement {
        let found = (count(leaks) > 0).then(|| {
            let found = leaks.found.iter().map(|leak| (None, leak));
            let list = listed(found, leaks.more as usize, look);
            to_look_at(in_words(count(leaks)), list, look)
        });
        self.found_and_noted(found, who_looked_and(leaks).into_iter().collect(), look)
    }

    /// What the question says of who looked, for each.
    #[cfg(test)]
    pub(crate) fn what_was_looked_at(&self) -> Vec<String> {
        let told = self.looks.told.values().flatten();
        told.filter_map(who_looked_and).collect()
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
    /// `None` when its daemon does not know of it.
    pub(crate) fn looks_for_leaks(&self, repository: &str) -> Option<bool> {
        self.worktree(&Place::new(repository, ""))?.leaks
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

/// Whether it is to be said now that nothing looks for them on the computer of
/// a repository: it is, once for each.
fn says_none_is(repository: &str, cx: &mut App) -> bool {
    let computer = computer_of(repository).unwrap_or_default().to_owned();
    if settings::current(cx).knows_no_scanner.contains(&computer) {
        return false;
    }
    settings::change(
        |settings| {
            settings.knows_no_scanner.insert(computer);
        },
        cx,
    );
    true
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

    #[test]
    fn nothing_found_says_who_looked_and_at_what() {
        let looked = |looked, rules: &[&str], unread: &[&str], more_unread, trouble: &str| Leaks {
            looked,
            rules: rules.iter().map(|&file| file.to_owned()).collect(),
            unread: unread.iter().map(|&file| file.to_owned()).collect(),
            more_unread,
            trouble: trouble.to_owned(),
            ..Leaks::default()
        };
        let says = |leaks: &Leaks| who_looked(leaks).unwrap_or_default();
        let with = Looked::WithBetterleaks;
        assert_eq!(
            says(&looked(with, &[], &[], 0, "")),
            "Betterleaks found nothing."
        );
        let rules = [".gitleaks.toml", ".gitleaksignore"];
        assert_eq!(
            says(&looked(with, &rules, &["a.png", "b.lock"], 0, "")),
            "Betterleaks found nothing by the rules of this project (.gitleaks.toml, \
             .gitleaksignore) and did not read a.png and b.lock."
        );
        assert_eq!(
            says(&looked(with, &[], &["a", "b", "c", "d"], 5, "")),
            "Betterleaks found nothing and did not read a, b, c and 6 more."
        );
        let mut leaks = looked(with, &rules[..1], &[], 0, "");
        leaks.left_out = 1;
        assert_eq!(
            says(&leaks),
            "Betterleaks found nothing by the rules of this project (.gitleaks.toml), which \
             leave 1 thing out."
        );
        (leaks.left_out, leaks.unread) = (2, vec!["a.png".to_owned()]);
        assert_eq!(
            says(&leaks),
            "Betterleaks found nothing by the rules of this project (.gitleaks.toml), which \
             leave 2 things out, and did not read a.png."
        );
        assert_eq!(
            says(&looked(Looked::WithScript, &[], &[], 0, "")),
            "The script of this project (.gypaete/scan) found nothing."
        );
        // Never that nothing was found when it could not be looked at.
        for leaks in [
            looked(with, &[], &[], 0, "it took too long"),
            looked(Looked::Unknown, &[], &[], 0, "no answer"),
            looked(Looked::Unknown, &[], &[], 0, ""),
        ] {
            assert!(!could_look(&leaks) && !says(&leaks).contains("found nothing"));
            assert!(!says(&leaks).is_empty());
        }
        // Where it is asked about, it says how to be done with it: not when the
        // computer is what did not answer.
        let ends = |leaks: &Leaks| who_looked_and(leaks).is_some_and(|it| it.contains("Stop look"));
        assert!(ends(&looked(with, &[], &[], 0, "it took too long")));
        assert!(!ends(&looked(with, &[], &["a.png"], 0, "")));
        assert!(!ends(&looked(Looked::Unknown, &[], &[], 0, "no answer")));
        for quiet in [Looked::Off, Looked::WithoutScanner] {
            assert_eq!(who_looked(&looked(quiet, &[], &[], 0, "")), None);
        }

        // What was found speaks for itself, but for what was not read.
        let mut leaks = looked(with, &[], &[], 0, "");
        leaks.more = 1;
        assert_eq!(who_looked(&leaks), None);
        leaks.unread.push("a.png".to_owned());
        assert_eq!(says(&leaks), "Betterleaks did not read a.png.");
        leaks.looked = Looked::WithScript;
        leaks.unread.clear();
        assert_eq!(
            says(&leaks),
            "The script of this project (.gypaete/scan) looked."
        );
    }
}
