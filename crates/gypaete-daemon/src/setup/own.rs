//! What a project is given on this computer only: the files of `.gypaete/`
//! that the user keeps out of it, in `projects/<name>/` of the data
//! directory. What the project has itself comes first.
//!
//! They come from a worktree where an agent wrote them, and are kept once
//! the user saw what they hold: some of them are run.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use gypaete_proto::ErrorReply;

use super::facts::Facts;
use super::kept::{LOCK_NAME, directory};
use super::look::{Found, Root};
use super::requests;
use crate::areas::AREAS_FILE;
use crate::combine::CHECK_SCRIPT;
use crate::files;
use crate::repositories::{REVIEW_RULES, Repositories, SETUP_SCRIPT, TEARDOWN_SCRIPT, failed};

/// The most of a file that is kept this way: all of it is shown before.
const MOST: usize = 32 << 10;

/// The files of a line that can be kept so; none for the other lines.
pub(super) fn files_of(key: &str) -> &'static [&'static str] {
    match key {
        "prepare" => &[SETUP_SCRIPT, TEARDOWN_SCRIPT],
        "check" => &[CHECK_SCRIPT],
        "review" => &[REVIEW_RULES],
        "areas" => &[AREAS_FILE],
        _ => &[],
    }
}

fn is_run(name: &str) -> bool {
    [SETUP_SCRIPT, TEARDOWN_SCRIPT, CHECK_SCRIPT].contains(&name)
}

/// What a file of the project is called where it is kept.
fn name_here(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// A file with all that it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Whole {
    pub(super) name: &'static str,
    pub(super) text: String,
}

/// What can be shown as it is: nothing in it is out of sight, or turns what
/// is around it.
fn can_be_shown(text: &str) -> bool {
    let is_hidden = |letter: char| {
        letter.is_control() && !matches!(letter, '\n' | '\t')
            || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}')
            || matches!(letter, '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fffd}')
    };
    text.len() <= MOST && !text.trim().is_empty() && !text.contains(is_hidden)
}

/// The files of a line that are kept here, by what the project calls them.
pub(super) fn kept(data_dir: &Path, repository: &str, key: &str) -> Vec<Whole> {
    let Ok(root) = Root::new(&directory(data_dir, repository)) else {
        return Vec::new();
    };
    let read = |name: &'static str| match root.text(name_here(name), MOST) {
        Found::There(text) => Some(Whole { name, text }),
        _ => None,
    };
    files_of(key).iter().copied().filter_map(read).collect()
}

/// The files of a line that wait in the worktree made for it, which can be
/// kept here instead of being merged.
pub(super) fn written(worktree: &Path, key: &str) -> Vec<Whole> {
    let Ok(root) = Root::new(worktree) else {
        return Vec::new();
    };
    let mut whole = Vec::new();
    for name in files_of(key) {
        match root.text(name, MOST + 1) {
            Found::There(text) if can_be_shown(&text) => whole.push(Whole { name, text }),
            Found::NotThere => {}
            // Not one without the other.
            _ => return Vec::new(),
        }
    }
    whole
}

/// Keeps these files here, over those that were.
pub(super) fn keep(data_dir: &Path, repository: &str, whole: &[Whole]) -> Result<(), ErrorReply> {
    let directory = directory(data_dir, repository);
    let _lock = files::lock(&directory, LOCK_NAME)?;
    for Whole { name, text } in whole {
        files::replace(&directory, name_here(name), text)?;
        if is_run(name) {
            let path = directory.join(name_here(name));
            let may = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&path, may)
                .map_err(|error| failed(format!("{} cannot run: {error}", path.display())))?;
        }
    }
    Ok(())
}

/// Stops using the files of a line that are kept here. They stay beside,
/// under another name, until others take their place.
pub(super) fn put_away(data_dir: &Path, repository: &str, key: &str) -> Result<(), ErrorReply> {
    let directory = directory(data_dir, repository);
    let _lock = files::lock(&directory, LOCK_NAME)?;
    for name in files_of(key) {
        let from = directory.join(name_here(name));
        if from.exists() {
            let to = directory.join(format!("{}.before", name_here(name)));
            std::fs::rename(&from, to).map_err(|error| {
                failed(format!("{} cannot be put away: {error}", from.display()))
            })?;
        }
    }
    Ok(())
}

impl Facts {
    /// Whether the project itself has the files of a line. What cannot be
    /// told is taken as if it had: nothing takes its place.
    pub(super) fn has_its_own(&self, key: &str) -> bool {
        let found = match key {
            "prepare" => &self.setup,
            "check" => &self.check,
            "review" => &self.review,
            "areas" => &self.areas,
            _ => return true,
        };
        *found != Found::NotThere
    }
}

impl Repositories {
    /// Where a file of `.gypaete/` is for a repository whose main working
    /// tree is at `main`: there, or else on this computer only, if it is
    /// kept so. It is the first of these when neither has it.
    pub(crate) fn file_of(&self, repository: &str, main: &Path, name: &str) -> PathBuf {
        let of_the_project = main.join(name);
        if of_the_project.symlink_metadata().is_ok() {
            return of_the_project;
        }
        let here = directory(self.data_dir(), repository).join(name_here(name));
        if here.is_file() { here } else { of_the_project }
    }

    /// Adds what is kept here, and what waits in a worktree, to what was
    /// found in a project.
    pub(super) fn look_for_own(
        &self,
        repository: &str,
        facts: &mut Facts,
        path_of: impl Fn(&str) -> Option<PathBuf>,
    ) {
        for (key, branch) in requests::BRANCHES {
            if facts.has_its_own(key) {
                continue;
            }
            let kept = kept(self.data_dir(), repository, key);
            let worktree = facts.worktree_for(branch);
            let path = worktree.as_deref().and_then(&path_of);
            let written = path.map_or_else(Vec::new, |path| written(&path, key));
            facts.own.insert(key, Own { kept, written });
        }
    }
}

/// What there is of a line outside of the project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Own {
    /// On this computer only.
    pub(super) kept: Vec<Whole>,
    /// In the worktree that was made for it.
    pub(super) written: Vec<Whole>,
}

#[cfg(test)]
mod tests {
    use super::super::look::tests::Folder;
    use super::*;

    #[test]
    fn only_what_can_be_seen_whole_is_kept() {
        for text in ["", " \n", "a\u{202e}b", "a\rb", "a\u{1b}[2K", "a\u{200b}b"] {
            assert!(!can_be_shown(text), "{text:?}");
        }
        assert!(can_be_shown("#!/bin/sh\n\tnpm test # d\u{e9}j\u{e0}\n"));
        assert!(!can_be_shown(&"a".repeat(MOST + 1)));

        let worktree = Folder::new("written");
        worktree.write(".gypaete/setup", "#!/bin/sh\n");
        assert_eq!(written(worktree.path(), "prepare").len(), 1);
        worktree.write(".gypaete/teardown", "#!/bin/sh\necho \u{202e}\n");
        assert_eq!(written(worktree.path(), "prepare"), []);
        assert_eq!(written(worktree.path(), "readme"), []);
    }

    #[test]
    fn a_script_that_is_kept_can_run_and_a_text_cannot() {
        let data = Folder::new("own");
        let whole = |name, text: &str| Whole {
            name,
            text: text.to_owned(),
        };
        let both = [
            whole(CHECK_SCRIPT, "#!/bin/sh\n"),
            whole(REVIEW_RULES, "Look.\n"),
        ];
        keep(data.path(), "app", &both).expect("kept");
        let mode = |name: &str| {
            let about = directory(data.path(), "app").join(name).metadata();
            about.expect("it is there").permissions().mode() & 0o111
        };
        assert_eq!((mode("check"), mode("review")), (0o100, 0));
        assert_eq!(kept(data.path(), "app", "check"), both[..1]);
        assert_eq!(kept(data.path(), "site", "check"), []);
        put_away(data.path(), "app", "check").expect("put away");
        put_away(data.path(), "app", "check").expect("there is none");
        assert_eq!(kept(data.path(), "app", "check"), []);
        assert_eq!(kept(data.path(), "app", "review"), both[1..]);
        assert_eq!(mode("check.before"), 0o100);
    }
}
