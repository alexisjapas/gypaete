//! Words in two voices on one line: those of the application, in small
//! capitals, and those of the user, of an agent or of git, as they were
//! written. The line of a worktree says its state, then what its agent said:
//! `waiting · Run the tests`.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, Font, FontFeatures, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, ShapedLine, SharedString, StyledText,
    TextAlign, TextOverflow, TextRun, TextStyle, Window, size,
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
///
/// When the style truncates, or when a shorter form was given, the line is
/// fitted here and not by GPUI: GPUI measures what it cuts with the widths
/// of the plain letters, and small capitals are wider, so what it cut did
/// not fit, and the box clipped the dots that say it was cut.
pub(crate) struct VoicesElement {
    said: Voices,
    shorter: Option<Shorter>,
    text: StyledText,
}

/// What is said when the whole does not fit, and where to tell that it was
/// not.
pub(crate) struct Shorter {
    said: Voices,
    shortened: Rc<Cell<bool>>,
}

impl VoicesElement {
    /// Says `short` where the whole does not fit, and sets `shortened` each
    /// time it is drawn, so that what hovers it can give the whole.
    pub(crate) fn or_shorter(mut self, short: Voices, shortened: Rc<Cell<bool>>) -> Self {
        self.shorter = Some(Shorter {
            said: short,
            shortened,
        });
        self
    }
}

impl IntoElement for Voices {
    type Element = VoicesElement;

    fn into_element(self) -> Self::Element {
        let text = StyledText::new(self.text.clone());
        VoicesElement {
            said: self,
            shorter: None,
            text,
        }
    }
}

/// A line that is one of several forms, the first that fits being drawn.
pub(crate) struct Fitting {
    forms: Vec<Form>,
    /// What stands for what is cut, when none fits.
    affix: SharedString,
    size: Pixels,
    line_height: Pixels,
    shortened: Option<Rc<Cell<bool>>>,
}

struct Form {
    text: SharedString,
    runs: Vec<TextRun>,
}

impl Fitting {
    pub(crate) fn new(
        said: &Voices,
        shorter: Option<&Shorter>,
        affix: SharedString,
        style: &TextStyle,
        window: &Window,
    ) -> Self {
        let mut forms = vec![Form {
            text: said.text.clone().into(),
            runs: said.runs(style),
        }];
        if let Some(shorter) = shorter {
            forms.push(Form {
                text: shorter.said.text.clone().into(),
                runs: shorter.said.runs(style),
            });
        }
        let rem = window.rem_size();
        Self {
            forms,
            affix,
            size: style.font_size.to_pixels(rem),
            line_height: style.line_height_in_pixels(rem),
            shortened: shorter.map(|it| it.shortened.clone()),
        }
    }

    /// The line to draw in `room`, and whether it is not the first form
    /// whole.
    pub(crate) fn choose(&self, room: Option<Pixels>, window: &Window) -> (ShapedLine, bool) {
        let shape = |form: &Form| {
            window
                .text_system()
                .shape_line(form.text.clone(), self.size, &form.runs, None)
        };
        for (at, form) in self.forms.iter().enumerate() {
            let line = shape(form);
            if room.is_none_or(|room| line.width() <= room) {
                return (line, at > 0);
            }
        }
        let room = room.unwrap_or_default();
        let form = self.forms.last().expect("a form");
        let boundaries: Vec<usize> = form
            .text
            .char_indices()
            .map(|(at, _)| at)
            .chain([form.text.len()])
            .collect();
        // The longest start of the last form that fits with the affix.
        let (mut fits, mut too_long) = (0, boundaries.len() - 1);
        let mut best = None;
        while fits < too_long {
            let middle = (fits + too_long).div_ceil(2);
            let cut = self.cut(form, boundaries[middle]);
            let line = shape(&cut);
            if line.width() <= room {
                fits = middle;
                best = Some(line);
            } else {
                too_long = middle - 1;
            }
        }
        let line = best.unwrap_or_else(|| shape(&self.cut(form, 0)));
        (line, true)
    }

    /// The form, cut after `keep` bytes, with the affix where the rest was.
    /// What is left of a word is not followed by the space before the next.
    fn cut(&self, form: &Form, keep: usize) -> Form {
        let keep = form.text[..keep].trim_end().len();
        let text = SharedString::from(format!("{}{}", &form.text[..keep], self.affix));
        let mut runs: Vec<TextRun> = Vec::new();
        let mut at = 0;
        for run in &form.runs {
            if at >= keep && !runs.is_empty() {
                break;
            }
            let len = run.len.min(keep.saturating_sub(at));
            at += run.len;
            if len > 0 || runs.is_empty() {
                runs.push(TextRun { len, ..run.clone() });
            }
        }
        // It looks like what it follows.
        if let Some(last) = runs.last_mut() {
            last.len += self.affix.len();
        }
        Form { text, runs }
    }
}

impl Element for VoicesElement {
    type RequestLayoutState = Option<Rc<Fitting>>;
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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let runs = self.said.runs(&style);
        let affix = match &style.text_overflow {
            Some(TextOverflow::Truncate(affix)) => Some(affix.clone()),
            _ => None,
        };
        if affix.is_none() && self.shorter.is_none() {
            self.text = StyledText::new(self.said.text.clone()).with_runs(runs);
            let (layout, ()) = self.text.request_layout(id, inspector_id, window, cx);
            return (layout, None);
        }
        let fitting = Rc::new(Fitting::new(
            &self.said,
            self.shorter.as_ref(),
            affix.unwrap_or_else(|| "…".into()),
            &style,
            window,
        ));
        // Like text, it is as wide as what it draws, in the room it has.
        let measured = fitting.clone();
        let layout = window.request_measured_layout(
            gpui::Style::default(),
            move |known, available, window, _| {
                let room = known.width.or(match available.width {
                    AvailableSpace::Definite(room) => Some(room),
                    _ => None,
                });
                let (line, _) = measured.choose(room, window);
                size(line.width().ceil(), measured.line_height)
            },
        );
        (layout, Some(fitting))
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if state.is_none() {
            self.text
                .prepaint(id, inspector_id, bounds, &mut (), window, cx);
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(fitting) = state else {
            self.text
                .paint(id, inspector_id, bounds, &mut (), prepaint, window, cx);
            return;
        };
        let (line, shortened) = fitting.choose(Some(bounds.size.width), window);
        if let Some(flag) = &fitting.shortened {
            flag.set(shortened);
        }
        // A line that cannot be drawn is not drawn.
        let _ = line.paint(
            bounds.origin,
            fitting.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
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
