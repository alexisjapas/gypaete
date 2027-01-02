//! A box to write a few lines in, as in any program: a cursor, a selection,
//! the clipboard, and characters that are composed.
//!
//! [`Text`] is what is written and what is done to it, with nothing of the
//! window in it. [`TextBox`] draws it and hands it what is typed.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Global, GlobalElementId, Hsla,
    InspectorElementId, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, SharedString, Style, TextAlign, TextRun, TextStyle, UTF16Selection,
    UnderlineStyle, WeakEntity, Window, WrappedLine, div, fill, point, prelude::*, relative, size,
};

use crate::dictated::{Heard, Sign};
use crate::theme;
use crate::zoom::{Px, px};

/// What is written, and where typing goes in it. Places in it are in bytes,
/// between two characters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Text {
    text: String,
    /// Where a selection started, and where it was brought to, which is
    /// where the cursor is. The same place when nothing is selected.
    from: usize,
    cursor: usize,
    /// What is being composed, by an input method or a dead key, and is not
    /// decided yet.
    marked: Option<Range<usize>>,
}

/// Where the cursor is taken to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Previous,
    Next,
    PreviousWord,
    NextWord,
    /// The start and the end of the line it is in, as it was written.
    LineStart,
    LineEnd,
    Start,
    End,
}

impl Text {
    fn holding(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            from: text.len(),
            cursor: text.len(),
            marked: None,
        }
    }

    fn selected(&self) -> Range<usize> {
        self.from.min(self.cursor)..self.from.max(self.cursor)
    }

    /// Puts text in the place of a part of it: that which is given, or that
    /// which is being composed, or what is selected.
    fn replace(&mut self, range: Option<Range<usize>>, new: &str) -> Range<usize> {
        let range = range
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selected());
        self.text.replace_range(range.clone(), new);
        self.marked = None;
        self.cursor = range.start + new.len();
        self.from = self.cursor;
        range.start..self.cursor
    }

    /// Text that is typed or pasted: its lines end as ours do, and nothing
    /// in it is hidden.
    fn insert(&mut self, range: Option<Range<usize>>, new: &str) {
        let new: String = new
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
            .collect();
        self.replace(range, &new);
    }

    /// Takes the cursor somewhere, with the selection when it is `held`.
    fn go(&mut self, to: To, held: bool) {
        self.marked = None;
        let selected = self.selected();
        let at = match to {
            // From a selection, to the end of it on that side.
            To::Previous if !held && !selected.is_empty() => selected.start,
            To::Next if !held && !selected.is_empty() => selected.end,
            _ => self.place(to),
        };
        self.put(at, held);
    }

    fn put(&mut self, at: usize, held: bool) {
        self.cursor = at;
        if !held {
            self.from = at;
        }
    }

    fn place(&self, to: To) -> usize {
        let (before, after) = self.text.split_at(self.cursor);
        let is_word = |character: char| character.is_alphanumeric() || character == '_';
        match to {
            To::Previous => before.char_indices().next_back().map_or(0, |(at, _)| at),
            To::Next => {
                let next = after.chars().next().map_or(0, char::len_utf8);
                self.cursor + next
            }
            To::PreviousWord => before
                .trim_end_matches(|character| !is_word(character))
                .trim_end_matches(is_word)
                .len(),
            To::NextWord => {
                let rest = after
                    .trim_start_matches(|character| !is_word(character))
                    .trim_start_matches(is_word);
                self.text.len() - rest.len()
            }
            To::LineStart => before.rfind('\n').map_or(0, |at| at + 1),
            To::LineEnd => after
                .find('\n')
                .map_or(self.text.len(), |at| self.cursor + at),
            To::Start => 0,
            To::End => self.text.len(),
        }
    }

    /// Takes out what is selected, or what is between the cursor and a
    /// place.
    fn take_out(&mut self, to: To) {
        if self.selected().is_empty() {
            self.from = self.place(to);
        }
        self.marked = None;
        self.replace(None, "");
    }

    /// Puts what was said where typing goes, apart from the words that are
    /// around it.
    fn dictate(&mut self, words: &str) {
        let selected = self.selected();
        let apart =
            |character: char| character.is_alphanumeric() || ".,;:!?)»”\"'".contains(character);
        let before = self.text[..selected.start].chars().next_back();
        let after = self.text[selected.end..].chars().next();
        let mut said = String::new();
        if before.is_some_and(apart) {
            said.push(' ');
        }
        said.push_str(words);
        if after.is_some_and(char::is_alphanumeric) {
            said.push(' ');
        }
        self.marked = None;
        self.insert(None, &said);
    }

    /// The word at a place, or what is there instead of one.
    fn word_at(&self, at: usize) -> Range<usize> {
        let is_word = |character: char| character.is_alphanumeric() || character == '_';
        let start = self.text[..at].trim_end_matches(is_word).len();
        let end = self.text.len() - self.text[at..].trim_start_matches(is_word).len();
        start..end
    }

    /// Between places in bytes and the UTF-16 units of the platform. One
    /// that is in the middle of a character is brought to its end.
    fn in_units(&self, range: &Range<usize>) -> Range<usize> {
        let units = |at: usize| self.text[..at].encode_utf16().count();
        units(range.start)..units(range.end)
    }

    fn within_units(&self, range: &Range<usize>) -> Range<usize> {
        let place = |units: usize| {
            let mut seen = 0;
            for (at, character) in self.text.char_indices() {
                if seen >= units {
                    return at;
                }
                seen += character.len_utf16();
            }
            self.text.len()
        };
        let start = place(range.start);
        start..place(range.end).max(start)
    }
}

/// What the box tells whoever opened it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextBoxEvent {
    /// What is written is another text, or takes another height.
    Changed,
    /// Enter: it is written.
    Done,
    /// Escape.
    Cancelled,
}

/// The colors of a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Inks {
    pub(crate) text: Hsla,
    /// What is said in an empty one.
    pub(crate) hint: Hsla,
    pub(crate) cursor: Hsla,
    pub(crate) selection: Hsla,
}

/// The box that was drawn with the keys last.
struct WithTheKeys(WeakEntity<TextBox>);

impl Global for WithTheKeys {}

/// The box that has the keys, if one has.
pub(crate) fn with_the_keys(window: &Window, cx: &App) -> Option<Entity<TextBox>> {
    let text = cx.try_global::<WithTheKeys>()?.0.upgrade()?;
    let has_them = text.read(cx).focus_handle.is_focused(window);
    has_them.then_some(text)
}

pub(crate) struct TextBox {
    text: Text,
    hint: SharedString,
    inks: Inks,
    focus_handle: FocusHandle,
    /// The lines as they were drawn last, and where.
    drawn: Option<DrawnText>,
    /// How far from the left the cursor stays while it goes up and down.
    column: Option<Pixels>,
    /// What is being said, to be written here.
    dictation: Option<Sign>,
    /// What was dictated in what is written.
    heard: Heard,
}

impl EventEmitter<TextBoxEvent> for TextBox {}

impl Focusable for TextBox {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextBox {
    pub(crate) fn new(
        text: &str,
        hint: impl Into<SharedString>,
        inks: Inks,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            text: Text::holding(text),
            hint: hint.into(),
            inks,
            focus_handle: cx.focus_handle(),
            drawn: None,
            column: None,
            dictation: None,
            heard: Heard::default(),
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text.text
    }

    /// Empties it, once what it had was taken.
    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        self.text = Text::holding("");
        self.heard = Heard::default();
        self.changed(cx);
    }

    /// Empties it, and gives what was dictated of what it had.
    pub(crate) fn take_heard(&mut self, cx: &mut Context<Self>) -> Heard {
        let heard = std::mem::take(&mut self.heard);
        self.clear(cx);
        heard
    }

    /// Has it know again what was dictated of what it has.
    pub(crate) fn put_heard(&mut self, heard: Heard) {
        self.heard = heard;
    }

    /// Puts something in the place of what is written.
    pub(crate) fn write(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = Text::holding("");
        self.heard = Heard::default();
        self.text.insert(None, text);
        self.changed(cx);
    }

    /// Puts what was said where typing goes.
    pub(crate) fn dictate(&mut self, words: &str, cx: &mut Context<Self>) {
        self.text.dictate(words);
        self.heard.add(words);
        self.changed(cx);
    }

    pub(crate) fn is_dictated(&self) -> bool {
        self.dictation.is_some()
    }

    /// Shows under what is written that the microphone is open for it, or no
    /// longer does.
    pub(crate) fn show_dictation(&mut self, sign: Option<Sign>, cx: &mut Context<Self>) {
        // It takes another height when it comes and when it goes.
        let resized = self.dictation.is_some() != sign.is_some();
        self.dictation = sign;
        if resized {
            cx.emit(TextBoxEvent::Changed);
        }
        cx.notify();
    }

    /// Changes what is said in an empty one.
    pub(crate) fn hint(&mut self, hint: impl Into<SharedString>) {
        self.hint = hint.into();
    }

    /// Takes the colors of this frame.
    pub(crate) fn fit(&mut self, inks: Inks) {
        self.inks = inks;
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.column = None;
        if self.text.text.is_empty() {
            // What is written next is something else.
            self.heard = Heard::default();
        }
        cx.emit(TextBoxEvent::Changed);
        cx.notify();
    }

    /// Takes the cursor up or down by a row, as they are drawn.
    fn go_by_a_row(&mut self, down: bool, held: bool, cx: &mut Context<Self>) {
        let Some(drawn) = &self.drawn else {
            return;
        };
        let at = drawn.position(self.text.cursor);
        let column = self.column.unwrap_or(at.x);
        let y = at.y + drawn.line_height * if down { 1.5 } else { -0.5 };
        let to = if y < px(0.) {
            0
        } else if y >= drawn.height() {
            self.text.text.len()
        } else {
            drawn.closest(point(column, y))
        };
        self.text.marked = None;
        self.text.put(to, held);
        self.column = Some(column);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        if held.alt || held.platform || held.function {
            return;
        }
        let word = held.control;
        let go = |to| (Some(to), None);
        let take_out = |to| (None, Some(to));
        let (to, out) = match event.keystroke.key.as_str() {
            "enter" if held.shift => {
                self.text.insert(None, "\n");
                self.changed(cx);
                cx.stop_propagation();
                return;
            }
            "enter" => {
                cx.emit(TextBoxEvent::Done);
                cx.stop_propagation();
                return;
            }
            "escape" => {
                cx.emit(TextBoxEvent::Cancelled);
                cx.stop_propagation();
                return;
            }
            "up" | "down" => {
                self.go_by_a_row(event.keystroke.key == "down", held.shift, cx);
                cx.stop_propagation();
                return;
            }
            "left" if word => go(To::PreviousWord),
            "left" => go(To::Previous),
            "right" if word => go(To::NextWord),
            "right" => go(To::Next),
            "home" if word => go(To::Start),
            "home" => go(To::LineStart),
            "end" if word => go(To::End),
            "end" => go(To::LineEnd),
            "backspace" if word => take_out(To::PreviousWord),
            "backspace" => take_out(To::Previous),
            "delete" if word => take_out(To::NextWord),
            "delete" => take_out(To::Next),
            "a" if held.control && !held.shift => {
                self.text.go(To::Start, false);
                go_to_the_end(&mut self.text);
                self.column = None;
                cx.notify();
                cx.stop_propagation();
                return;
            }
            key @ ("c" | "x") if held.control => {
                let selected = self.text.selected();
                if !selected.is_empty() {
                    let text = self.text.text[selected].to_owned();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if key == "x" {
                        self.text.insert(None, "");
                        self.changed(cx);
                    }
                }
                cx.stop_propagation();
                return;
            }
            "v" if held.control => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.text.insert(None, &text);
                    self.changed(cx);
                }
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if let Some(to) = to {
            self.text.go(to, held.shift);
            self.column = None;
            cx.notify();
        }
        if let Some(out) = out {
            self.text.take_out(out);
            self.changed(cx);
        }
        cx.stop_propagation();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        let Some(drawn) = &self.drawn else {
            return;
        };
        let at = drawn.closest(event.position - drawn.origin);
        self.column = None;
        self.text.marked = None;
        if event.click_count > 1 {
            let word = self.text.word_at(at);
            self.text.put(word.start, false);
            self.text.put(word.end, true);
        } else {
            self.text.put(at, event.modifiers.shift);
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(drawn) = &self.drawn {
            let at = drawn.closest(event.position - drawn.origin);
            self.text.put(at, true);
            cx.notify();
        }
    }
}

/// Selects from where the cursor is to the end.
fn go_to_the_end(text: &mut Text) {
    text.go(To::End, true);
}

impl EntityInputHandler for TextBox {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.text.within_units(&range);
        adjusted.replace(self.text.in_units(&range));
        Some(self.text.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.text.in_units(&self.text.selected()),
            reversed: self.text.cursor < self.text.from,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.text.marked.as_ref()?;
        Some(self.text.in_units(marked))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.text.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.text.within_units(&range));
        self.text.insert(range, text);
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.text.within_units(&range));
        let marked = self.text.replace(range, text);
        if let Some(selected) = selected {
            // It is told from the start of what is composed.
            let composed = Text::holding(text).within_units(&selected);
            self.text.from = marked.start + composed.start;
            self.text.cursor = marked.start + composed.end;
        }
        self.text.marked = (!marked.is_empty()).then_some(marked);
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let drawn = self.drawn.as_ref()?;
        let at = drawn.position(self.text.within_units(&range).start);
        Some(Bounds::new(
            drawn.origin + at,
            size(CURSOR_WIDTH.on_screen(), drawn.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let drawn = self.drawn.as_ref()?;
        let at = drawn.closest(position - drawn.origin);
        Some(self.text.in_units(&(at..at)).start)
    }
}

const CURSOR_WIDTH: Px = Px(2.);

/// The lines of a text as they are drawn, each on as many rows as it takes.
struct DrawnText {
    lines: Vec<WrappedLine>,
    line_height: Pixels,
    origin: Point<Pixels>,
}

impl DrawnText {
    fn height(&self) -> Pixels {
        let rows = self.lines.iter().map(rows_of).sum::<usize>().max(1);
        self.line_height * rows as f32
    }

    /// Where a place in the text is, from the top left corner.
    fn position(&self, at: usize) -> Point<Pixels> {
        let mut start = 0;
        let mut top = px(0.);
        for line in &self.lines {
            if at <= start + line.len() {
                let within = line.position_for_index(at - start, self.line_height);
                return within.unwrap_or_default() + point(px(0.), top);
            }
            start += line.len() + 1;
            top += self.line_height * rows_of(line) as f32;
        }
        point(px(0.), top)
    }

    /// The place in the text that is the closest to a point.
    fn closest(&self, position: Point<Pixels>) -> usize {
        let y = position.y.max(px(0.));
        let mut start = 0;
        let mut top = px(0.);
        for (index, line) in self.lines.iter().enumerate() {
            let height = self.line_height * rows_of(line) as f32;
            if y < top + height || index + 1 == self.lines.len() {
                let within = point(
                    position.x.max(px(0.)),
                    (y - top).min(height - self.line_height / 2.),
                );
                let at = line.closest_index_for_position(within, self.line_height);
                return start + at.unwrap_or_else(|closest| closest).min(line.len());
            }
            start += line.len() + 1;
            top += height;
        }
        start
    }

    /// What is behind the text of a range: one part for each row.
    fn behind(&self, range: &Range<usize>, width: Pixels) -> Vec<Bounds<Pixels>> {
        if range.is_empty() {
            return Vec::new();
        }
        let (from, to) = (self.position(range.start), self.position(range.end));
        let mut parts = Vec::new();
        let mut top = from.y;
        while top <= to.y {
            let left = if top == from.y { from.x } else { px(0.) };
            let right = if top == to.y { to.x } else { width };
            // A line that is empty is seen to be selected as well.
            let right = right.max(left + px(3.));
            parts.push(Bounds::from_corners(
                self.origin + point(left, top),
                self.origin + point(right, top + self.line_height),
            ));
            top += self.line_height;
        }
        parts
    }
}

fn rows_of(line: &WrappedLine) -> usize {
    line.wrap_boundaries().len() + 1
}

/// The text of a box, on as many rows as the width it is given makes.
struct Written(Entity<TextBox>);

impl Written {
    /// `style` is that of the box: what the window has while the layout is
    /// measured is not.
    fn shape(
        &self,
        width: Option<Pixels>,
        style: &TextStyle,
        window: &Window,
        cx: &App,
    ) -> Vec<WrappedLine> {
        let shown = self.0.read(cx);
        let is_empty = shown.text.text.is_empty();
        let (text, color) = if is_empty {
            (shown.hint.clone(), shown.inks.hint)
        } else {
            (shown.text.text.clone().into(), shown.inks.text)
        };
        let run = |len: usize, composed: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: composed.then_some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: None,
        };
        let composed = match &shown.text.marked {
            Some(marked) if !is_empty => marked.clone(),
            _ => 0..0,
        };
        let runs = [
            run(composed.start, false),
            run(composed.len(), true),
            run(text.len() - composed.end, false),
        ];
        let font_size = style.font_size.to_pixels(window.rem_size());
        window
            .text_system()
            .shape_text(text, font_size, &runs, width, None)
            .map(|lines| lines.into_vec())
            .unwrap_or_default()
    }
}

impl Element for Written {
    type RequestLayoutState = ();
    type PrepaintState = Option<DrawnText>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let line_height = window.line_height();
        let text_style = window.text_style();
        let shaped = Written(self.0.clone());
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let lines = shaped.shape(width, &text_style, window, cx);
            let rows = lines.iter().map(rows_of).sum::<usize>().max(1);
            size(width.unwrap_or_default(), line_height * rows as f32)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<DrawnText> {
        Some(DrawnText {
            lines: self.shape(Some(bounds.size.width), &window.text_style(), window, cx),
            line_height: window.line_height(),
            origin: bounds.origin,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Option<DrawnText>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(mut drawn) = drawn.take() else {
            return;
        };
        let (focus_handle, inks, text) = {
            let shown = self.0.read(cx);
            (
                shown.focus_handle.clone(),
                shown.inks,
                // What is said in an empty box is not its text.
                (!shown.text.text.is_empty()).then(|| shown.text.clone()),
            )
        };
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.0.clone()),
            cx,
        );
        if let Some(text) = &text {
            for part in drawn.behind(&text.selected(), bounds.size.width) {
                window.paint_quad(fill(part, inks.selection));
            }
        }
        let mut origin = bounds.origin;
        for line in &drawn.lines {
            let painted = line.paint(origin, drawn.line_height, TextAlign::Left, None, window, cx);
            if let Err(error) = painted {
                log::warn!("a line cannot be drawn: {error}");
            }
            origin.y += drawn.line_height * rows_of(line) as f32;
        }
        if focus_handle.is_focused(window) {
            let at = text
                .as_ref()
                .map_or(Point::default(), |text| drawn.position(text.cursor));
            let cursor = Bounds::new(
                drawn.origin + at,
                size(CURSOR_WIDTH.on_screen(), drawn.line_height),
            );
            window.paint_quad(fill(cursor, inks.cursor));
        }
        if text.is_none() {
            // Nor are its places.
            drawn.lines.clear();
        }
        self.0.update(cx, |shown, _| shown.drawn = Some(drawn));
    }
}

impl Render for TextBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_handle.is_focused(window) {
            cx.set_global(WithTheKeys(cx.weak_entity()));
        }
        let colors = theme::current(cx).colors();
        let dictation = self.dictation.as_ref();
        let dictation = dictation.map(|sign| sign.draw(colors).pt(px(6.)));
        div()
            .id("text-box")
            .w_full()
            .cursor_text()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(Written(cx.entity()))
            .children(dictation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text with `|` where the cursor is, and `[` where a selection
    /// started.
    fn text(marked: &str) -> Text {
        let mut text = Text::default();
        for character in marked.chars() {
            match character {
                '|' => text.cursor = text.text.len(),
                '[' => text.from = text.text.len(),
                _ => text.text.push(character),
            }
        }
        if !marked.contains('[') {
            text.from = text.cursor;
        }
        text
    }

    #[test]
    fn what_is_typed_takes_the_place_of_what_is_selected() {
        let mut written = text("one [two| three");
        written.insert(None, "2");
        assert_eq!(written, text("one 2| three"));
        // Backwards too.
        let mut written = text("one |two[ three");
        written.insert(None, "a\r\nb\rc\x1b\u{7}");
        assert_eq!(written, text("one a\nb\nc| three"));
        written.insert(Some(0..3), "");
        assert_eq!(written, text("| a\nb\nc three"));
    }

    #[test]
    fn what_is_said_is_put_apart_from_what_is_around_it() {
        for (before, after) in [
            ("|", "la crate|"),
            ("Look.|", "Look. la crate|"),
            ("Look |", "Look la crate|"),
            ("one\n|", "one\nla crate|"),
            ("(|)", "(la crate|)"),
            ("[one|two", "la crate |two"),
        ] {
            let mut written = text(before);
            written.dictate("la crate");
            assert_eq!(written, text(after), "{before}");
        }
    }

    #[test]
    fn the_cursor_goes_by_characters_words_and_lines() {
        for (before, to, after) in [
            ("é|a", To::Previous, "|éa"),
            ("|éa", To::Next, "é|a"),
            ("|a", To::Previous, "|a"),
            ("a|", To::Next, "a|"),
            ("one two_2, |x", To::PreviousWord, "one |two_2, x"),
            ("one| two_2, x", To::NextWord, "one two_2|, x"),
            ("one\ntw|o\nx", To::LineStart, "one\n|two\nx"),
            ("one\ntw|o\nx", To::LineEnd, "one\ntwo|\nx"),
            ("on|e\nx", To::End, "one\nx|"),
            ("on|e\nx", To::Start, "|one\nx"),
            // From a selection, to the end of it on that side.
            ("o[ne tw|o", To::Previous, "o|ne two"),
            ("o|ne tw[o", To::Next, "one tw|o"),
        ] {
            let mut written = text(before);
            written.go(to, false);
            assert_eq!(written, text(after), "{before} {to:?}");
        }
        let mut written = text("one |two");
        written.go(To::NextWord, true);
        assert_eq!(written, text("one [two|"));
        written.go(To::Start, true);
        assert_eq!(written, text("|one [two"));
    }

    #[test]
    fn what_is_taken_out_is_what_is_selected_or_what_is_beside_the_cursor() {
        for (before, to, after) in [
            ("aé|b", To::Previous, "a|b"),
            ("a|éb", To::Next, "a|b"),
            ("|a", To::Previous, "|a"),
            ("one two|", To::PreviousWord, "one |"),
            ("o[ne tw|o", To::Previous, "o|o"),
        ] {
            let mut written = text(before);
            written.take_out(to);
            assert_eq!(written, text(after), "{before} {to:?}");
        }
    }

    #[test]
    fn places_are_told_to_the_platform_in_its_units() {
        let written = text("a😀é|");
        assert_eq!(written.in_units(&(1..5)), 1..3);
        assert_eq!(written.within_units(&(1..3)), 1..5);
        assert_eq!(written.within_units(&(3..9)), 5..7);
        assert_eq!(written.word_at(5), 5..7);
    }
}
