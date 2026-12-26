//! Names written from bottom to top, as on the spine of a book: those of
//! the repositories, when the list is folded.
//!
//! GPUI writes from left to right only. The letters are therefore drawn
//! from their outlines in the font of titles, which is part of the program,
//! as an image that is made once for each name and color.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use gpui::{Hsla, Image, ImageFormat, Rgba};
use ttf_parser::{Face, OutlineBuilder};

use crate::theme::TITLE_FONT_FILE;
use crate::zoom::{self, Px};

/// How large the letters are, and how far apart, in the size of the font:
/// capitals want some room between them.
const SIZE: f32 = 13.;
const APART: f32 = 0.09;
/// How wide a spine is, and how long it gets before its name is cut.
pub(crate) const WIDTH: Px = Px(18.);
const LONGEST: f32 = 168.;

/// A name that is drawn, and how long it is.
#[derive(Clone)]
pub(crate) struct Spine {
    pub(crate) image: Arc<Image>,
    pub(crate) length: Px,
}

/// The names that were drawn, in each color and at each zoom. `None` for one
/// that has a letter the font has not.
#[derive(Default)]
pub(crate) struct Spines(RefCell<HashMap<(String, u32, u32), Option<Spine>>>);

impl Spines {
    /// The spine of a name, or nothing if the font of titles cannot write
    /// it.
    pub(crate) fn of(&self, name: &str, color: Hsla) -> Option<Spine> {
        let color = u32::from(Rgba::from(color)) >> 8;
        self.0
            .borrow_mut()
            .entry((name.to_owned(), color, zoom::factor().to_bits()))
            .or_insert_with(|| draw(name, color))
            .clone()
    }
}

/// Writes the outline of a letter as the path of a drawing, where the
/// letter is: `at` along the line it is written on.
struct Outline<'a> {
    path: &'a mut String,
    scale: f32,
    at: f32,
    /// How far from the left the feet of the letters are.
    feet: f32,
    length: f32,
}

impl Outline<'_> {
    /// Turned a quarter to the left: what goes right goes up, and what goes
    /// up goes left.
    fn point(&mut self, command: &str, points: &[(f32, f32)]) {
        self.path.push_str(command);
        for (x, y) in points {
            let (left, top) = (
                self.feet - y * self.scale,
                self.length - self.at - x * self.scale,
            );
            // Writing in a string does not fail.
            let _ = write!(self.path, "{left:.2} {top:.2} ");
        }
    }
}

impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.point("M", &[(x, y)]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.point("L", &[(x, y)]);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.point("Q", &[(x1, y1), (x, y)]);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.point("C", &[(x1, y1), (x2, y2), (x, y)]);
    }

    fn close(&mut self) {
        self.path.push('Z');
    }
}

fn draw(name: &str, color: u32) -> Option<Spine> {
    let face = Face::parse(TITLE_FONT_FILE, 0).ok()?;
    let scale = SIZE / f32::from(face.units_per_em());
    let letter = |character: char| {
        let glyph = face.glyph_index(character)?;
        let advance = f32::from(face.glyph_hor_advance(glyph)?) * scale;
        Some((glyph, advance + SIZE * APART))
    };
    let mut letters = name
        .to_uppercase()
        .chars()
        .map(letter)
        .collect::<Option<Vec<_>>>()?;
    let length = |letters: &[(_, f32)]| letters.iter().map(|(_, advance)| advance).sum::<f32>();
    if length(&letters) > LONGEST {
        let more = letter('…')?;
        while length(&letters) + more.1 > LONGEST {
            letters.pop()?;
        }
        letters.push(more);
    }
    // The room after the last letter is between it and nothing.
    let length = (length(&letters) - SIZE * APART).ceil();
    if length <= 0. {
        return None;
    }

    // The capitals are in the middle of the width.
    let capitals = face
        .capital_height()
        .map_or(0.7 * SIZE, |height| f32::from(height) * scale);
    let width = WIDTH.0;
    let mut path = String::new();
    let mut at = 0.;
    for (glyph, advance) in letters {
        face.outline_glyph(
            glyph,
            &mut Outline {
                path: &mut path,
                scale,
                at,
                feet: (width + capitals) / 2.,
                length,
            },
        );
        at += advance;
    }
    // GPUI turns it into pixels at the size it says it has.
    let (wide, high) = (width * zoom::factor(), length * zoom::factor());
    let drawing = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{wide}" height="{high}" viewBox="0 0 {width} {length}"><path fill="#{color:06x}" d="{path}"/></svg>"##
    );
    Some(Spine {
        image: Arc::new(Image::from_bytes(ImageFormat::Svg, drawing.into_bytes())),
        length: Px(length),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_as_long_as_its_letters_up_to_a_point() {
        let length = |name: &str| draw(name, 0).map(|spine| spine.length.0);
        let (short, long) = (length("app"), length("gypaete"));
        assert!(short > Some(20.) && short < Some(40.), "{short:?}");
        assert!(long > Some(60.) && long < Some(90.), "{long:?}");
        let cut = length("a-repository-with-a-name-that-goes-on-and-on");
        assert!(cut > Some(LONGEST - 20.) && cut <= Some(LONGEST), "{cut:?}");
        // As names of directories are.
        assert!(length("my_site.example-2").is_some());
        // Nothing to write, or nothing to write it with.
        assert_eq!(length(""), None);
        assert_eq!(length("日本"), None);
    }

    #[test]
    fn a_name_is_drawn_once_for_each_color() {
        let spines = Spines::default();
        let red = gpui::red();
        let one = spines.of("app", red).expect("it is drawn");
        let again = spines.of("app", red).expect("it is drawn");
        assert!(Arc::ptr_eq(&one.image, &again.image));
        let other = spines.of("app", gpui::blue()).expect("it is drawn");
        assert!(one.image.id != other.image.id);
        let drawing = String::from_utf8_lossy(&one.image.bytes).into_owned();
        assert!(drawing.contains(r##"fill="#ff0000""##), "{drawing}");
    }
}
