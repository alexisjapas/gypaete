//! The marble of the window: draws the stone of `gypaete-marble` behind
//! what is laid on it.
//!
//! A surface shows a stone from its top left corner. It keeps the squares
//! it has drawn, and draws those that are missing away from the UI thread:
//! a surface that grows shows more of the same stone, and what was there
//! does not move.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    Bounds, Context, Corners, Entity, IntoElement, Pixels, RenderImage, Size, Window, canvas,
    point, prelude::*, px, size,
};
use gypaete_marble::{Cut, Slab, tile};

use crate::theme::Theme;

/// The side of a square, in pixels of the display.
const SIDE: u32 = 256;
/// What is drawn past its edges, for a square that falls between two pixels
/// of the display.
const MARGIN: u32 = 1;

/// How a surface shows its stone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Laid {
    /// How much larger the figures are than those of the stone.
    figure: f32,
    /// The part from the top left that is surely seen, in pixels of the
    /// window: the stone is chosen for what it has there. It is not the
    /// size of the surface, or the stone would change with it.
    seen: (f32, f32),
}

/// Behind the list.
pub(crate) const LIST: Laid = Laid {
    figure: 1.,
    seen: (292., 640.),
};
/// Behind a page without a terminal, which has more room.
pub(crate) const PAGE: Laid = Laid {
    figure: 1.25,
    seen: (900., 560.),
};

/// Which square of the stone: its column and its row.
type Square = (i32, i32);

/// What the squares of a surface are cut from. When it changes, none of
/// them is of use any more.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Source {
    seed: u32,
    laid: Laid,
    theme: Theme,
    scale: f32,
}

#[derive(Default)]
pub(crate) struct Surface {
    source: Option<Source>,
    drawn: HashMap<Square, Arc<RenderImage>>,
    /// Those that are being drawn.
    awaited: HashSet<Square>,
}

impl Surface {
    /// Lets go of what was drawn, for a surface that is not shown any more.
    pub(crate) fn clear(&mut self, window: &mut Window) {
        self.source = None;
        self.awaited.clear();
        for (_, image) in self.drawn.drain() {
            // Fails only when the image is not known to the window.
            let _ = window.drop_image(image);
        }
    }

    /// The squares that are ready among those a surface of this size shows.
    /// The others are asked for, and the surface tells when they are there.
    fn squares(
        &mut self,
        size: Size<Pixels>,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(Square, Arc<RenderImage>)> {
        if self.source != Some(source) {
            self.clear(window);
            self.source = Some(source);
        }
        let count = |length: Pixels| (length.as_f32() * source.scale / SIDE as f32).ceil() as i32;
        let shown = (0..count(size.height))
            .flat_map(|row| (0..count(size.width)).map(move |column| (column, row)));
        let mut ready = Vec::new();
        let mut missing = Vec::new();
        for square in shown {
            if let Some(image) = self.drawn.get(&square) {
                ready.push((square, image.clone()));
            } else if self.awaited.insert(square) {
                missing.push(square);
            }
        }
        if !missing.is_empty() {
            Self::draw(source, missing, cx);
        }
        ready
    }

    /// Draws squares on the threads of the background, and shows them
    /// together: they are parts of one stone.
    fn draw(source: Source, squares: Vec<Square>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Laid { figure, seen } = source.laid;
            let choice = cx.background_spawn(async move {
                Slab::with_veins(source.seed, seen.0 / figure, seen.1 / figure)
            });
            let slab = choice.await;
            let drawing: Vec<_> = squares
                .into_iter()
                .map(|square| {
                    let image = cx.background_spawn(async move { image_of(slab, source, square) });
                    (square, image)
                })
                .collect();
            let mut drawn = Vec::with_capacity(drawing.len());
            for (square, image) in drawing {
                drawn.push((square, image.await));
            }
            let _ = this.update(cx, |this, cx| {
                // The surface may show another stone by now, or nothing.
                if this.source != Some(source) {
                    return;
                }
                for (square, image) in drawn {
                    if let Some(image) = image
                        && this.awaited.remove(&square)
                    {
                        this.drawn.insert(square, image);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether everything that was asked for is drawn, and something was.
    #[cfg(test)]
    pub(crate) fn is_complete(&self) -> bool {
        self.awaited.is_empty() && !self.drawn.is_empty()
    }
}

fn image_of(slab: Slab, source: Source, (column, row): Square) -> Option<Arc<RenderImage>> {
    let cut = Cut {
        column,
        row,
        side: SIDE,
        margin: MARGIN,
        scale: source.scale * source.laid.figure,
    };
    let pixels = tile(slab, &source.theme.stone(), cut);
    let side = SIDE + 2 * MARGIN;
    // GPUI takes the channels in the order they were drawn in, whatever
    // the type says.
    let pixels = image::RgbaImage::from_raw(side, side, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

/// A surface as an element that fills its parent, under what comes after.
/// Until its squares are there, what is under it shows.
/// The same seed is the same stone.
pub(crate) fn marble(
    surface: Entity<Surface>,
    seed: u32,
    laid: Laid,
    theme: Theme,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let source = Source {
                seed,
                laid,
                theme,
                scale: window.scale_factor(),
            };
            let squares = surface.update(cx, |surface, cx| {
                surface.squares(bounds.size, source, window, cx)
            });
            (squares, source.scale)
        },
        |bounds, (squares, scale), window, _| {
            let side = px(SIDE as f32 / scale);
            let margin = px(MARGIN as f32 / scale);
            for ((column, row), image) in squares {
                let origin = bounds.origin + point(side * column as f32, side * row as f32);
                let square = Bounds::new(origin, size(side, side));
                let whole = square.dilate(margin);
                let shown = square.intersect(&bounds);
                // Fails only when the display has no room for the image:
                // what is under it shows.
                if let Err(error) =
                    window.paint_image(shown, whole, Corners::default(), image, 0, false)
                {
                    log::debug!("a square of marble was not drawn: {error:#}");
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}
