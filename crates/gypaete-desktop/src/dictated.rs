//! What shows that the microphone is open, where what is said will be
//! written (ADR 0069): in the box, or at the bottom of the terminal.

use gpui::{Div, div, prelude::*, relative};

use crate::theme::{Colors, Words as _};
use crate::zoom::{Px, px};

/// How many times how loud the voice was is shown: a little more than a
/// second.
const BARS: usize = 14;
const BAR_HEIGHT: Px = Px(14.);
/// How many times a second it is told.
const A_SECOND: usize = 10;

/// What is known of what is being said.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sign {
    /// The microphone is closed: what it heard is being written.
    pub(crate) writing: bool,
    /// How loud the voice was, the last time at the end.
    loud: [f32; BARS],
    /// How many times it was told.
    told: usize,
    /// Whether anything can move.
    moves: bool,
}

impl Sign {
    pub(crate) fn new(moves: bool) -> Self {
        Self {
            moves,
            ..Self::default()
        }
    }

    pub(crate) fn hear(&mut self, loud: f32) {
        self.loud.rotate_left(1);
        // A voice is far from as loud as a microphone can take.
        self.loud[BARS - 1] = (loud * 2.5).clamp(0., 1.).sqrt();
        self.told += 1;
    }

    /// How long the microphone was open, as one reads it: 0:04.
    fn time(&self) -> String {
        let seconds = self.told / A_SECOND;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }

    pub(crate) fn draw(&self, colors: Colors) -> Div {
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.5))
            .text_color(colors.dim);
        if self.writing {
            return line.child(div().ours().child("Writing what you said…"));
        }
        let bars = self.loud.iter().map(|loud| {
            div()
                .w(px(2.))
                .h(relative(0.14 + 0.86 * loud))
                .rounded_full()
                .bg(colors.failed)
        });
        line.child(
            div()
                .flex_shrink_0()
                .size(px(8.))
                .rounded_full()
                .bg(colors.failed),
        )
        .when(self.moves, |line| {
            line.child(
                div()
                    .flex_shrink_0()
                    .h(BAR_HEIGHT)
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(bars),
            )
        })
        .child(div().flex_shrink_0().child(self.time()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .ours()
                .child("Enter writes it, Escape forgets it"),
        )
    }
}

/// Put at the end of a message that was dictated: an agent takes a word that
/// was heard wrong for what was meant, unless it is told that it can be.
pub(crate) const NOTICE: &str = "(Dictated: some words may have been misheard.)";

/// What was dictated in a box since it was empty, as it was put there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard(Vec<String>);

impl Heard {
    pub(crate) fn add(&mut self, words: &str) {
        self.0.push(words.to_owned());
    }

    /// Whether the user left all of it as it was heard in what they wrote.
    fn is_whole_in(&self, text: &str) -> bool {
        self.0.iter().all(|words| text.contains(words.as_str()))
    }

    /// The message as it is sent: with the notice when it was dictated and
    /// not corrected. A command of the agent is left as it is.
    pub(crate) fn told_in(&self, text: &str) -> String {
        if self.0.is_empty() || !self.is_whole_in(text) || text.starts_with('/') {
            return text.to_owned();
        }
        format!("{text}\n\n{NOTICE}")
    }

    /// What was heard, when the user corrected it.
    pub(crate) fn corrected_in(&self, text: &str) -> Option<String> {
        (!self.is_whole_in(text)).then(|| self.0.join(" "))
    }
}

/// What was said, as it is put where one writes: on one line, since a new
/// line is an Enter for a program that runs in a terminal, and nothing that
/// was dictated is sent by itself.
pub(crate) fn on_one_line(text: &str) -> String {
    let words: Vec<&str> = text
        .split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_says_that_it_was_dictated_unless_it_was_corrected() {
        let mut heard = Heard::default();
        assert_eq!(heard.told_in("typed"), "typed");
        assert_eq!(heard.corrected_in("typed"), None);
        heard.add("crée un or tri");
        heard.add("et lance un agent");
        let whole = "D'abord, crée un or tri et lance un agent dedans";
        assert_eq!(heard.told_in(whole), format!("{whole}\n\n{NOTICE}"));
        assert_eq!(heard.corrected_in(whole), None);
        let corrected = "crée un worktree et lance un agent";
        assert_eq!(heard.told_in(corrected), corrected);
        let all = "crée un or tri et lance un agent";
        assert_eq!(heard.corrected_in(corrected).as_deref(), Some(all));
        let mut command = Heard::default();
        command.add("compact");
        assert_eq!(command.told_in("/compact"), "/compact");
    }

    #[test]
    fn what_was_said_has_no_enter_in_it() {
        let said = " one\ntwo\r\n\x1b[201~three  four\u{85}";
        assert_eq!(on_one_line(said), "one two [201~three four");
        assert_eq!(on_one_line("\n"), "");
    }

    #[test]
    fn the_time_is_that_of_what_was_heard() {
        let mut sign = Sign::default();
        assert_eq!(sign.time(), "0:00");
        for _ in 0..645 {
            sign.hear(2.);
        }
        assert_eq!(sign.time(), "1:04");
        assert!(sign.loud.iter().all(|loud| *loud == 1.));
    }
}
