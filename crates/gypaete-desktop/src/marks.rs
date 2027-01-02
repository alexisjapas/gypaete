//! The small drawings of the window: the mark of the state of a session,
//! which is told by its shape as much as by its color, the sign of the
//! theme, the eye, and the name of the window.

use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use gpui::{
    Bounds, Hsla, Image, ImageFormat, IntoElement, LineCap, PathBuilder, PathStyle, Pixels, Point,
    Rgba, Size, StrokeOptions, Window, canvas, point, prelude::*, size,
};
use gypaete_eye::{GLOBE, IRIS, LIDS, Lid, Open, PUPIL, ease};

use crate::status::Mark;
use crate::theme::Theme;
use crate::zoom::{Px, px};

/// The eye of Gypaete, as in the notification area: the same drawings.
pub(crate) use gypaete_eye::Eye;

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
        self.origin + point(gpui::px(x * self.unit), gpui::px(y * self.unit))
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
        let radii = point(gpui::px(radius * self.unit), gpui::px(radius * self.unit));
        let (left, right) = (self.at(x - radius, y), self.at(x + radius, y));
        path.move_to(left);
        path.arc_to(radii, px(0.), false, true, right);
        path.arc_to(radii, px(0.), false, true, left);
        path.close();
    }
}

/// A square of `side` in which `draw` draws.
fn drawing(side: impl Into<Pixels>, draw: impl FnOnce(&mut Pen<'_>) + 'static) -> impl IntoElement {
    drawing_of(side, SIDE, draw)
}

/// The same, for a drawing given in this many units.
fn drawing_of(
    side: impl Into<Pixels>,
    units: f32,
    draw: impl FnOnce(&mut Pen<'_>) + 'static,
) -> impl IntoElement {
    let side = side.into();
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
pub(crate) const EDGE: Px = Px(4.);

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
    let radii = |pen: &Pen<'_>, radius: f32| {
        point(gpui::px(radius * pen.unit), gpui::px(radius * pen.unit))
    };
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

/// An eye whose lids do not move. How high the edges of each lid are in its
/// middle, outside and inside, how far their ends are above and under the
/// middle of the eye, and where the middle of the pupil is and how large it
/// is.
struct StillLids {
    upper: (f32, f32),
    lower: (f32, f32),
    ends: f32,
    pupil: (f32, f32),
}

const HALF_CLOSED: StillLids = StillLids {
    upper: (3.4, 6.2),
    lower: (14.9, 12.3),
    ends: 0.9,
    pupil: (8.6, 2.6),
};

const WIDE_OPEN: StillLids = StillLids {
    upper: (0.6, 3.4),
    lower: (15.4, 12.6),
    ends: 1.,
    pupil: (8., 2.75),
};

/// Two lids like those that go round the eye, at rest, and the pupil between
/// them, of which what the upper lid covers is not drawn.
fn draw_still_lids(pen: &mut Pen<'_>, color: Hsla, lids: StillLids) {
    /// What is seen between the upper lid and the pupil.
    const APART: f32 = 1.1;
    let StillLids {
        upper,
        lower,
        ends,
        pupil: (middle, radius),
    } = lids;
    pen.fill(color, |pen, path| {
        for ((outside, inside), end) in [(upper, 8. - ends), (lower, 8. + ends)] {
            // A curve from one end to the other that is at `height` in the
            // middle.
            let through = |height: f32| pen.at(8., 2. * height - end);
            path.move_to(pen.at(0.75, end));
            path.curve_to(pen.at(15.25, end), through(outside));
            path.curve_to(pen.at(0.75, end), through(inside));
            path.close();
        }
    });
    let cut = upper.1 + APART;
    pen.fill(color, |pen, path| {
        if cut <= middle - radius {
            pen.circle(path, (8., middle), radius);
            return;
        }
        let half = (radius * radius - (cut - middle).powi(2)).sqrt();
        let radii = point(gpui::px(radius * pen.unit), gpui::px(radius * pen.unit));
        path.move_to(pen.at(8. - half, cut));
        path.arc_to(radii, px(0.), cut < middle, false, pen.at(8. + half, cut));
        path.close();
    });
}

/// The mark of what works, as large as `side`: for what takes a while.
pub(crate) fn lids(side: impl Into<Pixels>, color: Hsla, turn: f32) -> impl IntoElement {
    drawing(side, move |pen| draw_lids(pen, color, turn))
}

/// The side of the mark of a session, where there is room for its words.
pub(crate) const MARK: Px = Px(SIDE);

/// The mark of the state of a session. `pupil` is for the one that waits,
/// and `turn` for the one that moves: how far it is, from 0 to 1.
pub(crate) fn mark(
    side: impl Into<Pixels>,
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
        // The lids, still and half closed: it rests until it is asked again.
        Mark::Over => draw_still_lids(pen, color, HALF_CLOSED),
        // The lids of the eye, which go round it.
        Mark::Working => draw_lids(pen, color, turn),
        Mark::Done => pen.line(2.2, color, |pen, path| {
            path.move_to(pen.at(2.75, 8.5));
            path.line_to(pen.at(6.25, 12.));
            path.line_to(pen.at(13.25, 4.25));
        }),
        // The lids, still and wide open: it looks out for what it is asked.
        Mark::Idle => draw_still_lids(pen, color, WIDE_OPEN),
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

/// Where a topic of a project stands, for what the marks of sessions do not
/// say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sign {
    /// Nothing is missing.
    Start,
    /// Something is.
    Locked,
    /// It is being tried: only time tells.
    Tried,
    Aside,
    Dropped,
    /// A step that is not done.
    ToDo,
}

pub(crate) fn topic_sign(side: impl Into<Pixels>, sign: Sign, color: Hsla) -> impl IntoElement {
    drawing(side, move |pen| match sign {
        Sign::Start => pen.fill(color, |pen, path| {
            path.move_to(pen.at(4.5, 2.5));
            path.line_to(pen.at(13.5, 8.));
            path.line_to(pen.at(4.5, 13.5));
            path.close();
        }),
        Sign::Locked => {
            pen.fill(color, |pen, path| {
                path.move_to(pen.at(3., 7.));
                path.line_to(pen.at(13., 7.));
                path.line_to(pen.at(13., 14.5));
                path.line_to(pen.at(3., 14.5));
                path.close();
            });
            pen.line(1.6, color, |pen, path| {
                let radii = point(px(2.75 * pen.unit), px(2.75 * pen.unit));
                path.move_to(pen.at(5.25, 7.));
                path.line_to(pen.at(5.25, 5.));
                path.arc_to(radii, px(0.), false, true, pen.at(10.75, 5.));
                path.line_to(pen.at(10.75, 7.));
            });
        }
        Sign::Tried => pen.fill(color, |pen, path| {
            path.move_to(pen.at(3., 2.));
            path.line_to(pen.at(13., 2.));
            path.line_to(pen.at(13., 4.));
            path.line_to(pen.at(9.4, 8.));
            path.line_to(pen.at(13., 12.));
            path.line_to(pen.at(13., 14.));
            path.line_to(pen.at(3., 14.));
            path.line_to(pen.at(3., 12.));
            path.line_to(pen.at(6.6, 8.));
            path.line_to(pen.at(3., 4.));
            path.close();
        }),
        Sign::Aside => pen.line(2.4, color, |pen, path| {
            for x in [5.5, 10.5] {
                path.move_to(pen.at(x, 4.));
                path.line_to(pen.at(x, 12.));
            }
        }),
        Sign::Dropped => pen.line(2., color, |pen, path| {
            path.move_to(pen.at(4., 4.));
            path.line_to(pen.at(12., 12.));
            path.move_to(pen.at(12., 4.));
            path.line_to(pen.at(4., 12.));
        }),
        Sign::ToDo => pen.line(1.5, color, |pen, path| pen.circle(path, (8., 8.), 5.5)),
    })
}

/// The sign of all projects: a line for each, one under the other.
pub(crate) fn register(side: Pixels, color: Hsla) -> impl IntoElement {
    drawing(side, move |pen| {
        for y in [3.5, 8., 12.5] {
            pen.fill(color, |pen, path| pen.circle(path, (2.8, y), 1.3));
            pen.line(1.7, color, |pen, path| {
                path.move_to(pen.at(6.5, y));
                path.line_to(pen.at(14., y));
            });
        }
    })
}

/// The sign of what opens a menu: a point down.
pub(crate) fn chevron(color: Hsla) -> impl IntoElement {
    drawing(px(12.), move |pen| {
        pen.line(1.9, color, |pen, path| {
            path.move_to(pen.at(3., 5.75));
            path.line_to(pen.at(8., 10.75));
            path.line_to(pen.at(13., 5.75));
        });
    })
}

/// The sign of what opens upwards: a point up.
pub(crate) fn chevron_up(color: Hsla) -> impl IntoElement {
    drawing(px(12.), move |pen| {
        pen.line(1.9, color, |pen, path| {
            path.move_to(pen.at(3., 10.25));
            path.line_to(pen.at(8., 5.25));
            path.line_to(pen.at(13., 10.25));
        });
    })
}

/// The sign of what folds what is under it: a point down while it is seen,
/// and to the right once it is folded.
pub(crate) fn fold(folded: bool, color: Hsla) -> impl IntoElement {
    drawing(px(11.), move |pen| {
        pen.line(1.9, color, |pen, path| {
            if folded {
                path.move_to(pen.at(5.75, 3.));
                path.line_to(pen.at(10.75, 8.));
                path.line_to(pen.at(5.75, 13.));
            } else {
                path.move_to(pen.at(3., 5.75));
                path.line_to(pen.at(8., 10.75));
                path.line_to(pen.at(13., 5.75));
            }
        });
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

/// A page: there is something to read.
pub(crate) fn page(color: Hsla) -> impl IntoElement {
    drawing(MARK, move |pen| {
        pen.line(1.4, color, |pen, path| {
            path.move_to(pen.at(3.5, 2.5));
            path.line_to(pen.at(9.5, 2.5));
            path.line_to(pen.at(12.5, 5.5));
            path.line_to(pen.at(12.5, 13.5));
            path.line_to(pen.at(3.5, 13.5));
            path.close();
            path.move_to(pen.at(6., 7.5));
            path.line_to(pen.at(10., 7.5));
            path.move_to(pen.at(6., 10.5));
            path.line_to(pen.at(10., 10.5));
        });
    })
}

/// Who stands behind what the review in words says (ADR 0059).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Voucher {
    /// A seal: Gypaete found it out itself.
    Checked,
    /// An eye: a second agent, which did not write the change, says it.
    Reviewer,
    /// Quotation marks: the agent that wrote the change claims it.
    Author,
}

/// The mark of who stands behind what is said, of `side`.
pub(crate) fn voucher(voucher: Voucher, side: impl Into<Pixels>, color: Hsla) -> impl IntoElement {
    drawing(side, move |pen| match voucher {
        Voucher::Checked => {
            // A round seal with notches, and a tick in it.
            pen.line(1.3, color, |pen, path| {
                let notches = 12;
                for at in 0..=notches * 2 {
                    let angle = at as f32 * PI / notches as f32;
                    let radius = if at % 2 == 0 { 6.9 } else { 6. };
                    let to = pen.at(8. + radius * angle.cos(), 8. + radius * angle.sin());
                    if at == 0 {
                        path.move_to(to);
                    } else {
                        path.line_to(to);
                    }
                }
                path.close();
            });
            pen.line(1.5, color, |pen, path| {
                path.move_to(pen.at(5.2, 8.2));
                path.line_to(pen.at(7.2, 10.2));
                path.line_to(pen.at(10.9, 6.));
            });
        }
        Voucher::Reviewer => {
            pen.line(1.3, color, |pen, path| {
                path.move_to(pen.at(1.5, 8.));
                path.curve_to(pen.at(14.5, 8.), pen.at(8., 1.5));
                path.curve_to(pen.at(1.5, 8.), pen.at(8., 14.5));
                path.close();
            });
            pen.fill(color, |pen, path| pen.circle(path, (8., 8.), 2.4));
        }
        Voucher::Author => {
            // Two marks that open a quotation, each a dot with its tail.
            for x in [4.6, 10.6] {
                pen.fill(color, |pen, path| pen.circle(path, (x, 9.4), 2.));
                pen.line(1.5, color, |pen, path| {
                    path.move_to(pen.at(x - 1.9, 9.));
                    path.curve_to(pen.at(x + 0.9, 4.), pen.at(x - 1.8, 5.2));
                });
            }
        }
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

/// What a button of a page on the right side does to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelSign {
    /// It gets all the room.
    Spread,
    /// It goes back beside the terminals.
    Beside,
    Close,
    /// What it says goes to the clipboard.
    Copy,
}

impl PanelSign {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Spread => "spread-side",
            Self::Beside => "side-beside",
            Self::Close => "close-side",
            Self::Copy => "copy-side",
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
            // A sheet, and the one under it.
            PanelSign::Copy => {
                path.move_to(pen.at(6., 6.));
                path.line_to(pen.at(13., 6.));
                path.line_to(pen.at(13., 13.));
                path.line_to(pen.at(6., 13.));
                path.close();
                path.move_to(pen.at(10., 3.5));
                path.line_to(pen.at(3.5, 3.5));
                path.line_to(pen.at(3.5, 10.));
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

/// The side of the sign of a theme.
pub(crate) const SIGN: Px = Px(20.);

/// The sign of a theme: a sun that is the eye of the bird, among blades, or
/// a Roman crescent, horns up, that holds a pupil narrowed to a slit.
///
/// Both are filled: an outline this small looks like a ring that loads.
pub(crate) fn sign(theme: Theme, color: Hsla) -> impl IntoElement {
    drawing(SIGN, move |pen| match theme {
        Theme::Light => {
            /// Where a blade starts and ends, from the middle, and where its
            /// sides are drawn in; then half its width, in degrees, at its
            /// start and where it is drawn in.
            const BLADE: [f32; 3] = [4.3, 8., 5.6];
            const HALF: [f32; 2] = [17., 4.8];
            let [start, end, drawn_in] = BLADE;
            pen.fill(color, |pen, path| {
                for blade in 0..8 {
                    let at = |radius: f32, aside: f32| {
                        let angle = blade as f32 * TAU / 8. + aside.to_radians();
                        pen.at(8. + radius * angle.cos(), 8. + radius * angle.sin())
                    };
                    path.move_to(at(start, -HALF[0]));
                    path.curve_to(at(end, 0.), at(drawn_in, -HALF[1]));
                    path.curve_to(at(start, HALF[0]), at(drawn_in, HALF[1]));
                    path.close();
                }
            });
            pen.line(1.2, color, |pen, path| pen.circle(path, (8., 8.), 2.9));
            pen.fill(color, |pen, path| pen.circle(path, (8., 8.), 1.15));
        }
        Theme::Dark => {
            pen.fill(color, |pen, path| {
                let radii =
                    |radius: f32| point(gpui::px(radius * pen.unit), gpui::px(radius * pen.unit));
                let [left, right] = [1., 15.].map(|x| pen.at(x, 6.2));
                path.move_to(right);
                path.arc_to(radii(7.18), px(0.), true, true, left);
                path.arc_to(radii(7.5), px(0.), false, false, right);
                path.close();
            });
            pen.fill(color, |pen, path| {
                let [top, bottom] = [0.6, 9.4].map(|y| pen.at(8., y));
                path.move_to(top);
                path.curve_to(bottom, pen.at(10.9, 5.));
                path.curve_to(top, pen.at(5.1, 5.));
                path.close();
            });
        }
    })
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
    let seen = gypaete_eye::seen(pose.closed);
    // The pupil narrows, as that of what has seen something.
    let globes = [
        (GLOBE, globe + larger),
        (IRIS, iris + larger * 0.25),
        (PUPIL, pupil * (1. - 0.2 * pose.keen)),
    ];
    Some(drawing_of(SMALL_EYE, gypaete_eye::SIDE, move |pen| {
        for (color, radius) in globes {
            pen.fill(gpui::rgb(color).opacity(seen).into(), |pen, path| {
                pen.circle(path, (gypaete_eye::MIDDLE, gypaete_eye::MIDDLE), radius);
            });
        }
        pen.fill(gpui::rgb(LIDS).into(), |pen, path| {
            for turned in [false, true] {
                let at = |(x, y): (f32, f32)| {
                    if turned {
                        pen.at(gypaete_eye::SIDE - x, gypaete_eye::SIDE - y)
                    } else {
                        pen.at(x, y)
                    }
                };
                let radius = gpui::px(lid.outside * pen.unit);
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
pub(crate) const SMALL_EYE: Px = Px(32.);
pub(crate) const LARGE_EYE: Px = Px(96.);

/// The name of the window, in the capitals of the font of titles, whose A
/// has no bar. How large the drawing is, and the drawing in the color of
/// each theme.
pub(crate) const WORDMARK: Size<Px> = size(Px(104.9), Px(17.));

/// A drawing as large as it is shown. GPUI turns one into pixels at the size
/// it says it has: it is made to say the one it has with the zoom, once for
/// each zoom, as an image is known by its content.
struct Drawing {
    /// The drawing, without the words that say its size.
    around: [String; 2],
    size: Size<Px>,
    last: RefCell<Option<(Size<Pixels>, Arc<Image>)>>,
}

impl Drawing {
    /// The one that says its size with `said`, to be shown at `size`.
    fn new(drawing: &str, said: &str, size: Size<Px>) -> Self {
        let (before, after) = drawing.split_once(said).unwrap_or((drawing, ""));
        Self {
            around: [before.to_owned(), after.to_owned()],
            size,
            last: RefCell::default(),
        }
    }

    fn image(&self) -> Arc<Image> {
        let size = self.size.map(Px::on_screen);
        let mut last = self.last.borrow_mut();
        if let Some((_, image)) = last.as_ref().filter(|(of, _)| *of == size) {
            return image.clone();
        }
        let [before, after] = &self.around;
        let said = size_in_words(size);
        let drawing = format!("{before}{said}{after}").into_bytes();
        let image = Arc::new(Image::from_bytes(ImageFormat::Svg, drawing));
        *last = Some((size, image.clone()));
        image
    }
}

/// How a drawing says its size.
fn size_in_words(size: Size<Pixels>) -> String {
    let Size { width, height } = size.map(Pixels::as_f32);
    format!(r#"width="{width}" height="{height}""#)
}

pub(crate) struct Wordmark {
    light: Drawing,
    dark: Drawing,
}

impl Wordmark {
    pub(crate) fn new() -> Self {
        let drawn = |theme: Theme| {
            let color = u32::from(Rgba::from(theme.colors().text)) >> 8;
            let drawing =
                include_str!("wordmark.svg").replacen("currentColor", &format!("#{color:06x}"), 1);
            let said = size_in_words(WORDMARK.map(|side| gpui::px(side.0)));
            Drawing::new(&drawing, &said, WORDMARK)
        };
        Self {
            light: drawn(Theme::Light),
            dark: drawn(Theme::Dark),
        }
    }

    pub(crate) fn of(&self, theme: Theme) -> Arc<Image> {
        match theme {
            Theme::Light => self.light.image(),
            Theme::Dark => self.dark.image(),
        }
    }
}

/// The drawings of the eye, for the sizes the window has them at. An image
/// is known by its content: they are made once for each zoom.
pub(crate) struct Eyes([(Drawing, Drawing); 5]);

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
            let sized =
                |side: Px| Drawing::new(drawing, r#"width="64" height="64""#, size(side, side));
            (sized(SMALL_EYE), sized(LARGE_EYE))
        }))
    }

    pub(crate) fn small(&self, eye: Eye) -> Arc<Image> {
        self.find(eye).0.image()
    }

    pub(crate) fn large(&self, eye: Eye) -> Arc<Image> {
        self.find(eye).1.image()
    }

    fn find(&self, eye: Eye) -> &(Drawing, Drawing) {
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
    fn the_closed_eye_does_nothing() {
        assert!(moving_eye(Eye::Awake, Pose::default()).is_some());
        assert!(moving_eye(Eye::Asleep, Pose::default()).is_none());
    }

    #[test]
    fn the_name_is_as_large_as_it_is_said_to_be() {
        let Size { width, height } = WORDMARK;
        let drawing = include_str!("wordmark.svg");
        let said = format!(r#"width="{}" height="{}""#, width.0, height.0);
        assert!(drawing.contains(&said), "{said}");
        // Its color is that of the theme.
        let wordmark = Wordmark::new();
        for theme in [Theme::Light, Theme::Dark] {
            let bytes = wordmark.of(theme).bytes.clone();
            assert!(!String::from_utf8_lossy(&bytes).contains("currentColor"));
        }
    }
}
