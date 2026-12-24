//! Words in two voices on one line: those of the application, in small
//! capitals, and those of the user, of an agent or of git, as they were
//! written. The line of a worktree says its state, then what its agent said:
//! `waiting · Run the tests`.

use std::ops::Range;

use gpui::{
    App, Bounds, Element, ElementId, Font, FontFeatures, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, StyledText, TextRun, TextStyle, Window,
};

use crate::theme::small_capitals;

/// What is said, and which parts of it are words of the application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Voices {
    text: String,
    ours: Vec<Range<usize>>,
}

impl Voices {
    /// Words of the application.
    pub(crate) fn ours(words: impl AsRef<str>) -> Self {
        Self::default().and_ours(words)
    }

    /// Words of the user, of an agent or of git.
    pub(crate) fn theirs(words: impl AsRef<str>) -> Self {
        Self::default().and_theirs(words)
    }

    pub(crate) fn and_ours(mut self, words: impl AsRef<str>) -> Self {
        let start = self.text.len();
        self.text.push_str(words.as_ref());
        self.mark_ours(start..self.text.len());
        self
    }

    /// What is said, then what is said after it, each in its voices.
    pub(crate) fn and(mut self, after: Self) -> Self {
        let start = self.text.len();
        self.text.push_str(&after.text);
        for range in after.ours {
            self.mark_ours(range.start + start..range.end + start);
        }
        self
    }

    fn mark_ours(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        match self.ours.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => self.ours.push(range),
        }
    }

    pub(crate) fn and_theirs(mut self, words: impl AsRef<str>) -> Self {
        self.text.push_str(words.as_ref());
        self
    }

    /// What follows the words of the application after a dot: what someone
    /// else said of it. Nothing is added for nothing.
    pub(crate) fn then_theirs(self, words: impl AsRef<str>) -> Self {
        let words = words.as_ref();
        if words.is_empty() {
            return self;
        }
        self.and_ours(" · ").and_theirs(words)
    }

    /// The runs of the text in a style: the words of the application have
    /// their small capitals, the others none, whatever the style has.
    pub(crate) fn runs(&self, style: &TextStyle) -> Vec<TextRun> {
        self.runs_of(&style.font(), |len, font| TextRun {
            font,
            ..style.to_run(len)
        })
    }

    /// How wide it is on one line, in a font.
    pub(crate) fn width(&self, font: &Font, size: Pixels, window: &Window) -> Pixels {
        let runs = self.runs_of(font, |len, font| TextRun {
            len,
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
        let text = SharedString::from(self.text.clone());
        window
            .text_system()
            .shape_line(text, size, &runs, None)
            .width()
    }

    fn runs_of(&self, font: &Font, run: impl Fn(usize, Font) -> TextRun) -> Vec<TextRun> {
        let ours = Font {
            features: small_capitals(),
            ..font.clone()
        };
        // Even inside what is said in the words of the application.
        let font = &Font {
            features: FontFeatures::default(),
            ..font.clone()
        };
        let mut runs = Vec::new();
        let mut at = 0;
        for range in &self.ours {
            if at < range.start {
                runs.push(run(range.start - at, font.clone()));
            }
            runs.push(run(range.len(), ours.clone()));
            at = range.end;
        }
        if at < self.text.len() || runs.is_empty() {
            runs.push(run(self.text.len() - at, font.clone()));
        }
        runs
    }
}

impl std::ops::Deref for Voices {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Voices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq<&str> for Voices {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl PartialEq<str> for Voices {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

/// Words that come from elsewhere: what the user, an agent or git wrote.
impl From<&str> for Voices {
    fn from(words: &str) -> Self {
        Self::theirs(words)
    }
}

impl From<String> for Voices {
    fn from(words: String) -> Self {
        Self::theirs(words)
    }
}

/// What draws it: text whose runs are known once the style it inherits is.
pub(crate) struct VoicesElement {
    said: Voices,
    text: StyledText,
}

impl IntoElement for Voices {
    type Element = VoicesElement;

    fn into_element(self) -> Self::Element {
        let text = StyledText::new(self.text.clone());
        VoicesElement { said: self, text }
    }
}

impl Element for VoicesElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let runs = self.said.runs(&window.text_style());
        self.text = StyledText::new(self.said.text.clone()).with_runs(runs);
        self.text.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .prepaint(id, inspector_id, bounds, state, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .paint(id, inspector_id, bounds, state, prepaint, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_the_application_are_told_apart() {
        let said = Voices::ours("waiting")
            .then_theirs("Run the tests")
            .and_ours(", and 2 more");
        assert_eq!(said.text, "waiting · Run the tests, and 2 more");
        assert_eq!(said.ours, vec![0..11, 24..36]);
        assert_eq!(Voices::ours("done").then_theirs(""), Voices::ours("done"));
    }
}
