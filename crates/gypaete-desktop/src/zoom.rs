//! How large the window is drawn: the terminals, what is read beside them,
//! the list, the tabs, the buttons and the dialogs, all by the same zoom.
//!
//! The zoom is one for the application, as the theme is, and is kept with
//! the settings. GPUI has none of its own: it is the sizes given to it that
//! are larger or smaller. So a size of the window is written as it is at
//! 100%, with [`px`] of this module and not the one of GPUI, or as a [`Px`]
//! when it is a constant. `gpui::px` is for what is measured on the screen
//! already, and for the desktop, which knows nothing of the zoom.
//!
//! The lines GPUI draws around things (`border_1`) stay as thin as they are.

use std::cell::Cell;
use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Neg, Sub};

use gpui::{
    AbsoluteLength, App, DefiniteLength, DispatchPhase, Global, Keystroke, Length, ListState,
    Pixels, ScrollEvent, Window,
};

use crate::settings;

thread_local! {
    /// What the sizes are multiplied by, as of the last time a window was
    /// drawn. It is on the thread of the windows, and one for all of them.
    static FACTOR: Cell<f32> = const { Cell::new(1.) };
}

/// A size on the screen of what has this size without zoom.
///
/// A line of a pixel stays one, as the borders of GPUI do, and what is more
/// does not become less: it would not be drawn.
pub(crate) fn px(size: f32) -> Pixels {
    if size.abs() <= 1. {
        return gpui::px(size);
    }
    let zoomed = size * factor();
    gpui::px(if zoomed.abs() < 1. {
        size.signum()
    } else {
        zoomed
    })
}

/// A length on the screen of what has this length without zoom, however small
/// it is. It is for a place, and for the parts of a drawing, which touch each
/// other: with [`px`], a part of one pixel would stay so, and leave a gap.
pub(crate) fn exactly(length: f32) -> Pixels {
    gpui::px(length * factor())
}

/// What a size measured on the screen would be without zoom.
pub(crate) fn without(size: Pixels) -> Pixels {
    size / factor()
}

/// What sizes are multiplied by.
pub(crate) fn factor() -> f32 {
    FACTOR.get()
}

/// A size as it is without zoom, for the constants. It has the zoom as soon
/// as it is given to an element or counted with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Px(pub(crate) f32);

impl Px {
    pub(crate) fn on_screen(self) -> Pixels {
        px(self.0)
    }
}

impl From<Px> for Pixels {
    fn from(size: Px) -> Self {
        size.on_screen()
    }
}

impl From<Px> for AbsoluteLength {
    fn from(size: Px) -> Self {
        size.on_screen().into()
    }
}

impl From<Px> for DefiniteLength {
    fn from(size: Px) -> Self {
        size.on_screen().into()
    }
}

impl From<Px> for Length {
    fn from(size: Px) -> Self {
        size.on_screen().into()
    }
}

impl PartialEq<Px> for Pixels {
    fn eq(&self, other: &Px) -> bool {
        *self == other.on_screen()
    }
}

impl PartialOrd<Px> for Pixels {
    fn partial_cmp(&self, other: &Px) -> Option<Ordering> {
        self.partial_cmp(&other.on_screen())
    }
}

impl<T: Into<Pixels>> Add<T> for Px {
    type Output = Pixels;

    fn add(self, other: T) -> Pixels {
        self.on_screen() + other.into()
    }
}

impl<T: Into<Pixels>> Sub<T> for Px {
    type Output = Pixels;

    fn sub(self, other: T) -> Pixels {
        self.on_screen() - other.into()
    }
}

impl Add<Px> for Pixels {
    type Output = Pixels;

    fn add(self, other: Px) -> Pixels {
        self + other.on_screen()
    }
}

impl Sub<Px> for Pixels {
    type Output = Pixels;

    fn sub(self, other: Px) -> Pixels {
        self - other.on_screen()
    }
}

impl Mul<f32> for Px {
    type Output = Pixels;

    fn mul(self, times: f32) -> Pixels {
        self.on_screen() * times
    }
}

impl Div<f32> for Px {
    type Output = Pixels;

    fn div(self, by: f32) -> Pixels {
        self.on_screen() / by
    }
}

impl Neg for Px {
    type Output = Pixels;

    fn neg(self) -> Pixels {
        -self.on_screen()
    }
}

/// The rem size of a window that is not zoomed, which is GPUI's own.
const REM: f32 = 16.;

/// The sizes a step goes through, in percent: those of the browsers.
const LEVELS: [u16; 13] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
const SMALLEST: u16 = LEVELS[0];
const LARGEST: u16 = LEVELS[LEVELS.len() - 1];

/// How far a touchpad goes for one step, as a wheel does in one notch.
const PIXELS_PER_STEP: Pixels = gpui::px(50.);

/// How large the window is drawn, in percent.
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

    /// The rem size of a window with this zoom, for what GPUI sizes by itself.
    pub(crate) fn rem_size(self) -> Pixels {
        gpui::px(REM * self.factor())
    }

    fn factor(self) -> f32 {
        f32::from(self.0) / 100.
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

/// Zooms every window, and keeps the zoom for the next
/// time.
pub(crate) fn zoom(step: Step, cx: &mut App) {
    let before = settings::current(cx).zoom;
    if before.step(step) != before {
        settings::change(|settings| settings.zoom = settings.zoom.step(step), cx);
        cx.refresh_windows();
    }
}

/// Has the window drawn with the zoom of the settings. To be called before
/// anything of it is.
pub(crate) fn apply(window: &mut Window, cx: &App) {
    let zoom = settings::current(cx).zoom;
    FACTOR.set(zoom.factor());
    window.set_rem_size(zoom.rem_size());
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
pub(crate) struct Measured(Cell<Option<f32>>);

impl Measured {
    pub(crate) fn again_if_zoomed(&self, list: &ListState) {
        let zoom = Some(factor());
        if self.0.replace(zoom) != zoom {
            list.remeasure();
        }
    }
}

/// What `asked` gives with this zoom.
#[cfg(test)]
pub(crate) fn at<T>(percent: u16, asked: impl FnOnce() -> T) -> T {
    FACTOR.set(Zoom::percent(percent).factor());
    let given = asked();
    FACTOR.set(1.);
    given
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
    fn sizes_follow_the_zoom_and_a_line_stays_one() {
        assert_eq!(Zoom::default().rem_size(), gpui::px(REM));
        assert_eq!(px(15.), gpui::px(15.));
        assert_eq!(at(200, || px(15.)), gpui::px(30.));
        assert_eq!(at(50, || (px(1.), px(-1.5), px(0.))), {
            (gpui::px(1.), gpui::px(-1.), gpui::px(0.))
        });
        assert_eq!(at(200, || (px(1.), px(1.5))), (gpui::px(1.), gpui::px(3.)));
        assert_eq!(at(200, || without(px(15.))), gpui::px(15.));
    }

    #[test]
    fn constants_have_the_zoom_once_they_are_used() {
        const SIDE: Px = Px(10.);
        let sums = || (SIDE + SIDE, SIDE - px(4.), px(4.) + SIDE, SIDE * 1.5, -SIDE);
        let doubled = (20., 6., 14., 15., -10.);
        let (a, b, c, d, e) = at(200, sums);
        assert_eq!(
            [a, b, c, d, e].map(|size| size.as_f32() / 2.),
            [doubled.0, doubled.1, doubled.2, doubled.3, doubled.4]
        );
        assert_eq!(at(200, || Pixels::from(SIDE)), gpui::px(20.));
    }

    /// A size that is taken from GPUI does not follow the zoom, and nothing
    /// shows it at 100%.
    #[test]
    fn the_sizes_of_the_window_are_not_those_of_gpui() {
        fn look_in(directory: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(directory).expect("the sources are there") {
                let path = entry.expect("an entry").path();
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if name.starts_with("window_tests") || name == "zoom.rs" {
                    continue;
                }
                if path.is_dir() {
                    look_in(&path, found);
                } else if name.ends_with(".rs") {
                    let source = std::fs::read_to_string(&path).expect("a source is read");
                    let taken = source
                        .split(';')
                        .filter_map(|statement| statement.rsplit_once("use gpui::"))
                        .any(|(_, names)| {
                            names
                                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                                .any(|name| name == "px")
                        });
                    if taken {
                        found.push(path.display().to_string());
                    }
                }
            }
        }
        let mut found = Vec::new();
        let sources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        look_in(&sources, &mut found);
        assert!(
            found.is_empty(),
            "use `crate::zoom::px`, or write `gpui::px` in full where the zoom has no part: {found:?}"
        );
    }
}
