//! Selecting the text of a terminal with the mouse, and copying it.
//!
//! What is selected belongs to the view: neither the session nor its other
//! clients know of it. [`Selection`] says what it is; here is what the
//! mouse does to it, and how the part of it that is not on the screen is
//! read before it is copied.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    AppContext as _, ClipboardItem, Context, MouseButton, MouseMoveEvent, Pixels, Point, Task,
};
use gypaete_client::RemoteTerminal;
use gypaete_term::{LineText, Modes, Pointed, Selection, Snapshot, Unit};

use super::TerminalView;

/// Time between two steps of the scrolling of a drag past an edge.
const STEP: Duration = Duration::from_millis(33);
/// Steps that are made without the view being drawn before the scrolling
/// ends: about a second.
const UNSEEN_STEPS: u32 = 30;
/// The most lines such a drag scrolls in a second.
const FASTEST: f32 = 1500.;

/// What the mouse selected, and what is being done with it.
#[derive(Default)]
pub(super) struct Selecting {
    selection: Option<Selection>,
    /// The left button went down to select and was not released yet.
    drag: Option<Drag>,
    copying: Option<Copying>,
}

struct Drag {
    /// Where the pointer is, which can be outside of the view.
    at: Point<Pixels>,
    /// Shift and a press for a program that has the mouse, which mean two
    /// things: released there, they extend what is selected; dragged, they
    /// start a selection, since nothing else does for such a program.
    pressed: Option<Pointed>,
    /// Scrolls for as long as the pointer is past an edge.
    scrolling: Option<Task<()>>,
    /// How many times it scrolled since the view was last drawn. One that is
    /// not on the screen any more, because another session was shown with
    /// the button held, hears neither of the pointer nor of its release.
    unseen: u32,
    /// The first line of the screen last shown, and how far back it was.
    shown: Option<(u64, usize)>,
}

/// What is selected goes there once all of it was read.
struct Copying {
    to: Target,
    _reading: Task<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The primary selection, where there is one: a middle click pastes it.
    Primary,
    Clipboard,
    Both,
}

impl Target {
    fn and(self, other: Self) -> Self {
        if self == other { self } else { Self::Both }
    }
}

impl TerminalView {
    /// What is selected of `screen`, which is about to be drawn: columns of
    /// rows, from the top. When the terminal no longer holds the text that
    /// was selected, nothing is selected any more: a highlight that stayed
    /// would be on other text than the one that is copied.
    pub(crate) fn selected_rows(&mut self, screen: &Snapshot) -> Vec<(u16, Range<u16>)> {
        let Some(selection) = &mut self.selecting.selection else {
            return Vec::new();
        };
        if selection.follow(screen).is_err() {
            self.selecting.selection = None;
            return Vec::new();
        }
        if let (Some(drag), Some(layout)) = (&mut self.selecting.drag, self.layout) {
            let shown = screen
                .lines
                .map(|lines| (lines.first, screen.display_offset));
            // The view was scrolled under a pointer that did not move: it is
            // on other text. When it is the program that prints, only one of
            // the two changes, and what is selected stays what it was.
            if let (Some(before), Some(now)) = (drag.shown, shown)
                && before.0 != now.0
                && before.1 != now.1
                && drag.pressed.is_none()
            {
                selection.extend(screen, layout.pointed(drag.at));
            }
            drag.shown = shown;
            drag.unseen = 0;
        }
        selection.rows(screen).collect()
    }

    /// The text that is selected, if some is and all of it is known.
    #[cfg(test)]
    pub(crate) fn selected_text(&self) -> Option<String> {
        let text = self.selecting.selection.as_ref()?.text()?;
        (!text.is_empty()).then_some(text)
    }

    /// Whether something runs for the selection when nothing is asked of it.
    #[cfg(test)]
    pub(crate) fn is_scrolling_to_select(&self) -> bool {
        let drag = self.selecting.drag.as_ref();
        drag.is_some_and(|drag| drag.scrolling.is_some())
    }

    /// What asks the host something, with the numbering of the lines that
    /// the screen last shown has: for a test to know that the host has dealt
    /// with what was sent to it before.
    #[cfg(test)]
    pub(crate) fn host_barrier(&self) -> Option<(gypaete_client::LineReader, u32)> {
        let numbering = self.snapshot.lines?.numbering;
        Some((self.terminal()?.line_reader(), numbering))
    }

    /// The left button went down to select, and was not released yet.
    pub(crate) fn is_selecting(&self) -> bool {
        self.selecting.drag.is_some()
    }

    /// The left button went down: a selection starts there. It is made of
    /// cells, of words at a second click and of lines at a third. With
    /// Shift, what is selected already is extended to there.
    pub(super) fn start_selection(
        &mut self,
        position: Point<Pixels>,
        clicks: usize,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout else {
            return;
        };
        let at = layout.pointed(position);
        let mut drag = Drag {
            at: position,
            pressed: None,
            scrolling: None,
            unseen: 0,
            shown: None,
        };
        self.selecting.copying = None;
        let unit = match clicks {
            0 | 1 => Unit::Cell,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let has_mouse = self
            .terminal()
            .is_some_and(|terminal| terminal.modes().intersects(Modes::MOUSE));
        match &mut self.selecting.selection {
            Some(selection) if shift && unit == Unit::Cell && !selection.is_empty() => {
                if has_mouse {
                    drag.pressed = Some(at);
                } else {
                    selection.extend(&self.snapshot, at);
                }
            }
            selection => *selection = Selection::new(&self.snapshot, at, unit),
        }
        self.selecting.drag = Some(drag);
        cx.notify();
    }

    /// The pointer moved, here or outside of the view, after the button
    /// went down: the selection follows it.
    pub(crate) fn drag_selection(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (Some(layout), Some(drag)) = (self.layout, &mut self.selecting.drag) else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The button was released where the window is not told.
            self.end_selection(cx);
            return;
        }
        drag.at = event.position;
        let to = layout.pointed(event.position);
        if let Some(from) = drag.pressed {
            if (from.col, from.row) == (to.col, to.row) {
                return;
            }
            drag.pressed = None;
            self.selecting.selection = Selection::new(&self.snapshot, from, Unit::Cell);
        }
        // None when the program wrote over it in the meantime.
        if let Some(selection) = &mut self.selecting.selection
            && selection.extend(&self.snapshot, to)
        {
            cx.notify();
        }
        self.scroll_past_the_edge(cx);
    }

    /// The button was released: what is selected becomes the primary
    /// selection, where there is one.
    pub(super) fn end_selection(&mut self, cx: &mut Context<Self>) {
        let drag = self.selecting.drag.take();
        let Some(selection) = &mut self.selecting.selection else {
            return;
        };
        if let Some(at) = drag.and_then(|drag| drag.pressed) {
            selection.extend(&self.snapshot, at);
        }
        if selection.is_empty() {
            // A click that selected nothing: there is no selection.
            self.selecting.selection = None;
        } else if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            self.copy(Target::Primary, cx);
        }
        cx.notify();
    }

    /// Scrolls while the pointer is past the top or the bottom of the grid
    /// and there is something there. Nothing runs otherwise.
    fn scroll_past_the_edge(&mut self, cx: &mut Context<Self>) {
        let scrolls = self.scrolling_speed() != 0.;
        let Some(drag) = &mut self.selecting.drag else {
            return;
        };
        if !scrolls {
            drag.scrolling = None;
        } else if drag.scrolling.is_none() {
            drag.scrolling = Some(cx.spawn(async move |this, cx| {
                let mut due = 0.;
                loop {
                    cx.background_executor().timer(STEP).await;
                    let step = this.update(cx, |this, _| this.scroll_a_step(&mut due));
                    if !matches!(step, Ok(true)) {
                        return;
                    }
                }
            }));
        }
    }

    /// One step of it: scrolls by the whole lines that are `due`. The
    /// selection is extended when the screen that shows them comes. Returns
    /// whether there is more to scroll to.
    fn scroll_a_step(&mut self, due: &mut f32) -> bool {
        let speed = self.scrolling_speed();
        let Some(drag) = &mut self.selecting.drag else {
            return false;
        };
        if speed == 0. || drag.unseen >= UNSEEN_STEPS {
            drag.scrolling = None;
            return false;
        }
        *due += speed * STEP.as_secs_f32();
        let lines = due.trunc();
        *due -= lines;
        if lines != 0. {
            drag.unseen += 1;
            if let Some(terminal) = self.terminal() {
                terminal.scroll(lines as i32);
            }
        }
        true
    }

    /// How fast the drag scrolls, in lines per second: towards the history
    /// when positive, and not at all when zero.
    fn scrolling_speed(&self) -> f32 {
        // A host that does not number its lines: the selection could not
        // follow.
        let (Some(layout), Some(drag), Some(_), Some(lines)) = (
            self.layout,
            &self.selecting.drag,
            &self.selecting.selection,
            self.snapshot.lines,
        ) else {
            return 0.;
        };
        let past = layout.rows_past_an_edge(drag.at);
        if past < 0. && lines.first > lines.oldest {
            speed_at(-past)
        } else if past > 0. && self.snapshot.display_offset > 0 {
            -speed_at(past)
        } else {
            0.
        }
    }

    /// Copies what is selected, once the lines of it that the screen does
    /// not show were read from the host.
    pub(super) fn copy(&mut self, to: Target, cx: &mut Context<Self>) {
        let to = match self.selecting.copying.take() {
            Some(copying) => to.and(copying.to),
            None => to,
        };
        if let Some(selection) = &mut self.selecting.selection {
            selection.doubt(&self.snapshot);
        }
        let Some(mut wanted) = self.copy_or_want(to, cx) else {
            return;
        };
        let Some(reader) = self.terminal().map(RemoteTerminal::line_reader) else {
            return;
        };
        let reading = cx.spawn(async move |this, cx| {
            loop {
                let (numbering, lines) = wanted.clone();
                let reader = reader.clone();
                let read = cx
                    .background_spawn(async move { reader.read(numbering, lines) })
                    .await;
                let next = this.update(cx, |this, cx| match read {
                    Ok(lines) => this.fill_selection(&wanted.1, lines, to, cx),
                    Err(error) => {
                        log::warn!("the text that is selected could not be read: {error}");
                        this.selecting.copying = None;
                        None
                    }
                });
                match next {
                    Ok(Some(next)) => wanted = next,
                    _ => return,
                }
            }
        });
        self.selecting.copying = Some(Copying {
            to,
            _reading: reading,
        });
    }

    /// Takes in lines that were read, and goes on with the copy. When they
    /// are not what was selected, nothing is any more, and nothing is copied.
    fn fill_selection(
        &mut self,
        wanted: &Range<u64>,
        lines: Vec<LineText>,
        to: Target,
        cx: &mut Context<Self>,
    ) -> Option<(u32, Range<u64>)> {
        if let Some(selection) = &mut self.selecting.selection
            && selection.fill(wanted, lines).is_err()
        {
            self.selecting.selection = None;
            cx.notify();
        }
        self.copy_or_want(to, cx)
    }

    /// Copies what is selected if all of it is known, and returns the lines
    /// to read otherwise, with what their numbers belong to.
    fn copy_or_want(&mut self, to: Target, cx: &mut Context<Self>) -> Option<(u32, Range<u64>)> {
        if let Some(selection) = &self.selecting.selection {
            if let Some(wanted) = selection.wants() {
                return Some((selection.numbering(), wanted));
            }
            match selection.text() {
                Some(text) if !text.is_empty() => put(text, to, cx),
                // Only blanks that nobody wrote: there is no selection.
                _ => {
                    self.selecting.selection = None;
                    cx.notify();
                }
            }
        }
        self.selecting.copying = None;
        None
    }
}

fn put(text: String, to: Target, cx: &mut Context<TerminalView>) {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if to != Target::Clipboard {
        cx.write_to_primary(ClipboardItem::new_string(text.clone()));
    }
    if to != Target::Primary {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// Lines per second for a pointer that is `past` an edge, in rows: slow
/// enough next to it to stop on a line, and a long history in a few seconds
/// further away.
fn speed_at(past: f32) -> f32 {
    (10. + 15. * past + 5. * past * past).min(FASTEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_scrolls_faster_further_from_the_edge() {
        assert!((10. ..20.).contains(&speed_at(0.2)));
        assert!((50. ..100.).contains(&speed_at(2.)));
        assert!(speed_at(10.) > 500.);
        assert_eq!(speed_at(1000.), FASTEST);
    }

    #[test]
    fn a_copy_that_is_asked_for_during_another_goes_to_both() {
        assert_eq!(Target::Primary.and(Target::Primary), Target::Primary);
        assert_eq!(Target::Clipboard.and(Target::Primary), Target::Both);
        assert_eq!(Target::Both.and(Target::Clipboard), Target::Both);
    }
}
