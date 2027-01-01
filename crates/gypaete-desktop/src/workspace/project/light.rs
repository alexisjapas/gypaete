//! The light that goes round the card of a topic an agent is at work on.
//!
//! It is the border of the card, drawn again over itself in short pieces that
//! are more or less lit. Each piece is the whole border seen through a small
//! window: the pieces follow its round corners to the pixel, and a quad costs
//! much less than a path, which would be cut into triangles at each step.

use gpui::{
    BorderStyle, Bounds, ContentMask, Hsla, IntoElement, Pixels, Window, canvas, point, prelude::*,
    quad, transparent_black,
};

/// How far the light reaches on each side of its middle, as a part of the way
/// round.
const REACH: f32 = 0.17;

/// How long a piece of a side is at most.
const PIECE: f32 = 6.;

/// A piece of the border: where it is in the card, and how lit it is, from 0
/// to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    lit: f32,
}

/// How lit what is `at` is, when the middle of the light is at `middle`: both
/// are parts of the way round.
fn lit(at: f32, middle: f32) -> f32 {
    let away = (at - middle).rem_euclid(1.);
    let away = away.min(1. - away) / REACH;
    if away >= 1. {
        return 0.;
    }
    (away * std::f32::consts::FRAC_PI_2).cos().powi(2)
}

/// The pieces that are lit, of a card this large whose corners are this
/// round. The light starts from the top left and goes clockwise.
fn pieces(width: f32, height: f32, round: f32, middle: f32) -> Vec<Piece> {
    let (across, down) = (width - 2. * round, height - 2. * round);
    if across <= 0. || down <= 0. || round <= 0. {
        return Vec::new();
    }
    let corner = round * std::f32::consts::FRAC_PI_2;
    let whole = 2. * (across + down) + 4. * corner;
    let mut pieces = Vec::new();
    let mut walked = 0.;
    let mut go = |length: f32, place: &dyn Fn(f32, f32) -> (f32, f32, f32, f32), cuts: f32| {
        let step = length / cuts;
        for cut in 0..cuts as usize {
            let lit = lit((walked + (cut as f32 + 0.5) * step) / whole, middle);
            if lit > 0. {
                let (left, top, width, height) = place(cut as f32 * step, step);
                pieces.push(Piece {
                    left,
                    top,
                    width,
                    height,
                    lit,
                });
            }
        }
        walked += length;
    };
    let (right, bottom) = (width - round, height - round);
    let cuts = |side: f32| (side / PIECE).ceil();
    go(
        across,
        &|at, step| (round + at, 0., step, round),
        cuts(across),
    );
    go(corner, &|_, _| (right, 0., round, round), 1.);
    go(
        down,
        &|at, step| (right, round + at, round, step),
        cuts(down),
    );
    go(corner, &|_, _| (right, bottom, round, round), 1.);
    go(
        across,
        &|at, step| (right - at - step, bottom, step, round),
        cuts(across),
    );
    go(corner, &|_, _| (0., bottom, round, round), 1.);
    go(
        down,
        &|at, step| (0., bottom - at - step, round, step),
        cuts(down),
    );
    go(corner, &|_, _| (0., 0., round, round), 1.);
    pieces
}

/// The light, for what is as large as the card and over it. `border` and
/// `round` are those of the card, and `middle` is how far round it is, from 0
/// to 1.
pub(super) fn light(color: Hsla, border: Pixels, round: Pixels, middle: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            paint(bounds, color, border, round, middle, window);
        },
    )
    .size_full()
}

fn paint(
    bounds: Bounds<Pixels>,
    color: Hsla,
    border: Pixels,
    round: Pixels,
    middle: f32,
    window: &mut Window,
) {
    // The page was scrolled away from it.
    if !window.content_mask().bounds.intersects(&bounds) {
        return;
    }
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    for piece in pieces(width, height, f32::from(round), middle) {
        // On whole pixels of the screen: pieces side by side neither overlap
        // nor leave a gap.
        let seen = window.pixel_snap_bounds(Bounds::from_corners(
            bounds.origin + point(gpui::px(piece.left), gpui::px(piece.top)),
            bounds.origin
                + point(
                    gpui::px(piece.left + piece.width),
                    gpui::px(piece.top + piece.height),
                ),
        ));
        window.with_content_mask(Some(ContentMask { bounds: seen }), |window| {
            window.paint_quad(quad(
                bounds,
                round,
                transparent_black(),
                border,
                color.opacity(piece.lit),
                BorderStyle::Solid,
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: (f32, f32, f32) = (192., 84., 7.);

    fn lit_at(middle: f32) -> Vec<Piece> {
        pieces(CARD.0, CARD.1, CARD.2, middle)
    }

    fn brightest(middle: f32) -> Piece {
        let pieces = lit_at(middle);
        let brightest = pieces.into_iter().max_by(|a, b| a.lit.total_cmp(&b.lit));
        brightest.expect("something is lit")
    }

    #[test]
    fn the_light_goes_round_clockwise_from_the_top_left() {
        assert!(brightest(0.1).top == 0.);
        assert!(brightest(0.45).left + brightest(0.45).width == CARD.0);
        assert!(brightest(0.6).top == CARD.1 - CARD.2);
        assert!(brightest(0.93).left == 0.);
    }

    #[test]
    fn a_part_of_the_border_is_lit_and_no_piece_is_on_another() {
        for step in 0..60 {
            let pieces = lit_at(step as f32 / 60.);
            assert!(!pieces.is_empty() && pieces.len() < 45);
            for (index, one) in pieces.iter().enumerate() {
                assert!(one.lit > 0. && one.lit <= 1.);
                for other in &pieces[index + 1..] {
                    let across = (one.left + one.width).min(other.left + other.width)
                        - one.left.max(other.left);
                    let down = (one.top + one.height).min(other.top + other.height)
                        - one.top.max(other.top);
                    assert!(across < 0.01 || down < 0.01, "{one:?} is on {other:?}");
                }
            }
        }
    }

    #[test]
    fn it_ends_where_it_starts() {
        let (first, last) = (lit_at(0.), lit_at(1.));
        assert_eq!(first.len(), last.len());
        for (one, other) in first.iter().zip(&last) {
            assert!((one.lit - other.lit).abs() < 0.001, "{one:?}, {other:?}");
        }
    }

    #[test]
    fn what_is_too_small_has_none() {
        assert!(pieces(10., 84., 7., 0.).is_empty());
    }
}
