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
    /// Colors for a light terminal: ink on off-white marble. Each color
    /// that text is printed in stays readable on the background.
    pub const fn marble() -> Self {
        Self {
            ansi: [
                Rgb::from_hex(0x2b_1a_21),
                Rgb::from_hex(0xa3_31_2e),
                Rgb::from_hex(0x3e_6e_3a),
                Rgb::from_hex(0x7f_5a_0c),
                Rgb::from_hex(0x35_5c_8a),
                Rgb::from_hex(0x8a_2f_5e),
                Rgb::from_hex(0x2b_6c_72),
                Rgb::from_hex(0x6b_58_60),
                Rgb::from_hex(0x7a_67_6e),
                Rgb::from_hex(0xb8_3a_35),
                Rgb::from_hex(0x48_78_3f),
                Rgb::from_hex(0x8a_62_0e),
                Rgb::from_hex(0x41_6b_a0),
                Rgb::from_hex(0xa2_3f_72),
                Rgb::from_hex(0x2f_75_7e),
                Rgb::from_hex(0x2b_1a_21),
            ],
            foreground: Rgb::from_hex(0x2b_1a_21),
            background: Rgb::from_hex(0xfa_f7_f4),
            cursor: Rgb::from_hex(0x7a_1e_40),
        }
    }

    /// Colors for a dark terminal: pale ink on porphyry, the dark purple
    /// stone.
    pub const fn porphyry() -> Self {
        Self {
            ansi: [
                Rgb::from_hex(0x4a_35_40),
                Rgb::from_hex(0xe0_78_6f),
                Rgb::from_hex(0x9d_bf_7e),
                Rgb::from_hex(0xe2_be_76),
                Rgb::from_hex(0x8f_b2_dc),
                Rgb::from_hex(0xd5_8b_ae),
                Rgb::from_hex(0x86_c2_be),
                Rgb::from_hex(0xe6_da_d4),
                Rgb::from_hex(0x9a_86_8e),
                Rgb::from_hex(0xf0_95_8c),
                Rgb::from_hex(0xb4_d2_96),
                Rgb::from_hex(0xf0_d1_93),
                Rgb::from_hex(0xab_c8_ea),
                Rgb::from_hex(0xe6_a7_c4),
                Rgb::from_hex(0xa2_d6_d2),
                Rgb::from_hex(0xff_f6_f0),
            ],
            foreground: Rgb::from_hex(0xef_e4_dd),
            background: Rgb::from_hex(0x1b1116),
            cursor: Rgb::from_hex(0xef_e4_dd),
        }
    }

    /// Whether text is lighter than what is under it, which is what a
    /// program means when it asks whether a terminal is dark.
    pub fn is_dark(&self) -> bool {
        let lightness = |color: Rgb| {
            299 * u32::from(color.r) + 587 * u32::from(color.g) + 114 * u32::from(color.b)
        };
        lightness(self.background) < lightness(self.foreground)
    }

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

    /// How far apart two colors are in lightness, as WCAG measures it.
    fn contrast(one: Rgb, other: Rgb) -> f32 {
        let luminance = |color: Rgb| {
            let linear = |channel: u8| {
                let value = f32::from(channel) / 255.;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        };
        let (one, other) = (luminance(one), luminance(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    #[test]
    fn text_is_readable_in_every_color_of_a_theme() {
        for (name, palette) in [
            ("marble", Palette::marble()),
            ("porphyry", Palette::porphyry()),
        ] {
            assert!(contrast(palette.foreground, palette.background) > 7.);
            for (index, color) in palette.ansi.into_iter().enumerate() {
                // Black on a dark terminal is for backgrounds.
                if name == "porphyry" && index == 0 {
                    continue;
                }
                let contrast = contrast(color, palette.background);
                assert!(contrast >= 4.5, "{name}, color {index}: {contrast}");
            }
        }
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
    fn a_palette_is_dark_or_light() {
        assert!(Palette::default().is_dark());
        assert!(Palette::porphyry().is_dark());
        assert!(!Palette::marble().is_dark());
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
