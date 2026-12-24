//! What the window looks like: a light theme, which is the one it opens
//! with, and a dark one.
//!
//! Purple says where the user is and what the main action is, gold that an
//! agent waits for them, blue that one works, green that one is done.
//! Nothing else is drawn in those colors, but for the changes of a worktree:
//! there, green is what came and red what went, as everywhere, always with a
//! sign beside it.
//!
//! The theme is one for the application. It is kept in a file, so that the
//! next window opens with it.

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use gpui::{App, Global, Hsla, Pixels, px};
use gypaete_marble::Stone;
use gypaete_term::{Palette, Rgb};

use crate::terminal_element::to_hsla;

/// The font of everything that is not a terminal.
pub(crate) const TEXT_FONT: &str = "Alegreya Sans";
/// The font of titles: the capitals of Roman inscriptions.
pub(crate) const TITLE_FONT: &str = "Marcellus";
/// How large the title of a page is: what is shown where there is no terminal.
pub(crate) const PAGE_TITLE_SIZE: Pixels = px(26.);

/// The fonts above, which are part of the program: nothing says that they
/// are installed. Their licenses are next to them.
pub(crate) const TITLE_FONT_FILE: &[u8] = include_bytes!("../fonts/Marcellus-Regular.ttf");
const FONTS: [&[u8]; 3] = [
    include_bytes!("../fonts/AlegreyaSans-Regular.ttf"),
    include_bytes!("../fonts/AlegreyaSans-Bold.ttf"),
    TITLE_FONT_FILE,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Theme {
    /// Ink on marble.
    #[default]
    Light,
    /// Pale ink on porphyry.
    Dark,
}

/// The colors of a theme.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Colors {
    pub(crate) background: Hsla,
    /// What is laid on the background: headers, menus, questions.
    pub(crate) raised: Hsla,
    pub(crate) text: Hsla,
    /// What is said besides, on the background.
    pub(crate) dim: Hsla,
    pub(crate) line: Hsla,
    pub(crate) accent: Hsla,
    pub(crate) on_accent: Hsla,
    /// What is said besides, on the accent.
    pub(crate) dim_on_accent: Hsla,
    /// What goes over the window while it asks something.
    pub(crate) veil: Hsla,
    pub(crate) gold: Hsla,
    pub(crate) on_gold: Hsla,
    /// Text about something that waits, on `wash`.
    pub(crate) gold_text: Hsla,
    pub(crate) wash: Hsla,
    pub(crate) wash_line: Hsla,
    pub(crate) working: Hsla,
    pub(crate) done: Hsla,
    pub(crate) failed: Hsla,
    /// What is said of lines that came, or went, and what is under them.
    pub(crate) added: Hsla,
    pub(crate) added_wash: Hsla,
    pub(crate) removed: Hsla,
    pub(crate) removed_wash: Hsla,
    /// What is written on the marble itself, which is not as even as the
    /// background: titles, and what is said besides.
    pub(crate) title_on_stone: Hsla,
    pub(crate) dim_on_stone: Hsla,
    pub(crate) line_on_stone: Hsla,
}

impl Theme {
    pub(crate) fn other(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    /// The colors terminals are drawn with.
    pub(crate) fn palette(self) -> Palette {
        match self {
            Self::Light => Palette::marble(),
            Self::Dark => Palette::porphyry(),
        }
    }

    pub(crate) fn stone(self) -> Stone {
        match self {
            Self::Light => Stone::MARBLE,
            Self::Dark => Stone::PORPHYRY,
        }
    }

    pub(crate) fn colors(self) -> Colors {
        let hex = |value| to_hsla(Rgb::from_hex(value));
        match self {
            Self::Light => Colors {
                background: hex(0xfa_f7_f4),
                raised: hex(0xff_fd_fb),
                text: hex(0x2b_1a_21),
                dim: hex(0x6b_58_60),
                line: hex(0xdc_d2_cd),
                accent: hex(0x7a_1e_40),
                on_accent: hex(0xfd_f4_ef),
                dim_on_accent: hex(0xeb_ca_d1),
                veil: hex(0x2b_1a_21).alpha(0.32),
                gold: hex(0xc2_95_3f),
                on_gold: hex(0x2b_1a_21),
                gold_text: hex(0x6b_4d_0c),
                wash: hex(0xf3_e7_cc),
                wash_line: hex(0xdd_bf_7c),
                working: hex(0x35_5c_8a),
                done: hex(0x35_70_5f),
                failed: hex(0xa3_31_2e),
                added: hex(0x2a_63_4f),
                added_wash: hex(0xe2_ee_e4),
                removed: hex(0x9a_2b_29),
                removed_wash: hex(0xf8_e2_dd),
                title_on_stone: hex(0x7a_1e_40),
                dim_on_stone: hex(0x4a_38_41),
                line_on_stone: hex(0xcf_c2_bd),
            },
            Self::Dark => Colors {
                background: hex(0x1b1116),
                raised: hex(0x28_1a_21),
                text: hex(0xef_e4_dd),
                dim: hex(0xad_9a_a1),
                line: hex(0x41_2d_37),
                accent: hex(0x8c_2a_50),
                on_accent: hex(0xff_f3_ee),
                dim_on_accent: hex(0xf0_cc_d6),
                veil: hex(0x0a_05_08).alpha(0.6),
                gold: hex(0xd9_b1_62),
                on_gold: hex(0x2b_1a_21),
                gold_text: hex(0xe2_be_76),
                wash: hex(0x38_29_1d),
                wash_line: hex(0x6e_55_30),
                working: hex(0x8f_b2_dc),
                done: hex(0x82_bf_a8),
                failed: hex(0xe5_8a_80),
                added: hex(0x82_bf_a8),
                added_wash: hex(0x19_2b_25),
                removed: hex(0xe8_94_8a),
                removed_wash: hex(0x3b_1b_20),
                title_on_stone: hex(0xe3_a3_b6),
                dim_on_stone: hex(0xd9_cb_d0),
                line_on_stone: hex(0x4a_34_3f),
            },
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The theme a file names. One that cannot be read, or that names none,
    /// is no reason not to open a window.
    fn read(file: &Path) -> Self {
        match std::fs::read_to_string(file) {
            Ok(name) if name.trim() == Self::Dark.name() => Self::Dark,
            _ => Self::Light,
        }
    }

    fn write(self, file: &Path) -> io::Result<()> {
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory)?;
        }
        std::fs::write(file, format!("{}\n", self.name()))
    }
}

/// The theme of the application, and where it is kept.
struct Chosen {
    theme: Theme,
    file: Option<PathBuf>,
}

impl Global for Chosen {}

/// Makes the fonts of the window known, and takes the theme that is kept in
/// `file`. Without a file, the choice lasts as long as the application.
pub(crate) fn install(file: Option<PathBuf>, cx: &mut App) {
    let fonts = FONTS.into_iter().map(Cow::Borrowed).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        log::warn!("the fonts of the window cannot be used: {error:#}");
    }
    let theme = file.as_deref().map(Theme::read).unwrap_or_default();
    cx.set_global(Chosen { theme, file });
}

/// The theme everything is drawn with.
pub(crate) fn current(cx: &App) -> Theme {
    cx.try_global::<Chosen>()
        .map(|chosen| chosen.theme)
        .unwrap_or_default()
}

/// Goes to the other theme, and keeps it for the next window.
pub(crate) fn switch(cx: &mut App) -> Theme {
    let theme = current(cx).other();
    let file = cx
        .try_global::<Chosen>()
        .and_then(|chosen| chosen.file.clone());
    if let Some(file) = &file
        && let Err(error) = theme.write(file)
    {
        log::warn!("the theme cannot be kept in {}: {error}", file.display());
    }
    cx.set_global(Chosen { theme, file });
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_is_kept_in_a_file() {
        let directory = std::env::temp_dir().join(format!("gypaete-theme-{}", std::process::id()));
        let file = directory.join("data").join("theme");
        // Nothing was chosen yet.
        assert_eq!(Theme::read(&file), Theme::Light);
        for theme in [Theme::Dark, Theme::Light, Theme::Dark] {
            theme.write(&file).expect("the theme is written");
            assert_eq!(Theme::read(&file), theme);
        }
        std::fs::write(&file, "mauve").expect("write");
        assert_eq!(Theme::read(&file), Theme::Light);
        std::fs::remove_dir_all(&directory).expect("remove the directory");
    }

    /// How far apart two colors are, as WCAG defines it: 4.5 is what it
    /// asks for between a text and what is under it.
    fn contrast(one: Hsla, other: Hsla) -> f32 {
        let luminance = |color: Hsla| {
            let color = color.to_rgb();
            let linear = |value: f32| {
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        };
        let (one, other) = (luminance(one) + 0.05, luminance(other) + 0.05);
        (one / other).max(other / one)
    }

    #[test]
    fn what_is_written_can_be_read_in_both_themes() {
        for theme in [Theme::Light, Theme::Dark] {
            let colors = theme.colors();
            for (what, text, under) in [
                ("text", colors.text, colors.background),
                ("text raised", colors.text, colors.raised),
                ("dim", colors.dim, colors.background),
                ("dim raised", colors.dim, colors.raised),
                ("accent", colors.on_accent, colors.accent),
                ("dim on accent", colors.dim_on_accent, colors.accent),
                ("gold", colors.on_gold, colors.gold),
                ("wash", colors.gold_text, colors.wash),
                ("text on wash", colors.text, colors.wash),
                ("gold raised", colors.gold_text, colors.raised),
                ("working", colors.working, colors.raised),
                ("done", colors.done, colors.raised),
                ("failed", colors.failed, colors.raised),
                ("added", colors.added, colors.raised),
                ("added below", colors.added, colors.background),
                ("added on its wash", colors.added, colors.added_wash),
                ("text that came", colors.text, colors.added_wash),
                ("removed", colors.removed, colors.raised),
                ("removed below", colors.removed, colors.background),
                ("removed on its wash", colors.removed, colors.removed_wash),
                ("text that went", colors.text, colors.removed_wash),
            ] {
                let contrast = contrast(text, under);
                assert!(contrast >= 4.5, "{what} in {theme:?}: {contrast}");
            }
        }
    }
}
