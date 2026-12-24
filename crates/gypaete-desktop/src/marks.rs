//! The small drawings of the window: the mark of the state of a session,
//! which is told by its shape as much as by its color, the sign of the
//! theme, the eye, and the name of the window.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use gpui::{
    Bounds, Hsla, Image, ImageFormat, IntoElement, LineCap, PathBuilder, PathStyle, Pixels, Point,
    Rgba, Size, StrokeOptions, Window, canvas, point, prelude::*, px, size,
};

use crate::status::Mark;
use crate::theme::Theme;

/// The side of a mark. The drawings are given in these units.
const SIDE: f32 = 16.;

/// Draws on a square of so many units, wherever it is.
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
    drawing_of(side, SIDE, draw)
}

/// The same, for a drawing given in this many units.
fn drawing_of(
    side: Pixels,
    units: f32,
    draw: impl FnOnce(&mut Pen<'_>) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            draw(&mut Pen {
                origin: bounds.origin,
                unit: side.as_f32() / units,
                window,
            });
        },
    )
    .flex_shrink_0()
    .size(side)
}

/// How wide the edge of the tab of an agent is.
pub(crate) const EDGE: Pixels = px(4.);

/// The edge on the left of the tab of an agent, in its colors from the top to
/// the bottom, for what is `relative` and rounded by `radius` inside of its
/// border. It is drawn as a path: a quad this narrow cannot be as round.
pub(crate) fn edge(colors: [Hsla; 3], radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            // Each over the one below it: the stone is not seen between them.
            for (color, part) in colors.into_iter().rev().zip([1., 2. / 3., 1. / 3.]) {
                let whole = part == 1.;
                let bottom = bounds.top() + bounds.size.height * part;
                let mut path = PathBuilder::fill();
                path.move_to(bounds.top_right());
                path.curve_to(point(bounds.left(), bounds.top() + radius), bounds.origin);
                if whole {
                    path.line_to(point(bounds.left(), bottom - radius));
                    path.curve_to(bounds.bottom_right(), bounds.bottom_left());
                } else {
                    path.line_to(point(bounds.left(), bottom));
                    path.line_to(point(bounds.right(), bottom));
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .left_0()
    .top_0()
    .h_full()
    .w(EDGE)
}

/// Slow, then fast, then slow again: from 0 to 1.
pub(crate) fn ease(part: f32) -> f32 {
    if part < 0.5 {
        4. * part.powi(3)
    } else {
        1. - (2. - 2. * part).powi(3) / 2.
    }
}

/// How far around the eye its lids are, as an angle, and how large its
/// pupil is, at this point of a turn. The lids go half way round, which is
/// where they look the same again, and rest there. The pupil narrows
/// meanwhile, and opens again when they rest.
fn lids_at(turn: f32) -> (f32, f32) {
    const REST: f32 = 0.7;
    let angle = PI * ease((turn / REST).min(1.));
    // From one size to the next, each reached at its point of the turn.
    let sizes = [(0., 1.), (0.4, 0.55), (0.78, 1.15), (1., 1.)];
    let pupil = sizes
        .windows(2)
        .find(|pair| turn <= pair[1].0)
        .map_or(1., |pair| {
            let ((from, small), (to, large)) = (pair[0], pair[1]);
            small + (large - small) * ease((turn - from) / (to - from))
        });
    (angle, pupil)
}

/// The two lids of the eye, which go round its pupil.
fn draw_lids(pen: &mut Pen<'_>, color: Hsla, turn: f32) {
    /// The curves of a lid, outside and inside, and where its ends are.
    const OUTSIDE: f32 = 7.4;
    const INSIDE: f32 = 10.31;
    const ENDS: [f32; 2] = [172., 332.];
    let (angle, pupil) = lids_at(turn);
    let radii = |pen: &Pen<'_>, radius: f32| point(px(radius * pen.unit), px(radius * pen.unit));
    pen.fill(color, |pen, path| {
        for lid in [0., PI] {
            let [from, to] = ENDS.map(|end| {
                let (sin, cos) = (end.to_radians() + angle + lid).sin_cos();
                pen.at(8. + OUTSIDE * cos, 8. + OUTSIDE * sin)
            });
            path.move_to(from);
            path.arc_to(radii(pen, OUTSIDE), px(0.), false, true, to);
            path.arc_to(radii(pen, INSIDE), px(0.), false, false, from);
            path.close();
        }
    });
    pen.fill(color, |pen, path| pen.circle(path, (8., 8.), 2.5 * pupil));
}

/// The mark of what works, as large as `side`: for what takes a while.
pub(crate) fn lids(side: Pixels, color: Hsla, turn: f32) -> impl IntoElement {
    drawing(side, move |pen| draw_lids(pen, color, turn))
}

/// The side of the mark of a session, where there is room for its words.
pub(crate) const MARK: Pixels = px(SIDE);

/// The mark of the state of a session. `pupil` is for the one that waits,
/// and `turn` for the one that moves: how far it is, from 0 to 1.
pub(crate) fn mark(
    side: Pixels,
    mark: Mark,
    color: Hsla,
    pupil: Hsla,
    turn: f32,
) -> impl IntoElement {
    drawing(side, move |pen| match mark {
        // An open eye: it looks at whoever it waits for.
        Mark::Waiting => {
            pen.fill(color, |pen, path| pen.circle(path, (8., 8.), 6.75));
            pen.fill(pupil, |pen, path| pen.circle(path, (8., 8.), 2.5));
        }
        // The lids of the eye, which go round it.
        Mark::Working => draw_lids(pen, color, turn),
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

/// A bin: what is finished can go.
pub(crate) fn bin(color: Hsla) -> impl IntoElement {
    drawing(px(SIDE), move |pen| {
        pen.line(1.4, color, |pen, path| {
            // The lid and its handle.
            path.move_to(pen.at(2.75, 4.5));
            path.line_to(pen.at(13.25, 4.5));
            path.move_to(pen.at(6., 4.25));
            path.line_to(pen.at(6.5, 2.5));
            path.line_to(pen.at(9.5, 2.5));
            path.line_to(pen.at(10., 4.25));
            // What it holds goes in between.
            path.move_to(pen.at(4., 4.75));
            path.line_to(pen.at(4.75, 13.5));
            path.line_to(pen.at(11.25, 13.5));
            path.line_to(pen.at(12., 4.75));
        });
        pen.line(1.1, color, |pen, path| {
            path.move_to(pen.at(6.75, 7.));
            path.line_to(pen.at(7., 11.25));
            path.move_to(pen.at(9.25, 7.));
            path.line_to(pen.at(9., 11.25));
        });
    })
}

/// What a button of the window does to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowSign {
    Minimize,
    Maximize,
    Close,
}

impl WindowSign {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Minimize => "minimize-window",
            Self::Maximize => "maximize-window",
            Self::Close => "close-window",
        }
    }
}

pub(crate) fn window_sign(sign: WindowSign, color: Hsla) -> impl IntoElement {
    drawing(px(SIDE), move |pen| {
        pen.line(1.4, color, |pen, path| match sign {
            WindowSign::Minimize => {
                path.move_to(pen.at(3.5, 11.5));
                path.line_to(pen.at(12.5, 11.5));
            }
            WindowSign::Maximize => {
                path.move_to(pen.at(3.75, 3.75));
                path.line_to(pen.at(12.25, 3.75));
                path.line_to(pen.at(12.25, 12.25));
                path.line_to(pen.at(3.75, 12.25));
                path.close();
            }
            WindowSign::Close => {
                path.move_to(pen.at(4., 4.));
                path.line_to(pen.at(12., 12.));
                path.move_to(pen.at(12., 4.));
                path.line_to(pen.at(4., 12.));
            }
        });
    })
}

/// What a button of the changes does to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelSign {
    /// They get all the room.
    Spread,
    /// They go back beside the terminals.
    Beside,
    Close,
}

impl PanelSign {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Spread => "spread-changes",
            Self::Beside => "changes-beside",
            Self::Close => "close-changes",
        }
    }
}

pub(crate) fn panel_sign(sign: PanelSign, color: Hsla) -> impl IntoElement {
    drawing(px(SIDE), move |pen| {
        pen.line(1.4, color, |pen, path| match sign {
            // Two corners that go away from each other.
            PanelSign::Spread => {
                path.move_to(pen.at(9., 3.5));
                path.line_to(pen.at(12.5, 3.5));
                path.line_to(pen.at(12.5, 7.));
                path.move_to(pen.at(7., 12.5));
                path.line_to(pen.at(3.5, 12.5));
                path.line_to(pen.at(3.5, 9.));
                path.move_to(pen.at(12.5, 3.5));
                path.line_to(pen.at(9., 7.));
                path.move_to(pen.at(3.5, 12.5));
                path.line_to(pen.at(7., 9.));
            }
            // A window in two parts.
            PanelSign::Beside => {
                path.move_to(pen.at(3., 3.75));
                path.line_to(pen.at(13., 3.75));
                path.line_to(pen.at(13., 12.25));
                path.line_to(pen.at(3., 12.25));
                path.close();
                path.move_to(pen.at(8.5, 3.75));
                path.line_to(pen.at(8.5, 12.25));
            }
            PanelSign::Close => {
                path.move_to(pen.at(4., 4.));
                path.line_to(pen.at(12., 12.));
                path.move_to(pen.at(12., 4.));
                path.line_to(pen.at(4., 12.));
            }
        });
    })
}

/// The sign of the settings, where there is no room for the word: three
/// lines, each with what is moved along it.
pub(crate) fn sliders(color: Hsla) -> impl IntoElement {
    drawing(px(18.), move |pen| {
        for (y, at) in [(3.75, 10.5), (8., 5.5), (12.25, 9.)] {
            pen.line(1.3, color, |pen, path| {
                path.move_to(pen.at(2., y));
                path.line_to(pen.at(14., y));
            });
            pen.fill(color, |pen, path| pen.circle(path, (at, y), 2.));
        }
    })
}

/// The sign of a theme: a sun, or a moon.
pub(crate) fn sign(theme: Theme, color: Hsla) -> impl IntoElement {
    drawing(px(18.), move |pen| match theme {
        Theme::Light => {
            pen.line(1.4, color, |pen, path| pen.circle(path, (8., 8.), 3.));
            pen.line(1.4, color, |pen, path| {
                for ray in 0..8 {
                    let (sin, cos) = (ray as f32 * TAU / 8.).sin_cos();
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

/// How the eye is when it is not at rest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Pose {
    /// How hard it looks, from 0 to 1: its globe is larger, and its lids are
    /// thinner.
    pub(crate) keen: f32,
    /// How far its lids are closed, from 0 to 1.
    pub(crate) closed: f32,
}

/// The side of the drawings of the eye, and the middle of it.
const EYE_SIDE: f32 = 64.;
const EYE_MIDDLE: f32 = 32.;

/// The colors of the eye, which are the same in both themes.
const LIDS: u32 = 0xa0_2e_5b;
const GLOBE: u32 = 0xe0_18_2d;
const IRIS: u32 = 0xff_ee_cb;
const PUPIL: u32 = 0x1a_0d_13;

/// The radii of an eye that is open: those of its globe, of its iris and of
/// its pupil, and that of the curve of its lids along the globe.
struct Open {
    globe: f32,
    iris: f32,
    pupil: f32,
    lids: f32,
}

impl Eye {
    /// What the drawing of this eye is made of. `None` for the closed one.
    fn radii(self) -> Option<Open> {
        let (globe, iris, pupil, lids) = match self {
            Eye::Awake => (16., 10.4, 5.4, 40.07),
            Eye::Working => (18.6, 11.6, 5.8, 36.35),
            Eye::Busy => (21.2, 12.8, 6.4, 33.86),
            Eye::Attention => (24., 14., 7., 32.27),
            Eye::Asleep => return None,
        };
        Some(Open {
            globe,
            iris,
            pupil,
            lids,
        })
    }
}

/// One of the two lids, the other being the same turned half way round: a
/// curve along the outside of the eye, from one end to the other, and
/// another one back along its globe.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lid {
    ends: [(f32, f32); 2],
    outside: f32,
    /// What the curve back is pulled to, from its start and from its end.
    pulls: [(f32, f32); 2],
}

impl Lid {
    /// The lid of the closed eye, as it is drawn.
    const CLOSED: Self = Self {
        ends: [(3.67, 37.16), (60.33, 23.04)],
        outside: 29.2,
        pulls: [(46., 42.1), (18., 18.1)],
    };

    /// The lid of an open eye, whose curve along the globe has this radius,
    /// once it is `nearer` to the outside than it is drawn.
    fn open(radius: f32, nearer: f32) -> Self {
        let ends: [(f32, f32); 2] = [(1.3, 36.31), (59.37, 17.45)];
        let [(x0, y0), (x1, y1)] = ends;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let half = dx.hypot(dy) / 2.;
        // How far the curve goes from the line between its ends, and the
        // radius of the one that goes further.
        let deep = radius - (radius * radius - half * half).sqrt() + nearer;
        let radius = (half * half + deep * deep) / (2. * deep);
        // The same curve, given by what it is pulled to.
        let angle = (half / radius).asin();
        let pull = 4. / 3. * (angle / 2.).tan() * radius;
        let (along, across) = (pull * angle.cos(), pull * angle.sin());
        let (ux, uy) = (dx / (2. * half), dy / (2. * half));
        Self {
            ends,
            outside: 31.,
            pulls: [
                (x1 - along * ux + across * uy, y1 - along * uy - across * ux),
                (x0 + along * ux + across * uy, y0 + along * uy - across * ux),
            ],
        }
    }

    /// This lid, `part` of the way to another.
    fn towards(self, other: Self, part: f32) -> Self {
        let between = |from: f32, to: f32| from + (to - from) * part;
        let points = |from: [(f32, f32); 2], to: [(f32, f32); 2]| {
            [0, 1].map(|at| {
                let ((x0, y0), (x1, y1)) = (from[at], to[at]);
                (between(x0, x1), between(y0, y1))
            })
        };
        Self {
            ends: points(self.ends, other.ends),
            outside: between(self.outside, other.outside),
            pulls: points(self.pulls, other.pulls),
        }
    }
}

/// The eye when it is not at rest, as large as its small drawing, which it
/// is the same as when `pose` is that of an eye at rest. `None` for the one
/// that is closed: it does nothing.
pub(crate) fn moving_eye(eye: Eye, pose: Pose) -> Option<impl IntoElement> {
    /// How large the globe is when the eye looks as hard as it can, if it
    /// went all the way, and how much of the way it goes.
    const LARGEST: f32 = 28.;
    const HARD: f32 = 0.5;
    let Open {
        globe,
        iris,
        pupil,
        lids,
    } = eye.radii()?;
    let larger = (LARGEST - globe) * HARD * pose.keen;
    let lid = Lid::open(lids, larger).towards(Lid::CLOSED, pose.closed);
    // Behind the lids while they close, and faded away once they have:
    // there is a line between them.
    let seen = 1. - ease(((pose.closed - 0.5) / 0.5).clamp(0., 1.));
    // The pupil narrows, as that of what has seen something.
    let globes = [
        (GLOBE, globe + larger),
        (IRIS, iris + larger * 0.25),
        (PUPIL, pupil * (1. - 0.2 * pose.keen)),
    ];
    Some(drawing_of(SMALL_EYE, EYE_SIDE, move |pen| {
        for (color, radius) in globes {
            pen.fill(gpui::rgb(color).opacity(seen).into(), |pen, path| {
                pen.circle(path, (EYE_MIDDLE, EYE_MIDDLE), radius);
            });
        }
        pen.fill(gpui::rgb(LIDS).into(), |pen, path| {
            for turned in [false, true] {
                let at = |(x, y): (f32, f32)| {
                    if turned {
                        pen.at(EYE_SIDE - x, EYE_SIDE - y)
                    } else {
                        pen.at(x, y)
                    }
                };
                let radius = px(lid.outside * pen.unit);
                let [from, to] = lid.ends;
                path.move_to(at(from));
                path.arc_to(point(radius, radius), px(0.), false, true, at(to));
                let [start, end] = lid.pulls;
                path.cubic_bezier_to(at(from), at(start), at(end));
                path.close();
            }
        });
    }))
}

/// The side of the eye next to the name of the window, and that of the one
/// on a page that shows no terminal.
pub(crate) const SMALL_EYE: Pixels = px(32.);
pub(crate) const LARGE_EYE: Pixels = px(96.);

/// The name of the window, in the capitals of the font of titles, whose A
/// has no bar. How large the drawing is, and the drawing in the color of
/// each theme.
pub(crate) const WORDMARK: Size<Pixels> = size(px(104.9), px(17.));

pub(crate) struct Wordmark {
    light: Arc<Image>,
    dark: Arc<Image>,
}

impl Wordmark {
    pub(crate) fn new() -> Self {
        let drawn = |theme: Theme| {
            let color = u32::from(Rgba::from(theme.colors().text)) >> 8;
            let drawing =
                include_str!("wordmark.svg").replacen("currentColor", &format!("#{color:06x}"), 1);
            Arc::new(Image::from_bytes(ImageFormat::Svg, drawing.into_bytes()))
        };
        Self {
            light: drawn(Theme::Light),
            dark: drawn(Theme::Dark),
        }
    }

    pub(crate) fn of(&self, theme: Theme) -> Arc<Image> {
        match theme {
            Theme::Light => self.light.clone(),
            Theme::Dark => self.dark.clone(),
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lids_go_half_way_round_and_rest() {
        assert_eq!(lids_at(0.), (0., 1.));
        let (angle, narrow) = lids_at(0.4);
        assert!(angle > 0. && angle < PI, "{angle}");
        assert!(narrow < 0.6, "{narrow}");
        // They rest, and end where they look as they did at the start.
        for turn in [0.7, 0.85, 0.999] {
            assert!((lids_at(turn).0 - PI).abs() < 1e-3, "{turn}");
        }
        assert!((lids_at(0.999).1 - 1.).abs() < 1e-3);
        // Nothing jumps from one step to the next.
        let steps: Vec<_> = (0..=100_u8)
            .map(|step| lids_at(f32::from(step) / 100.))
            .collect();
        for pair in steps.windows(2) {
            assert!(pair[1].0 >= pair[0].0 && pair[1].0 - pair[0].0 < 0.2);
            assert!((pair[1].1 - pair[0].1).abs() < 0.1);
        }
    }

    #[test]
    fn the_eye_that_moves_is_the_one_that_is_drawn() {
        let drawings = [
            (
                Eye::Awake,
                include_str!("../../gypaete-tray/icons/gypaete-eye.svg"),
            ),
            (
                Eye::Working,
                include_str!("../../gypaete-tray/icons/gypaete-eye-working.svg"),
            ),
            (
                Eye::Busy,
                include_str!("../../gypaete-tray/icons/gypaete-eye-busy.svg"),
            ),
            (
                Eye::Attention,
                include_str!("../../gypaete-tray/icons/gypaete-eye-attention.svg"),
            ),
        ];
        for (eye, drawing) in drawings {
            let open = eye.radii().expect("it is open");
            for (radius, color) in [(open.globe, GLOBE), (open.iris, IRIS), (open.pupil, PUPIL)] {
                let circle = format!(r##"r="{radius}" fill="#{color:06x}""##);
                assert!(drawing.contains(&circle), "{eye:?}: {circle}");
            }
            let lid = format!(
                "M1.30 36.31A31 31 0 0 1 59.37 17.45A{0} {0} 0 0 0 1.30 36.31Z",
                open.lids
            );
            assert!(drawing.contains(&lid), "{eye:?}: {lid}");
            assert!(drawing.contains(&format!(r##"fill="#{LIDS:06x}""##)));

            // The curve given by what it is pulled to is the one of the
            // drawing: its middle is as far from its ends.
            let middle = |lid: Lid| {
                let [(x0, y0), (x3, y3)] = lid.ends;
                let [(x2, y2), (x1, y1)] = lid.pulls;
                let of = |a: f32, b: f32, c: f32, d: f32| (a + 3. * b + 3. * c + d) / 8.;
                let (x, y) = (of(x0, x1, x2, x3), of(y0, y1, y2, y3));
                (x - EYE_MIDDLE).hypot(y - EYE_MIDDLE)
            };
            let far = middle(Lid::open(open.lids, 0.));
            // The globe never touches its lids, however hard it looks.
            let gap = far - open.globe;
            assert!((3. ..4.).contains(&gap), "{eye:?}: {gap}");
            let nearer = middle(Lid::open(open.lids, 2.)) - far;
            assert!((nearer - 2.).abs() < 0.01, "{eye:?}: {nearer}");
        }
        // The closed one is raised by 1.9 where it is drawn.
        let asleep = include_str!("../../gypaete-tray/icons/gypaete-eye-asleep.svg");
        assert!(asleep.contains(
            "M3.67 39.06A29.2 29.2 0 0 1 60.33 24.94C46 44 18 20 3.67 39.06Z\" \
             transform=\"rotate(0 32 32) translate(0 -1.9)"
        ));
        assert!(moving_eye(Eye::Asleep, Pose::default()).is_none());
    }

    #[test]
    fn the_name_is_as_large_as_it_is_said_to_be() {
        let Size { width, height } = WORDMARK;
        let drawing = include_str!("wordmark.svg");
        let said = format!(r#"width="{}" height="{}""#, width.as_f32(), height.as_f32());
        assert!(drawing.contains(&said), "{said}");
        // Its color is that of the theme.
        let wordmark = Wordmark::new();
        for theme in [Theme::Light, Theme::Dark] {
            let bytes = wordmark.of(theme).bytes.clone();
            assert!(!String::from_utf8_lossy(&bytes).contains("currentColor"));
        }
    }
}
