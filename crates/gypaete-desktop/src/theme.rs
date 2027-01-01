//! What the window looks like: a light theme, which is the one it opens
//! with, and a dark one.
//!
//! Purple says where the user is and what the main action is, gold that an
//! agent waits for them, blue that one works, green that one is done.
//! Nothing else is drawn in those colors, but for the changes of a worktree:
//! there, green is what came and red what went, as everywhere, always with a
//! sign beside it. The tabs of agents have colors too, those their makers
//! gave them: a light one under the name, and a thin edge; the one that is
//! shown is all of the color of its agent, in the place of purple. What
//! starts an agent that was proposed is the one main action that is not
//! purple: it is all of the color of that agent.
//!
//! The theme is one for the application. It is kept in a file, so that the
//! next window opens with it.

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use gpui::{App, FontFeatures, Global, Hsla, Styled};
use gypaete_marble::Stone;
use gypaete_term::{Palette, Rgb};

use crate::terminal_element::to_hsla;
use crate::zoom::Px;

/// The font of everything that is not a terminal.
pub(crate) const TEXT_FONT: &str = "Alegreya Sans";
/// The font of titles: the capitals of Roman inscriptions.
pub(crate) const TITLE_FONT: &str = "Marcellus";
/// How large the title of a page is: what is shown where there is no terminal.
pub(crate) const PAGE_TITLE_SIZE: Px = Px(26.);

/// The words of the application itself are in small capitals: its buttons,
/// its menus, the names of its parts and the few words that say a state. A
/// capital stays one, the small letters become small capitals. What the
/// user, an agent or git wrote is not, nor are sentences, which are read
/// faster as they are: the font has the small capitals, nothing is
/// converted.
pub(crate) fn small_capitals() -> FontFeatures {
    static FEATURES: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("smcp".to_owned(), 1)])));
    FEATURES.clone()
}

/// What says of an element that what it writes are words of the
/// application, or that they are not, inside one that are.
pub(crate) trait Words: Styled + Sized {
    fn ours(self) -> Self {
        self.font_features(small_capitals())
    }

    fn theirs(self) -> Self {
        self.font_features(FontFeatures::default())
    }
}

impl<Element: Styled> Words for Element {}

/// The fonts above, which are part of the program: nothing says that they
/// are installed. Their licenses are next to them.
pub(crate) const TITLE_FONT_FILE: &[u8] = include_bytes!("../fonts/Marcellus-Regular.ttf");
const FONTS: [&[u8]; 4] = [
    include_bytes!("../fonts/AlegreyaSans-Regular.ttf"),
    include_bytes!("../fonts/AlegreyaSans-Bold.ttf"),
    // What the author of a change says, in its review (ADR 0059).
    include_bytes!("../fonts/AlegreyaSans-Italic.ttf"),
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
    /// The topics of a project: what is under the one that is looked at, the
    /// edge of what leads to it, the links between those that are there and
    /// those that are missing, and the edges of the other cards.
    pub(crate) chosen: Hsla,
    pub(crate) lit: Hsla,
    pub(crate) link: Hsla,
    pub(crate) open_link: Hsla,
    pub(crate) working_line: Hsla,
    pub(crate) quiet_line: Hsla,
    /// What works, is done or failed, on the tint of an agent.
    working_on_tint: Hsla,
    done_on_tint: Hsla,
    failed_on_tint: Hsla,
    codex: Hsla,
    /// What is written on the color of Codex.
    on_codex: Hsla,
}

/// What is written on the colors of the other agents, in both themes.
const ON_AGENT: u32 = 0x001b_1116;

/// How much of the color of an agent is in what is under the name of its tab.
const TINT: f32 = 0.18;

/// What the tab of an agent is drawn with, besides its state, and the button
/// that starts one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AgentColors {
    /// Laid on the stone, under the name.
    pub(crate) tint: Hsla,
    /// The edge of the tab, from its top to its bottom.
    pub(crate) edge: [Hsla; 3],
    /// Its color itself, and what is written on it.
    pub(crate) full: Hsla,
    pub(crate) on_full: Hsla,
}

impl Colors {
    /// The colors of an agent, by its name; none for another program.
    ///
    /// - Claude Code: the orange of the brand guidelines Anthropic publishes
    ///   (`brand-guidelines`, in its repository `skills`).
    /// - Mistral Vibe: the orange of the logos on <https://mistral.ai/brand>.
    ///   It has the hue of the one before: the bands of the logo, from yellow
    ///   to red, tell them apart.
    /// - Codex: its logo is black or white, but the style guide of its
    ///   terminal interface keeps magenta for it. It is the one terminals
    ///   have here.
    /// - `OpenCode`: its brand has only greys, which it keeps for its logo.
    ///   This one is ours.
    pub(crate) fn agent(&self, name: &str) -> Option<AgentColors> {
        let hex = |value| to_hsla(Rgb::from_hex(value));
        let (color, edge) = match name {
            "claude" => (hex(0xd9_77_57), None),
            "codex" => (self.codex, None),
            "opencode" => (hex(0x80_80_80), None),
            "vibe" => (
                hex(0xfa_50_0f),
                Some([0xff_af_01, 0xfa_50_0f, 0xe6_13_00].map(hex)),
            ),
            _ => return None,
        };
        Some(AgentColors {
            tint: color.alpha(TINT),
            edge: edge.unwrap_or([color; 3]),
            full: color,
            on_full: if name == "codex" {
                self.on_codex
            } else {
                hex(ON_AGENT)
            },
        })
    }

    /// The same colors for what is written on the tint of an agent, which is
    /// darker than the marble.
    pub(crate) fn on_tint(self) -> Self {
        Self {
            working: self.working_on_tint,
            done: self.done_on_tint,
            failed: self.failed_on_tint,
            ..self
        }
    }

    /// The same colors for what is drawn on the color of an agent itself,
    /// as the tab that is shown is: its mark is in the ink of that color,
    /// even the eye of one that waits, which its shape tells.
    pub(crate) fn on_full(self, agent: &AgentColors) -> Self {
        Self {
            on_accent: agent.on_full,
            gold: agent.on_full,
            ..self
        }
    }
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
                chosen: hex(0xf6_e3_e8),
                lit: hex(0x7a_1e_40),
                link: hex(0xb0_74_89),
                open_link: hex(0xb3_9a_a3),
                working_line: hex(0x7f_9a_ba),
                quiet_line: hex(0xc9_b9_be),
                working_on_tint: hex(0x2b_4d_76),
                done_on_tint: hex(0x26_5a_48),
                failed_on_tint: hex(0x8f_25_22),
                codex: to_hsla(self.palette().ansi[5]),
                on_codex: hex(0xfd_f4_ef),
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
                chosen: hex(0x4a_22_35),
                lit: hex(0xff_d9_e3),
                link: hex(0xa5_64_7c),
                open_link: hex(0x7a_57_68),
                working_line: hex(0x5d_7d_a3),
                quiet_line: hex(0x4d_37_42),
                working_on_tint: hex(0x8f_b2_dc),
                done_on_tint: hex(0x82_bf_a8),
                failed_on_tint: hex(0xe5_8a_80),
                codex: to_hsla(self.palette().ansi[5]),
                on_codex: hex(ON_AGENT),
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
                ("text chosen", colors.text, colors.chosen),
                ("dim chosen", colors.dim, colors.chosen),
                ("working chosen", colors.working, colors.chosen),
                ("done chosen", colors.done, colors.chosen),
                ("gold chosen", colors.gold_text, colors.chosen),
                ("what leads", colors.title_on_stone, colors.background),
                ("what leads raised", colors.title_on_stone, colors.raised),
            ] {
                let contrast = contrast(text, under);
                assert!(contrast >= 4.5, "{what} in {theme:?}: {contrast}");
            }
        }
    }

    #[test]
    fn what_is_written_on_the_tint_of_an_agent_can_be_read() {
        for theme in [Theme::Light, Theme::Dark] {
            let (colors, stone) = (theme.colors(), theme.stone());
            let on_tint = colors.on_tint();
            for agent in ["claude", "codex", "opencode", "vibe"] {
                let of_agent = colors.agent(agent).expect("it is known");
                let on_full = contrast(of_agent.on_full, of_agent.full);
                assert!(on_full >= 4.5, "on {agent} in {theme:?}: {on_full}");
                let tint = of_agent.tint;
                for stone in [stone.clear, stone.cloudy] {
                    let under = Hsla::from(to_hsla(stone).to_rgb().blend(tint.to_rgb()));
                    for (what, text) in [
                        ("text", colors.text),
                        ("dim", colors.dim_on_stone),
                        ("working", on_tint.working),
                        ("done", on_tint.done),
                        ("failed", on_tint.failed),
                    ] {
                        let contrast = contrast(text, under);
                        assert!(
                            contrast >= 4.5,
                            "{what} on {agent} in {theme:?}: {contrast}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn agents_have_colors_and_other_programs_have_none() {
        let colors = Theme::Light.colors();
        let of = |name| colors.agent(name).expect("it is known");
        // The two oranges are told apart by the edge.
        assert_ne!(of("claude").edge, of("vibe").edge);
        for name in ["", "sh", "Claude"] {
            assert_eq!(colors.agent(name), None);
        }
    }
}
