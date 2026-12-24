//! What the other programs have to know of the settings of the window.
//!
//! The window writes them, a word and its value on each line, and reads all
//! of them. The rest is its own.

use std::path::PathBuf;

use crate::data_dir_from_env;

/// The file the window keeps its settings in.
pub fn settings_file() -> PathBuf {
    data_dir_from_env().join("settings")
}

/// Whether what goes on may be shown by something that moves, for the
/// settings that `words` are. It may, unless the user said otherwise.
pub fn animations_in(words: &str) -> bool {
    !words.lines().any(|line| line == "animations off")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_move_unless_the_user_said_otherwise() {
        assert!(animations_in(""));
        assert!(animations_in("frame own\nanimations on\n"));
        assert!(animations_in("animations perhaps\n"));
        assert!(!animations_in("frame own\nanimations off\n"));
    }
}
