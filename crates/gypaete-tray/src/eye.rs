//! The drawings of the eye, and the two ways a notification area takes
//! them.
//!
//! Each state of the eye is one SVG file, kept in the program. A
//! notification area is told the name of the drawing and a directory to
//! look for it in, and draws it itself at the size and the scale of its
//! panel. One that only takes pixels gets them, drawn here from the same
//! file at the sizes panels have.

use std::io;
use std::path::Path;

use resvg::{tiny_skia, usvg};

use crate::shown::Eye;

/// The sides, in pixels, the eye is drawn at for a notification area that
/// takes pixels: those of the panels there are, and twice those.
const SIDES: [u32; 6] = [16, 22, 24, 32, 48, 64];

impl Eye {
    /// What the drawing is called: a notification area looks for a file of
    /// that name. Nothing else on a desktop should have it, since some
    /// areas remember what a name looked like.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Eye::Asleep => "gypaete-eye-asleep",
            Eye::Awake => "gypaete-eye",
            Eye::Attention => "gypaete-eye-attention",
        }
    }

    fn drawing(self) -> &'static str {
        match self {
            Eye::Asleep => include_str!("../icons/gypaete-eye-asleep.svg"),
            Eye::Awake => include_str!("../icons/gypaete-eye.svg"),
            Eye::Attention => include_str!("../icons/gypaete-eye-attention.svg"),
        }
    }

    /// The eye as pixels, at each of the sizes of [`SIDES`], smallest
    /// first.
    pub(crate) fn pixels(self) -> Vec<Pixels> {
        let Ok(drawing) = usvg::Tree::from_str(self.drawing(), &usvg::Options::default()) else {
            // The drawings are part of the program: the tests draw each.
            log::warn!("the drawing {} cannot be read", self.name());
            return Vec::new();
        };
        SIDES
            .into_iter()
            .filter_map(|side| Pixels::of(&drawing, side))
            .collect()
    }
}

/// Writes the drawings in `directory`, each in a file of its name, for a
/// notification area to find them there.
pub(crate) fn install(directory: &Path) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    for eye in Eye::ALL {
        let file = directory.join(format!("{}.svg", eye.name()));
        // Left alone when it is what it should be: a notification area may
        // be reading it.
        if std::fs::read_to_string(&file).is_ok_and(|there| there == eye.drawing()) {
            continue;
        }
        std::fs::write(file, eye.drawing())?;
    }
    Ok(())
}

/// A square drawing as pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pixels {
    /// How many pixels a side has.
    pub(crate) side: u32,
    /// Four bytes a pixel, which are its alpha, red, green and blue, row
    /// after row from the top. The colours are not multiplied by the alpha.
    pub(crate) argb: Vec<u8>,
}

impl Pixels {
    fn of(drawing: &usvg::Tree, side: u32) -> Option<Self> {
        let mut canvas = tiny_skia::Pixmap::new(side, side)?;
        let size = drawing.size();
        // Sides of a few dozen pixels: nothing is lost in the conversion.
        #[expect(clippy::cast_precision_loss)]
        let scale = side as f32 / size.width().max(size.height());
        let scale = tiny_skia::Transform::from_scale(scale, scale);
        resvg::render(drawing, scale, &mut canvas.as_mut());
        let argb = canvas
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let pixel = pixel.demultiply();
                [pixel.alpha(), pixel.red(), pixel.green(), pixel.blue()]
            })
            .collect();
        Some(Self { side, argb })
    }

    /// The alpha, red, green and blue of the pixel at a place given in the
    /// units of the drawings, whose sides are 64.
    #[cfg(test)]
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let (x, y) = (x * self.side / 64, y * self.side / 64);
        let first = ((y * self.side + x) * 4) as usize;
        let mut pixel = [0; 4];
        pixel.copy_from_slice(&self.argb[first..first + 4]);
        pixel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_red([alpha, red, green, blue]: [u8; 4]) -> bool {
        alpha == 255 && red > 150 && green < 90 && blue < 90
    }

    fn is_pale([alpha, red, green, blue]: [u8; 4]) -> bool {
        alpha == 255 && red > 200 && green > 180 && blue > 100
    }

    fn is_dark([alpha, red, green, blue]: [u8; 4]) -> bool {
        alpha == 255 && red < 40 && green < 40 && blue < 40
    }

    #[test]
    fn every_eye_is_drawn_at_every_size() {
        for eye in Eye::ALL {
            let drawn = eye.pixels();
            let sides: Vec<u32> = drawn.iter().map(|pixels| pixels.side).collect();
            assert_eq!(sides, SIDES, "{eye:?}");
            for pixels in &drawn {
                assert_eq!(pixels.argb.len(), (pixels.side * pixels.side * 4) as usize);
                // Nothing in the corner: the eye is not a square.
                assert_eq!(pixels.at(1, 1)[0], 0, "{eye:?} at {}", pixels.side);
            }
        }
    }

    #[test]
    fn the_eyes_are_those_of_a_bearded_vulture() {
        // Looked at where they are largest; the places are in the units of
        // the drawings.
        let largest = |eye: Eye| eye.pixels().pop().expect("the eye is drawn");

        // Awake: a dark pupil in a pale iris, in a red ring. The ring goes
        // close to the sides: an eye with room around it looks smaller
        // than the icons next to it.
        let awake = largest(Eye::Awake);
        assert!(is_dark(awake.at(32, 34)), "{:?}", awake.at(32, 34));
        assert!(is_pale(awake.at(46, 32)), "{:?}", awake.at(46, 32));
        assert!(is_red(awake.at(52, 32)), "{:?}", awake.at(52, 32));
        assert!(is_red(awake.at(56, 32)), "{:?}", awake.at(56, 32));
        assert!(is_red(awake.at(32, 8)), "{:?}", awake.at(32, 8));

        // An agent waits: the ring takes over where the iris was.
        let attention = largest(Eye::Attention);
        assert!(is_dark(attention.at(32, 33)), "{:?}", attention.at(32, 33));
        assert!(is_red(attention.at(46, 32)), "{:?}", attention.at(46, 32));
        assert!(is_red(attention.at(56, 32)), "{:?}", attention.at(56, 32));

        // Asleep: no ring, a red line where the lids meet.
        let asleep = largest(Eye::Asleep);
        assert!(is_red(asleep.at(34, 39)), "{:?}", asleep.at(34, 39));
        assert!(is_dark(asleep.at(32, 26)), "{:?}", asleep.at(32, 26));
    }

    #[test]
    fn the_drawings_are_written_where_a_notification_area_looks() {
        let directory = std::env::temp_dir().join(format!("gypaete-eye-{}", std::process::id()));
        install(&directory).expect("the drawings are written");
        for eye in Eye::ALL {
            let file = directory.join(format!("{}.svg", eye.name()));
            let written = std::fs::read_to_string(&file).expect("the drawing is there");
            assert!(written.starts_with("<svg "), "{eye:?}");
        }
        // Again, over what is there, and over what should not be.
        std::fs::write(directory.join("gypaete-eye.svg"), "not a drawing").expect("write");
        install(&directory).expect("the drawings are written again");
        let written = std::fs::read_to_string(directory.join("gypaete-eye.svg")).expect("read");
        assert!(written.starts_with("<svg "));
        std::fs::remove_dir_all(&directory).expect("remove the directory");
    }
}
