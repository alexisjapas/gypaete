//! What the user can choose of the window itself: who draws what is around
//! it, whether anything moves in it, whether it has the remotes asked, and
//! how large what is read in it is.
//!
//! The settings are those of the application, as the theme is, and are kept
//! in a file: one word and its value on each line. A line that is not
//! understood, as one a later version wrote, says nothing.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use gpui::{App, Global, WindowDecorations};
use gypaete_client::animations_in;

use crate::zoom::Zoom;

/// What is around the window, and what closes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Frame {
    /// What the desktop puts around every window: a title and its buttons.
    #[default]
    Desktop,
    /// No title, and buttons drawn by Gypaete at the end of the tabs.
    Own,
    /// No title and no button: the desktop has keys to close a window.
    Bare,
}

impl Frame {
    pub(crate) const ALL: [Self; 3] = [Self::Desktop, Self::Own, Self::Bare];

    fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Own => "own",
            Self::Bare => "bare",
        }
    }

    /// What to ask the desktop for.
    pub(crate) fn decorations(self) -> WindowDecorations {
        match self {
            Self::Desktop => WindowDecorations::Server,
            Self::Own | Self::Bare => WindowDecorations::Client,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) frame: Frame,
    /// Whether what goes on is shown by something that moves.
    pub(crate) animations: bool,
    /// Whether the remotes of the repositories are asked now and then what
    /// they have.
    pub(crate) fetches: bool,
    /// Whether the agents that can are started without their terminal, as
    /// conversations that the window draws (ADR 0072). Kept as its contrary:
    /// 0.3.0 wrote `conversations off` whether that was chosen or not.
    pub(crate) conversations: bool,
    /// The model that writes what is said (ADR 0069): without one, nothing is
    /// dictated.
    pub(crate) dictation: Option<String>,
    /// The language one speaks, or `any`; that of the desktop until another
    /// one is chosen.
    pub(crate) dictation_language: Option<String>,
    /// The computers where the user was told that nothing looks for what
    /// should not leave them: it is only said once for each. This one has an
    /// empty name.
    pub(crate) knows_no_scanner: BTreeSet<String>,
    /// How large what is read is.
    pub(crate) zoom: Zoom,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            frame: Frame::default(),
            animations: true,
            fetches: true,
            dictation: None,
            dictation_language: None,
            conversations: true,
            knows_no_scanner: BTreeSet::new(),
            zoom: Zoom::default(),
        }
    }
}

impl Settings {
    fn from_words(words: &str) -> Self {
        let mut settings = Self {
            animations: animations_in(words),
            ..Self::default()
        };
        for line in words.lines() {
            match line.split_once(' ') {
                Some(("frame", name)) => {
                    let named = Frame::ALL.into_iter().find(|frame| frame.name() == name);
                    settings.frame = named.unwrap_or_default();
                }
                Some(("fetches", value)) => settings.fetches = value != "off",
                Some(("dictation", model)) => settings.dictation = Some(model.to_owned()),
                Some(("dictation-language", code)) => {
                    settings.dictation_language = Some(code.to_owned());
                }
                Some(("agents-in-terminal", value)) => settings.conversations = value != "on",
                Some(("knows-no-scanner", computer)) => {
                    settings.knows_no_scanner.insert(computer.to_owned());
                }
                Some(("zoom", percent)) => {
                    if let Ok(percent) = percent.parse() {
                        settings.zoom = Zoom::percent(percent);
                    }
                }
                _ => {}
            }
        }
        settings
    }

    fn in_words(&self) -> String {
        let word = |is_on| if is_on { "on" } else { "off" };
        let mut words = format!(
            "frame {}\nanimations {}\nfetches {}\nagents-in-terminal {}\nzoom {}\n",
            self.frame.name(),
            word(self.animations),
            word(self.fetches),
            word(!self.conversations),
            self.zoom.in_percent()
        );
        let dictation = [
            ("dictation", &self.dictation),
            ("dictation-language", &self.dictation_language),
        ];
        for (name, chosen) in dictation {
            if let Some(chosen) = chosen {
                words.push_str(&format!("{name} {chosen}\n"));
            }
        }
        for computer in &self.knows_no_scanner {
            words.push_str(&format!("knows-no-scanner {computer}\n"));
        }
        words
    }

    fn write(&self, file: &Path) -> io::Result<()> {
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory)?;
        }
        std::fs::write(file, self.in_words())
    }
}

/// The settings of the application, and where they are kept.
struct Chosen {
    settings: Settings,
    file: Option<PathBuf>,
}

impl Global for Chosen {}

/// Takes the settings that are kept in `file`. Without a file, a choice
/// lasts as long as the application.
pub(crate) fn install(file: Option<PathBuf>, cx: &mut App) {
    let settings = file
        .as_deref()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|words| Settings::from_words(&words))
        .unwrap_or_default();
    cx.set_global(Chosen { settings, file });
}

pub(crate) fn current(cx: &App) -> Settings {
    cx.try_global::<Chosen>()
        .map(|chosen| chosen.settings.clone())
        .unwrap_or_default()
}

/// Makes a choice, and keeps it for the next window.
pub(crate) fn change(change: impl FnOnce(&mut Settings), cx: &mut App) -> Settings {
    let mut settings = current(cx);
    change(&mut settings);
    let file = cx
        .try_global::<Chosen>()
        .and_then(|chosen| chosen.file.clone());
    if let Some(file) = &file
        && let Err(error) = settings.write(file)
    {
        log::warn!("the settings cannot be kept in {}: {error}", file.display());
    }
    let kept = settings.clone();
    cx.set_global(Chosen { settings, file });
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_kept_in_words() {
        for frame in Frame::ALL {
            for (animations, fetches) in [(true, false), (false, true)] {
                let settings = Settings {
                    frame,
                    animations,
                    fetches,
                    conversations: animations,
                    dictation: animations.then(|| "qwen3".to_owned()),
                    dictation_language: fetches.then(|| "fr".to_owned()),
                    knows_no_scanner: ["", "loft"].map(str::to_owned).into(),
                    zoom: Zoom::percent(125),
                };
                assert_eq!(Settings::from_words(&settings.in_words()), settings);
            }
        }
        // Nothing chosen, and what this version does not know.
        assert_eq!(Settings::from_words(""), Settings::default());
        assert_eq!(
            Settings::from_words("frame round\nsounds loud\nanimations off\nzoom large\n"),
            Settings {
                animations: false,
                ..Settings::default()
            }
        );
        // What 0.3.0 wrote without being asked.
        assert!(Settings::from_words("conversations off\n").conversations);
        assert_eq!(Settings::from_words("zoom 1000\n").zoom, Zoom::percent(300));
    }
}
