//! The small drawings of the window: the mark of the state of a session,
//! which is told by its shape as much as by its color, the sign of the
//! theme, and the eye.

use std::sync::Arc;

use gpui::{
    Bounds, Hsla, Image, ImageFormat, IntoElement, LineCap, PathBuilder, PathStyle, Pixels, Point,
    StrokeOptions, Window, canvas, point, prelude::*, px,
};

use crate::status::Mark;
use crate::theme::Theme;

/// The side of a mark. The drawings are given in these units.
const SIDE: f32 = 16.;

/// Draws on a square of 16 units, wherever it is.
struct Pen<'a> {
    origin: Point<Pixels>,
    unit: f32,
    window: &'a mut Window,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        self.origin + point(px(x * self.unit), px(y * self.unit))
    }

    fn line(&mut self, width: f32, color: Hsla, draw: impl FnOnce(&Self, &mut PathBuilder)) {
        let style = PathStyle::Stroke(StrokeOptions {
            line_width: width * self.unit,
            line_cap: LineCap::Round,
            ..StrokeOptions::default()
        });
        self.paint(PathBuilder::default().with_style(style), color, draw);
    }

    fn fill(&mut self, color: Hsla, draw: impl FnOnce(&Self, &mut PathBuilder)) {
        self.paint(PathBuilder::fill(), color, draw);
    }

    fn paint(
        &mut self,
        mut path: PathBuilder,
        color: Hsla,
        draw: impl FnOnce(&Self, &mut PathBuilder),
    ) {
        draw(self, &mut path);
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    fn circle(&self, path: &mut PathBuilder, (x, y): (f32, f32), radius: f32) {
        let radii = point(px(radius * self.unit), px(radius * self.unit));
        let (left, right) = (self.at(x - radius, y), self.at(x + radius, y));
        path.move_to(left);
        path.arc_to(radii, px(0.), false, true, right);
        path.arc_to(radii, px(0.), false, true, left);
        path.close();
    }
}

/// A square of `side` in which `draw` draws.
fn drawing(side: Pixels, draw: impl FnOnce(&mut Pen<'_>) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            draw(&mut Pen {
                origin: bounds.origin,
                unit: side.as_f32() / SIDE,
                window,
            });
        },
    )
    .flex_shrink_0()
    .size(side)
}

/// The mark of the state of a session. `pupil` is for the one that has an
/// eye, and `turn` for the one that turns: how far it is, from 0 to 1.
pub(crate) fn mark(mark: Mark, color: Hsla, pupil: Hsla, turn: f32) -> impl IntoElement {
    drawing(px(SIDE), move |pen| match mark {
        // An open eye: it looks at whoever it waits for.
        Mark::Waiting => {
            pen.fill(color, |pen, path| pen.circle(path, (8., 8.), 6.75));
            pen.fill(pupil, |pen, path| pen.circle(path, (8., 8.), 2.5));
        }
        // A ring that is not closed yet, and turns.
        Mark::Working => pen.line(2., color, |pen, path| {
            let radii = point(px(5.5 * pen.unit), px(5.5 * pen.unit));
            // Three quarters of the ring, from the top when it is at rest.
            let end = |turn: f32| {
                let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                pen.at(8. + 5.5 * sin, 8. - 5.5 * cos)
            };
            path.move_to(end(turn));
            path.arc_to(radii, px(0.), true, true, end(turn + 0.75));
        }),
        Mark::Done => pen.line(2.2, color, |pen, path| {
            path.move_to(pen.at(2.75, 8.5));
            path.line_to(pen.at(6.25, 12.));
            path.line_to(pen.at(13.25, 4.25));
        }),
        Mark::Idle => pen.line(1.5, color, |pen, path| pen.circle(path, (8., 8.), 3.5)),
        // A prompt.
        Mark::Program => pen.line(1.5, color, |pen, path| {
            path.move_to(pen.at(2.75, 4.5));
            path.line_to(pen.at(6.75, 8.));
            path.line_to(pen.at(2.75, 11.5));
            path.move_to(pen.at(8.75, 12.));
            path.line_to(pen.at(13.25, 12.));
        }),
        Mark::Ended | Mark::Failed => pen.fill(color, |pen, path| {
            path.move_to(pen.at(5., 5.));
            path.line_to(pen.at(11., 5.));
            path.line_to(pen.at(11., 11.));
            path.line_to(pen.at(5., 11.));
            path.close();
        }),
        // A closed eye.
        Mark::Stopped => pen.line(1.8, color, |pen, path| {
            path.move_to(pen.at(2.25, 6.75));
            path.curve_to(pen.at(13.75, 6.75), pen.at(8., 12.75));
        }),
    })
}

/// The sign of a theme: a sun, or a moon.
pub(crate) fn sign(theme: Theme, color: Hsla) -> impl IntoElement {
    drawing(px(18.), move |pen| match theme {
        Theme::Light => {
            pen.line(1.4, color, |pen, path| pen.circle(path, (8., 8.), 3.));
            pen.line(1.4, color, |pen, path| {
                for ray in 0..8 {
                    let (sin, cos) = (ray as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    path.move_to(pen.at(8. + 5.2 * cos, 8. + 5.2 * sin));
                    path.line_to(pen.at(8. + 6.9 * cos, 8. + 6.9 * sin));
                }
            });
        }
        Theme::Dark => pen.line(1.4, color, |pen, path| {
            let radii = |radius: f32| point(px(radius * pen.unit), px(radius * pen.unit));
            path.move_to(pen.at(9., 2.));
            path.arc_to(radii(6.), px(0.), true, false, pen.at(14., 9.5));
            path.arc_to(radii(5.2), px(0.), true, true, pen.at(9., 2.));
            path.close();
        }),
    })
}

/// The eye of Gypaete, as in the notification area: the same drawings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Eye {
    Awake,
    /// Agents work.
    Working,
    /// Many do.
    Busy,
    /// An agent waits.
    Attention,
    /// There is no daemon, or the session is stopped.
    Asleep,
}

impl Eye {
    /// The eye of a daemon that runs, with this many agents that wait and
    /// that work: the same as the icon of the notification area shows.
    pub(crate) fn open(waiting: usize, working: usize) -> Self {
        match (waiting, working) {
            (0, 0) => Eye::Awake,
            (0, 1..=2) => Eye::Working,
            (0, _) => Eye::Busy,
            _ => Eye::Attention,
        }
    }
}

/// The side of the eye next to the name of the window, and that of the one
/// on a page that shows no terminal.
pub(crate) const SMALL_EYE: Pixels = px(32.);
pub(crate) const LARGE_EYE: Pixels = px(96.);

/// The drawings of the eye, for the sizes the window has them at. An image
/// is known by its content: they are made once.
pub(crate) struct Eyes([(Arc<Image>, Arc<Image>); 5]);

impl Eyes {
    pub(crate) fn new() -> Self {
        // In the order of `find`.
        let drawings = [
            include_str!("../../gypaete-tray/icons/gypaete-eye.svg"),
            include_str!("../../gypaete-tray/icons/gypaete-eye-working.svg"),
            include_str!("../../gypaete-tray/icons/gypaete-eye-busy.svg"),
            include_str!("../../gypaete-tray/icons/gypaete-eye-attention.svg"),
            include_str!("../../gypaete-tray/icons/gypaete-eye-asleep.svg"),
        ];
        Self(drawings.map(|drawing| {
            // GPUI turns a drawing into pixels at the size it says it has:
            // it is made to say the one it is shown at.
            let sized = |side: Pixels| {
                let side = side.as_f32();
                let drawing = drawing.replacen(
                    r#"width="64" height="64""#,
                    &format!(r#"width="{side}" height="{side}""#),
                    1,
                );
                Arc::new(Image::from_bytes(ImageFormat::Svg, drawing.into_bytes()))
            };
            (sized(SMALL_EYE), sized(LARGE_EYE))
        }))
    }

    pub(crate) fn small(&self, eye: Eye) -> Arc<Image> {
        self.find(eye).0.clone()
    }

    pub(crate) fn large(&self, eye: Eye) -> Arc<Image> {
        self.find(eye).1.clone()
    }

    fn find(&self, eye: Eye) -> &(Arc<Image>, Arc<Image>) {
        let [awake, working, busy, attention, asleep] = &self.0;
        match eye {
            Eye::Awake => awake,
            Eye::Working => working,
            Eye::Busy => busy,
            Eye::Attention => attention,
            Eye::Asleep => asleep,
        }
    }
}
