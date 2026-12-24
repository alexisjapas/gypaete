//! The drawings of the eye, and the two ways a notification area takes
//! them.
//!
//! Each state of the eye is one SVG file, kept in the program, and each
//! step of its lids when it blinks is another one, made here. A
//! notification area is told the name of the drawing and a directory to
//! look for it in, and draws it itself at the size and the scale of its
//! panel. One that only takes pixels gets them, drawn here from the same
//! drawing at the sizes panels have.

use std::borrow::Cow;
use std::io;
use std::path::Path;

use gypaete_eye::{Eye, GLOBE, IRIS, LIDS, Lid, MIDDLE, PUPIL, SIDE};
use resvg::{tiny_skia, usvg};

/// The sides, in pixels, the eye is drawn at for a notification area that
/// takes pixels: those of the panels there are, and twice those.
const SIDES: [u32; 6] = [16, 22, 24, 32, 48, 64];

/// The one it is drawn at while its lids move. Some areas read the pixels
/// of each step even though they draw the file, and they are most of what a
/// blink costs. An area that shows them scales them for half a second.
const MOVING_SIDES: [u32; 1] = [48];

/// In how many steps the lids close. On a panel they have a few pixels to
/// go: each step is less than one.
const STEPS: u8 = 8;

/// One drawing of the eye: which one, and how far its lids are closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Drawing {
    eye: Eye,
    /// In steps, of which [`STEPS`] close the eye. None is the eye at rest.
    closed: u8,
}

impl Drawing {
    pub(crate) fn at_rest(eye: Eye) -> Self {
        Self { eye, closed: 0 }
    }

    /// The eye with its lids closed that far, from 0 to 1, or the nearest
    /// there is. The one that is closed already stays as it is.
    pub(crate) fn blinking(eye: Eye, closed: f32) -> Self {
        // Between 0 and the number of steps.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let closed = (closed.clamp(0., 1.) * f32::from(STEPS)).round() as u8;
        let closed = if eye == Eye::Asleep { 0 } else { closed };
        Self { eye, closed }
    }

    fn all() -> impl Iterator<Item = Self> {
        Eye::ALL.into_iter().flat_map(|eye| {
            let steps = if eye == Eye::Asleep { 0 } else { STEPS };
            (0..=steps).map(move |closed| Self { eye, closed })
        })
    }

    /// What the drawing is called: a notification area looks for a file of
    /// that name. Nothing else on a desktop should have it, since some
    /// areas remember what a name looked like.
    pub(crate) fn name(self) -> String {
        let eye = match self.eye {
            Eye::Asleep => "gypaete-eye-asleep",
            Eye::Awake => "gypaete-eye",
            Eye::Working => "gypaete-eye-working",
            Eye::Busy => "gypaete-eye-busy",
            Eye::Attention => "gypaete-eye-attention",
        };
        match self.closed {
            0 => eye.to_owned(),
            closed => format!("{eye}-blink-{closed}"),
        }
    }

    fn svg(self) -> Cow<'static, str> {
        if self.closed > 0
            && let Some(svg) = self.lids_that_move()
        {
            return svg.into();
        }
        match self.eye {
            Eye::Asleep => include_str!("../icons/gypaete-eye-asleep.svg"),
            Eye::Awake => include_str!("../icons/gypaete-eye.svg"),
            Eye::Working => include_str!("../icons/gypaete-eye-working.svg"),
            Eye::Busy => include_str!("../icons/gypaete-eye-busy.svg"),
            Eye::Attention => include_str!("../icons/gypaete-eye-attention.svg"),
        }
        .into()
    }

    /// The eye while its lids move, as the one next to the name of the
    /// window. `None` for the closed one.
    fn lids_that_move(self) -> Option<String> {
        let open = self.eye.radii()?;
        let closed = f32::from(self.closed) / f32::from(STEPS);
        let seen = gypaete_eye::seen(closed);
        let globes: String = [(GLOBE, open.globe), (IRIS, open.iris), (PUPIL, open.pupil)]
            .into_iter()
            .map(|(color, radius)| {
                format!(
                    "  <circle cx=\"{MIDDLE}\" cy=\"{MIDDLE}\" r=\"{radius}\" \
                     fill=\"#{color:06x}\" fill-opacity=\"{seen:.3}\"/>\n"
                )
            })
            .collect();
        let lid = Lid::open(open.lids, 0.).towards(Lid::CLOSED, closed);
        let [(x0, y0), (x1, y1)] = lid.ends;
        let [(x2, y2), (x3, y3)] = lid.pulls;
        let outside = lid.outside;
        let lids: String = [0, 180]
            .into_iter()
            .map(|turned| {
                format!(
                    "  <path d=\"M{x0:.2} {y0:.2}A{outside:.2} {outside:.2} 0 0 1 {x1:.2} {y1:.2}\
                     C{x2:.2} {y2:.2} {x3:.2} {y3:.2} {x0:.2} {y0:.2}Z\" \
                     transform=\"rotate({turned} {MIDDLE} {MIDDLE})\" fill=\"#{LIDS:06x}\"/>\n"
                )
            })
            .collect();
        Some(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{SIDE}\" height=\"{SIDE}\" \
             viewBox=\"0 0 {SIDE} {SIDE}\">\n{globes}{lids}</svg>\n"
        ))
    }

    fn sides(self) -> &'static [u32] {
        match self.closed {
            0 => &SIDES,
            _ => &MOVING_SIDES,
        }
    }

    /// The drawing as pixels, at each of the sizes it is given at, smallest
    /// first.
    pub(crate) fn pixels(self) -> Vec<Pixels> {
        let Ok(drawing) = usvg::Tree::from_str(&self.svg(), &usvg::Options::default()) else {
            // The drawings are part of the program: the tests draw each.
            log::warn!("the drawing {} cannot be read", self.name());
            return Vec::new();
        };
        self.sides()
            .iter()
            .filter_map(|side| Pixels::of(&drawing, *side))
            .collect()
    }
}

/// Writes the drawings in `directory`, each in a file of its name, for a
/// notification area to find them there.
pub(crate) fn install(directory: &Path) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    for drawing in Drawing::all() {
        let file = directory.join(format!("{}.svg", drawing.name()));
        let svg = drawing.svg();
        // Left alone when it is what it should be: a notification area may
        // be reading it.
        if std::fs::read_to_string(&file).is_ok_and(|there| there == svg) {
            continue;
        }
        std::fs::write(file, svg.as_bytes())?;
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

    fn is_purple([alpha, red, green, blue]: [u8; 4]) -> bool {
        alpha == 255 && (100..180).contains(&red) && green < 60 && (60..110).contains(&blue)
    }

    fn is_dark([alpha, red, green, blue]: [u8; 4]) -> bool {
        alpha == 255 && red < 40 && green < 40 && blue < 40
    }

    #[test]
    fn every_eye_is_drawn_at_every_size() {
        for eye in Drawing::all() {
            let drawn = eye.pixels();
            let sides: Vec<u32> = drawn.iter().map(|pixels| pixels.side).collect();
            assert_eq!(sides, eye.sides(), "{eye:?}");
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
        let largest = |eye: Eye| {
            Drawing::at_rest(eye)
                .pixels()
                .pop()
                .expect("the eye is drawn")
        };

        // Open: a dark pupil in a pale iris, in a red globe, between two
        // lids that go close to the sides: an eye with room around it looks
        // smaller than the icons next to it. Between the lids and the globe
        // is what the panel has there.
        for eye in [Eye::Awake, Eye::Working, Eye::Busy, Eye::Attention] {
            let open = largest(eye);
            assert!(is_dark(open.at(32, 32)), "{eye:?}");
            assert!(is_pale(open.at(41, 32)), "{eye:?}");
            assert!(is_red(open.at(46, 32)), "{eye:?}");
            assert!(is_purple(open.at(28, 2)), "{eye:?}");
            assert!(is_purple(open.at(35, 61)), "{eye:?}");
            assert_eq!(open.at(2, 40)[0], 0, "{eye:?}");
        }

        // The globe grows with what there is to do, and the lids give way.
        let globe = |eye: Eye| {
            let drawn = largest(eye);
            (0..64).filter(|x| is_red(drawn.at(*x, 32))).count()
        };
        let sizes = [Eye::Awake, Eye::Working, Eye::Busy, Eye::Attention].map(globe);
        assert!(sizes.is_sorted_by(|one, next| one < next), "{sizes:?}");

        // Asleep: the lids, and what is between them.
        let asleep = largest(Eye::Asleep);
        assert_eq!(globe(Eye::Asleep), 0);
        assert_eq!(asleep.at(32, 32)[0], 0);
        for y in [12, 52] {
            assert!(is_purple(asleep.at(32, y)), "{:?}", asleep.at(32, y));
        }
    }

    #[test]
    fn the_lids_close_step_by_step() {
        for eye in [Eye::Awake, Eye::Working, Eye::Busy, Eye::Attention] {
            assert_eq!(Drawing::blinking(eye, 0.03), Drawing::at_rest(eye));
            assert_eq!(Drawing::blinking(eye, 1.).closed, STEPS);

            // Each step moves something, and nothing jumps, from the eye at
            // rest to the closed one.
            let differs = |one: &Pixels, other: &Pixels| {
                let pairs = one.argb.iter().zip(&other.argb);
                let sum: u32 = pairs.map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
                f64::from(sum) / 255. / f64::from(one.side * one.side)
            };
            let drawn = |drawing: Drawing| {
                let mut sizes = drawing.pixels().into_iter();
                sizes.find(|size| size.side == 48).expect("it is drawn")
            };
            let steps: Vec<Pixels> = (0..=STEPS)
                .map(|closed| drawn(Drawing { eye, closed }))
                .collect();
            for (step, pair) in steps.windows(2).enumerate() {
                let moved = differs(&pair[0], &pair[1]);
                assert!((0.001..0.5).contains(&moved), "{eye:?} {step}: {moved}");
            }
            let asleep = drawn(Drawing::at_rest(Eye::Asleep));
            let left = differs(&steps[usize::from(STEPS)], &asleep);
            assert!(left < 0.01, "{eye:?}: {left}");
        }
        // The closed eye has nothing to close.
        let asleep = Drawing::at_rest(Eye::Asleep);
        assert_eq!(Drawing::blinking(Eye::Asleep, 1.), asleep);
    }

    #[test]
    fn the_drawings_are_written_where_a_notification_area_looks() {
        let directory = std::env::temp_dir().join(format!("gypaete-eye-{}", std::process::id()));
        install(&directory).expect("the drawings are written");
        for eye in Drawing::all() {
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
