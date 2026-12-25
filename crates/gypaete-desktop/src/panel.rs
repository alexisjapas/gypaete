//! How wide the list is: a width of its own until the user gives it one, by
//! dragging its edge, and as narrow as the marks of its places when it is
//! folded.
//!
//! It is one for the application, as the theme is, and is kept in a file:
//! the next window opens with the list as it was left.

use std::io;
use std::path::{Path, PathBuf};

use gpui::{App, Global, Pixels, px};

use crate::workspace::name_width;

/// How wide the list is when it is folded: enough for two worktrees next to
/// each other, beside the name of their repository.
pub(crate) const FOLDED: Pixels = px(76.);
/// The least the edge of the list can be dragged to while it has its words:
/// what the name needs when nothing waits, so that it is always there.
fn least() -> Pixels {
    name_width(false).ceil()
}
/// Dragged nearer to the side of the window than this, the list folds.
const FOLDS_UNDER: Pixels = px(120.);

/// How wide the list is in a window of this width when nobody chose: wide
/// enough for what an agent waits for to be read without opening its
/// session, and never at the expense of the terminal.
fn standard(window: Pixels) -> Pixels {
    (window * 0.28).clamp(px(200.), px(292.)).round()
}

/// The most of a window the list can have.
fn most(window: Pixels) -> Pixels {
    (window * 0.6).max(standard(window)).round()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Panel {
    /// The list only has the marks of its places, to leave its room to the
    /// terminals.
    pub(crate) folded: bool,
    /// The width the user gave it, for when it is not folded. `None` for
    /// the standard one.
    asked: Option<Pixels>,
}

impl Panel {
    /// How wide the list is in a window of this width. A smaller window
    /// makes it give way, and it has what was asked again in a larger one.
    pub(crate) fn width(self, window: Pixels) -> Pixels {
        match self.asked {
            _ if self.folded => FOLDED,
            Some(asked) => asked.clamp(least(), most(window)),
            None => standard(window),
        }
    }

    /// Follows the pointer, which has its edge at `at`.
    pub(crate) fn drag(&mut self, at: Pixels, window: Pixels) {
        self.folded = at < FOLDS_UNDER;
        if !self.folded {
            self.asked = Some(at.clamp(least(), most(window)).round());
        }
    }

    /// Makes the list as wide as what is written in it, which is `words`;
    /// asked again when it is, gives it back its standard width.
    pub(crate) fn fit(&mut self, words: Pixels, window: Pixels) {
        let fits = words.clamp(least(), most(window)).ceil();
        let does = !self.folded && (self.width(window) - fits).abs() < px(1.);
        self.folded = false;
        self.asked = (!does).then_some(fits);
    }

    fn from_words(words: &str) -> Self {
        let mut panel = Self::default();
        for word in words.split_whitespace() {
            if word == "folded" {
                panel.folded = true;
            } else if let Ok(width) = word.parse::<u16>() {
                panel.asked = Some(px(width.into()));
            }
        }
        panel
    }

    fn in_words(self) -> String {
        let width = self
            .asked
            .map(|asked| format!("{}", asked.as_f32().round()));
        let folded = self.folded.then(|| "folded".to_owned());
        let words: Vec<String> = width.into_iter().chain(folded).collect();
        words.join(" ") + "\n"
    }

    fn write(self, file: &Path) -> io::Result<()> {
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory)?;
        }
        std::fs::write(file, self.in_words())
    }

    /// Keeps the list as it is for the next window.
    pub(crate) fn keep(self, cx: &App) {
        if let Some(Kept(file)) = cx.try_global::<Kept>()
            && let Err(error) = self.write(file)
        {
            log::warn!(
                "the width of the list cannot be kept in {}: {error}",
                file.display()
            );
        }
    }

    /// The list as it was left. A file that cannot be read is no reason not
    /// to open a window.
    pub(crate) fn kept(cx: &App) -> Self {
        cx.try_global::<Kept>()
            .and_then(|kept| std::fs::read_to_string(&kept.0).ok())
            .map(|words| Self::from_words(&words))
            .unwrap_or_default()
    }
}

/// Where the width of the list is kept. Nowhere until this is set.
struct Kept(PathBuf);

impl Global for Kept {}

pub(crate) fn install(file: PathBuf, cx: &mut App) {
    cx.set_global(Kept(file));
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Pixels = px(1240.);

    #[test]
    fn the_list_gives_way_to_the_terminal_in_a_narrow_window() {
        assert_eq!(standard(px(480.)), px(200.));
        assert_eq!(standard(px(900.)), px(252.));
        assert_eq!(standard(px(1240.)), px(292.));
        assert_eq!(standard(px(3840.)), px(292.));
        // One that was made wide gives way too, and is wide again later.
        let mut panel = Panel::default();
        panel.drag(px(600.), WINDOW);
        assert_eq!(panel.width(WINDOW), px(600.));
        assert_eq!(panel.width(px(500.)), px(300.));
        assert_eq!(panel.width(WINDOW), px(600.));
    }

    #[test]
    fn the_name_fits_at_the_least_width() {
        assert!(name_width(false) <= least());
        assert!(least() - name_width(false) < px(1.));
        let mut panel = Panel::default();
        panel.drag(least() - px(1.), WINDOW);
        assert!(!panel.folded && panel.width(WINDOW) >= name_width(false));
    }

    #[test]
    fn the_edge_is_dragged_and_folds_the_list_near_the_side() {
        let mut panel = Panel::default();
        panel.drag(px(341.4), WINDOW);
        assert_eq!(panel.width(WINDOW), px(341.));
        // It stops where the words would no longer fit, then folds.
        panel.drag(px(150.), WINDOW);
        assert_eq!((panel.folded, panel.width(WINDOW)), (false, least()));
        panel.drag(px(60.), WINDOW);
        assert_eq!((panel.folded, panel.width(WINDOW)), (true, FOLDED));
        // And unfolds when it is dragged back.
        panel.drag(px(260.), WINDOW);
        assert_eq!((panel.folded, panel.width(WINDOW)), (false, px(260.)));
        panel.drag(px(5000.), WINDOW);
        assert_eq!(panel.width(WINDOW), px(744.));
    }

    #[test]
    fn two_clicks_fit_the_words_and_two_more_give_the_standard_width() {
        let mut panel = Panel::default();
        panel.fit(px(410.2), WINDOW);
        assert_eq!(panel.width(WINDOW), px(411.));
        panel.fit(px(410.2), WINDOW);
        assert_eq!(panel, Panel::default());
        // Words that are longer than there is room for have what there is.
        panel.fit(px(2000.), WINDOW);
        assert_eq!(panel.width(WINDOW), px(744.));
        panel.fit(px(2000.), WINDOW);
        assert_eq!(panel, Panel::default());
        // A folded list is unfolded by it.
        panel.folded = true;
        panel.fit(px(300.), WINDOW);
        assert_eq!((panel.folded, panel.width(WINDOW)), (false, px(300.)));
    }

    #[test]
    fn the_width_is_kept_in_a_file() {
        for (folded, asked) in [
            (false, None),
            (true, None),
            (false, Some(px(333.))),
            (true, Some(px(333.))),
        ] {
            let panel = Panel { folded, asked };
            assert_eq!(Panel::from_words(&panel.in_words()), panel);
        }
        assert_eq!(Panel::from_words("wide -3 1e9 NaN"), Panel::default());
    }
}
