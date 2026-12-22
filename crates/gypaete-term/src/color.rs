//! Colors and the palette used to resolve them.

/// An sRGB color, 8 bits per channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Builds a color from a `0xRRGGBB` value.
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
        }
    }

    /// Moves this color toward `other`; `amount` is 0.0 (unchanged) to 1.0.
    #[must_use]
    pub fn mix(self, other: Rgb, amount: f32) -> Rgb {
        let amount = amount.clamp(0.0, 1.0);
        let channel = |from: u8, to: u8| {
            let value = f32::from(from) + (f32::from(to) - f32::from(from)) * amount;
            value.round() as u8
        };
        Rgb::new(
            channel(self.r, other.r),
            channel(self.g, other.g),
            channel(self.b, other.b),
        )
    }
}

/// The colors a terminal falls back to when the program has not set its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    /// The 16 ANSI colors: 8 normal followed by 8 bright.
    pub ansi: [Rgb; 16],
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            ansi: [
                Rgb::from_hex(0x18_18_18),
                Rgb::from_hex(0xac_42_42),
                Rgb::from_hex(0x90_a9_59),
                Rgb::from_hex(0xf4_bf_75),
                Rgb::from_hex(0x6a_9f_b5),
                Rgb::from_hex(0xaa_75_9f),
                Rgb::from_hex(0x75_b5_aa),
                Rgb::from_hex(0xd8_d8_d8),
                Rgb::from_hex(0x6b_6b_6b),
                Rgb::from_hex(0xc5_55_55),
                Rgb::from_hex(0xaa_c4_74),
                Rgb::from_hex(0xfe_ca_88),
                Rgb::from_hex(0x82_b8_c8),
                Rgb::from_hex(0xc2_8c_b8),
                Rgb::from_hex(0x93_d3_c3),
                Rgb::from_hex(0xf8_f8_f8),
            ],
            foreground: Rgb::from_hex(0xd8_d8_d8),
            background: Rgb::from_hex(0x18_18_18),
            cursor: Rgb::from_hex(0xd8_d8_d8),
        }
    }
}

impl Palette {
    /// Returns the color at `index` in the xterm 256-color table: the 16 ANSI
    /// colors, a 6x6x6 color cube, then a 24-step grey ramp.
    pub fn indexed(&self, index: u8) -> Rgb {
        match index {
            0..=15 => self.ansi[usize::from(index)],
            16..=231 => {
                let index = index - 16;
                let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step };
                Rgb::new(level(index / 36), level((index / 6) % 6), level(index % 6))
            }
            232..=255 => {
                let grey = 8 + 10 * (index - 232);
                Rgb::new(grey, grey, grey)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_splits_channels() {
        assert_eq!(Rgb::from_hex(0x12_34_56), Rgb::new(0x12, 0x34, 0x56));
    }

    #[test]
    fn indexed_follows_the_xterm_table() {
        let palette = Palette::default();
        assert_eq!(palette.indexed(1), palette.ansi[1]);
        assert_eq!(palette.indexed(16), Rgb::new(0, 0, 0));
        assert_eq!(palette.indexed(196), Rgb::new(255, 0, 0));
        assert_eq!(palette.indexed(231), Rgb::new(255, 255, 255));
        assert_eq!(palette.indexed(232), Rgb::new(8, 8, 8));
        assert_eq!(palette.indexed(255), Rgb::new(238, 238, 238));
    }

    #[test]
    fn mix_interpolates() {
        let black = Rgb::new(0, 0, 0);
        let white = Rgb::new(255, 255, 255);
        assert_eq!(black.mix(white, 0.0), black);
        assert_eq!(black.mix(white, 1.0), white);
        assert_eq!(black.mix(white, 0.5), Rgb::new(128, 128, 128));
    }
}
