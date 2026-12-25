//! How large what is read is: the terminals, and what is read beside them
//! (the changes, the sheets and the questions). The rest of the window keeps
//! its size.
//!
//! The zoom is one for the application, as the theme is, and is kept with
//! the settings. A window carries it as its rem size, which nothing else in
//! it follows: its other sizes are in pixels. What is read gives its sizes
//! with [`read`], the terminals multiply theirs by [`factor`].

use std::cell::Cell;

use gpui::{
    App, DispatchPhase, Global, Keystroke, ListState, Pixels, Rems, ScrollEvent, Window, px, rems,
};

use crate::settings;

/// The rem size of a window that is not zoomed, which is GPUI's own.
const REM: f32 = 16.;

/// The sizes a step goes through, in percent: those of the browsers.
const LEVELS: [u16; 13] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
const SMALLEST: u16 = LEVELS[0];
const LARGEST: u16 = LEVELS[LEVELS.len() - 1];

/// How far a touchpad goes for one step, as a wheel does in one notch.
const PIXELS_PER_STEP: Pixels = px(50.);

/// How large what is read is, in percent of its own size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Zoom(u16);

impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}

impl Zoom {
    /// The zoom of so many percent, within the smallest and the largest.
    pub(crate) fn percent(percent: u16) -> Self {
        Self(percent.clamp(SMALLEST, LARGEST))
    }

    pub(crate) fn in_percent(self) -> u16 {
        self.0
    }

    /// The next size up, or down, that a step goes to.
    fn step(self, step: Step) -> Self {
        match step {
            Step::Larger => LEVELS.into_iter().find(|level| *level > self.0),
            Step::Smaller => LEVELS.into_iter().rev().find(|level| *level < self.0),
            Step::Back => Some(100),
        }
        .map_or(self, Self)
    }

    /// The rem size of a window with this zoom.
    pub(crate) fn rem_size(self) -> Pixels {
        px(REM * f32::from(self.0) / 100.)
    }
}

/// What a key or the wheel asks of the zoom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Larger,
    Smaller,
    /// The size of before any zoom.
    Back,
}

impl Step {
    /// What Control with this key asks, if it is a key of the zoom: plus,
    /// with Shift or without it as the layouts have it, or equals, which is
    /// on the same key as plus on many; minus; zero; and those of the
    /// numeric pad. Control with Shift and minus is underscore, which some
    /// programs use, and is left to them.
    pub(crate) fn of(keystroke: &Keystroke) -> Option<Self> {
        let held = keystroke.modifiers;
        if !held.control || held.alt || held.platform {
            return None;
        }
        match keystroke.key.as_str() {
            "+" | "=" | "add" => Some(Self::Larger),
            "-" | "subtract" if !held.shift => Some(Self::Smaller),
            "0" if !held.shift => Some(Self::Back),
            _ => None,
        }
    }
}

/// Zooms what is read, in every window, and keeps the zoom for the next
/// time.
pub(crate) fn zoom(step: Step, cx: &mut App) {
    let before = settings::current(cx).zoom;
    if before.step(step) != before {
        settings::change(|settings| settings.zoom = settings.zoom.step(step), cx);
        cx.refresh_windows();
    }
}

/// Gives the window the rem size of the zoom, before it is drawn.
pub(crate) fn apply(window: &mut Window, cx: &App) {
    window.set_rem_size(settings::current(cx).zoom.rem_size());
}

/// A size of what is read, as it is without zoom.
pub(crate) fn read(size: Pixels) -> Rems {
    rems(size / px(REM))
}

/// What sizes of what is read are multiplied by in the window.
pub(crate) fn factor(window: &Window) -> f32 {
    window.rem_size() / px(REM)
}

/// How far the wheel turned with Control held, until it makes a step.
#[derive(Default)]
struct Turned(f32);

impl Global for Turned {}

/// Has the wheel zoom while Control is held, wherever the pointer is: what
/// is under it does not scroll then. To be called while the window is
/// painted.
pub(crate) fn listen_to_the_wheel(window: &mut Window) {
    window.on_mouse_event(|event: &ScrollEvent, phase, _, cx| {
        let held = event.modifiers;
        if phase != DispatchPhase::Capture || !held.control || held.alt || held.platform {
            return;
        }
        cx.stop_propagation();
        // Up is larger, as in the browsers.
        let steps = event.delta.pixel_delta(PIXELS_PER_STEP).y / PIXELS_PER_STEP;
        let turned = cx.default_global::<Turned>();
        turned.0 += steps;
        let whole = turned.0.trunc();
        turned.0 -= whole;
        let step = if whole > 0. {
            Step::Larger
        } else {
            Step::Smaller
        };
        for _ in 0..whole.abs() as u32 {
            zoom(step, cx);
        }
    });
}

/// Measures the rows of a list again once the zoom changed: it keeps their
/// heights, and only measures them again when its width changes.
#[derive(Default)]
pub(crate) struct Measured(Cell<Option<Pixels>>);

impl Measured {
    pub(crate) fn again_if_zoomed(&self, list: &ListState, window: &Window) {
        let rem = Some(window.rem_size());
        if self.0.replace(rem) != rem {
            list.remeasure();
        }
    }

    /// What sizes of what is read were multiplied by when the list was last
    /// drawn, for what moves it by so much.
    pub(crate) fn factor(&self) -> f32 {
        self.0.get().map_or(1., |rem| rem / px(REM))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_through_the_levels_and_stop_at_the_ends() {
        let mut zoom = Zoom::default();
        zoom = zoom.step(Step::Larger);
        assert_eq!(zoom, Zoom(110));
        zoom = zoom.step(Step::Smaller).step(Step::Smaller);
        assert_eq!(zoom, Zoom(90));
        for _ in 0..20 {
            zoom = zoom.step(Step::Larger);
        }
        assert_eq!(zoom, Zoom(LARGEST));
        for _ in 0..20 {
            zoom = zoom.step(Step::Smaller);
        }
        assert_eq!(zoom, Zoom(SMALLEST));
        assert_eq!(zoom.step(Step::Back), Zoom::default());
        // A size kept by hand between two levels goes to the next one.
        assert_eq!(Zoom::percent(120).step(Step::Larger), Zoom(125));
        assert_eq!(Zoom::percent(120).step(Step::Smaller), Zoom(110));
        assert_eq!(Zoom::percent(1000), Zoom(LARGEST));
    }

    #[test]
    fn the_keys_of_the_zoom_leave_underscore_to_programs() {
        let step = |key: &'static str| Step::of(&Keystroke::parse(key).expect("a keystroke"));
        assert_eq!(step("ctrl-+"), Some(Step::Larger));
        assert_eq!(step("ctrl-="), Some(Step::Larger));
        assert_eq!(step("ctrl-add"), Some(Step::Larger));
        assert_eq!(step("ctrl--"), Some(Step::Smaller));
        assert_eq!(step("ctrl-subtract"), Some(Step::Smaller));
        assert_eq!(step("ctrl-0"), Some(Step::Back));
        assert_eq!(step("ctrl-_"), None);
        assert_eq!(step("ctrl-shift--"), None);
        assert_eq!(step("+"), None);
        assert_eq!(step("ctrl-alt-+"), None);
    }

    #[test]
    fn without_zoom_sizes_are_those_of_before() {
        assert_eq!(Zoom::default().rem_size(), px(REM));
        assert_eq!(read(px(15.)).to_pixels(Zoom::default().rem_size()), px(15.));
        assert_eq!(read(px(15.)).to_pixels(Zoom(200).rem_size()), px(30.));
    }
}
