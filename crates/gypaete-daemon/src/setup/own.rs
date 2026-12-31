//! What a project is given on this computer only: the files of `.gypaete/`
//! that the user keeps out of it, in `projects/<name>/` of the data
//! directory. What the project has itself comes first.
//!
//! They come from a worktree where an agent wrote them, and are kept once
//! the user saw what they hold: some of them are run. They are for the
//! project they were written for, which is known by its first commits: one
//! that takes its name or its place is not given them.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use gypaete_proto::ErrorReply;
use serde_json::{Value, json};

use super::facts::Facts;
use super::kept::{LOCK_NAME, directory};
use super::look::{Found, Root};
use super::requests;
use super::shown::is_hidden;
use crate::areas::AREAS_FILE;
use crate::combine::CHECK_SCRIPT;
use crate::files;
use crate::repositories::{REVIEW_RULES, Repositories, SETUP_SCRIPT, TEARDOWN_SCRIPT, failed};

/// The most of a file that is kept this way: all of it is shown before.
const MOST: usize = 32 << 10;

/// What says which project they are for, and how many of its first commits:
/// most have one.
const WHOSE: &str = "own.json";
const WHOSE_VERSION: u64 = 1;
const FIRST_COMMITS: usize = 16;

/// The files of a line that can be kept so; none for the other lines. They
/// go together: what the project has of them, or what is kept here, and
/// never one from each.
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
    let is_hidden = |letter: char| is_hidden(letter) && !matches!(letter, '\n' | '\t');
    text.len() <= MOST && !text.trim().is_empty() && !text.contains(is_hidden)
}

/// The files of a line that are kept here, by what the project calls them.
/// One that cannot be shown whole is none: it is not used either.
pub(super) fn kept(data_dir: &Path, repository: &str, key: &str) -> Vec<Whole> {
    let Ok(root) = Root::new(&directory(data_dir, repository)) else {
        return Vec::new();
    };
    let read = |name: &'static str| match root.text(name_here(name), MOST + 1) {
        Found::There(text) if can_be_shown(&text) => Some(Whole { name, text }),
        _ => None,
    };
    files_of(key).iter().copied().filter_map(read).collect()
}

/// The first commits of the project that what is kept here is for.
fn whose(data_dir: &Path, repository: &str) -> Vec<String> {
    let path = directory(data_dir, repository).join(WHOSE);
    let read = || {
        let value: Value = serde_json::from_str(&files::read(&path).ok()??).ok()?;
        if value.get("version")?.as_u64()? != WHOSE_VERSION {
            return None;
        }
        let commits = value.get("first_commits")?.as_array()?.iter();
        let commits = commits.filter_map(Value::as_str).map(str::to_owned);
        Some(commits.take(FIRST_COMMITS).collect())
    };
    read().unwrap_or_default()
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

/// Keeps these files of a line here, in the place of all those that were,
/// for the project that begins with these commits.
pub(super) fn keep(
    data_dir: &Path,
    repository: &str,
    key: &str,
    whole: &[Whole],
    first_commits: &[String],
) -> Result<(), ErrorReply> {
    if first_commits.is_empty() {
        return Err(failed("nothing is committed yet: nothing was kept"));
    }
    let of_another = {
        let before = whose(data_dir, repository);
        !before.iter().any(|commit| first_commits.contains(commit))
    };
    let directory = directory(data_dir, repository);
    let _lock = files::lock(&directory, LOCK_NAME)?;
    // What was kept for another project that had this name would be taken as
    // written for this one.
    let keys = requests::BRANCHES.iter().map(|(key, _)| *key);
    for before in keys.filter(|other| of_another || *other == key) {
        put_aside(&directory, before)?;
    }
    let commits = &first_commits[..first_commits.len().min(FIRST_COMMITS)];
    let value = json!({ "version": WHOSE_VERSION, "first_commits": commits });
    files::replace(&directory, WHOSE, &format!("{value:#}\n"))?;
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
    put_aside(&directory, key)
}

fn put_aside(directory: &Path, key: &str) -> Result<(), ErrorReply> {
    for name in files_of(key) {
        let from = directory.join(name_here(name));
        if from.symlink_metadata().is_ok() {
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
        let found: &[&Found<bool>] = match key {
            "prepare" => &[&self.setup, &self.teardown],
            "check" => &[&self.check],
            "review" => &[&self.review],
            "areas" => &[&self.areas],
            _ => return true,
        };
        found.iter().any(|found| **found != Found::NotThere)
    }
}

impl Repositories {
    /// Where a file of `.gypaete/` is for a repository whose main working
    /// tree is at `main`: there, or else on this computer only, if it is
    /// kept so. It is the first of these when neither has it, and when the
    /// project has another file that goes with it.
    pub(crate) fn file_of(&self, repository: &str, main: &Path, name: &str) -> PathBuf {
        let of_the_project = main.join(name);
        let mut keys = requests::BRANCHES.iter().map(|(key, _)| *key);
        let Some(key) = keys.find(|key| files_of(key).contains(&name)) else {
            return of_the_project;
        };
        let is_there = |name: &&str| main.join(name).symlink_metadata().is_ok();
        if files_of(key).iter().any(is_there) {
            return of_the_project;
        }
        let (kept, _) = self.kept_for(repository, main, key);
        if kept.iter().any(|whole| whole.name == name) {
            directory(self.data_dir(), repository).join(name_here(name))
        } else {
            of_the_project
        }
    }

    /// The files of a line that are kept here for the project at `main`, and
    /// whether there are some that are for another one, that had its name or
    /// its place.
    fn kept_for(&self, repository: &str, main: &Path, key: &str) -> (Vec<Whole>, bool) {
        let kept = kept(self.data_dir(), repository, key);
        if kept.is_empty() {
            return (kept, false);
        }
        let whose = whose(self.data_dir(), repository);
        let whose: Vec<&str> = whose.iter().map(String::as_str).collect();
        // It has the commit that the other one began with: it is quicker to
        // tell than what it begins with itself.
        let trees = self.offline().trees(main, &whose, "");
        let is_it = trees.is_ok_and(|trees| trees.iter().any(Option::is_some));
        if is_it {
            (kept, false)
        } else {
            (Vec::new(), true)
        }
    }

    /// Adds what is kept here, and what waits in a worktree, to what was
    /// found in a project.
    pub(super) fn look_for_own(
        &self,
        repository: &str,
        main: &Path,
        facts: &mut Facts,
        path_of: impl Fn(&str) -> Option<PathBuf>,
    ) {
        for (key, branch) in requests::BRANCHES {
            if facts.has_its_own(key) {
                continue;
            }
            let (kept, of_another) = self.kept_for(repository, main, key);
            let worktree = facts.worktree_for(branch);
            let path = worktree.as_deref().and_then(&path_of);
            let written = path.map_or_else(Vec::new, |path| written(&path, key));
            let own = Own {
                kept,
                of_another,
                written,
            };
            facts.own.insert(key, own);
        }
    }
}

/// What there is of a line outside of the project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Own {
    /// On this computer only.
    pub(super) kept: Vec<Whole>,
    /// Something is kept there, and is not used: it is for a project that
    /// began with other commits.
    pub(super) of_another: bool,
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
        let first = |commit: &str| vec![commit.to_owned()];
        let check = |text: &str| [whole(CHECK_SCRIPT, text)];
        assert!(keep(data.path(), "app", "check", &both[..1], &[]).is_err());
        keep(data.path(), "app", "check", &both[..1], &first("a1")).expect("kept");
        keep(data.path(), "app", "review", &both[1..], &first("a1")).expect("kept");
        assert_eq!(whose(data.path(), "app"), ["a1"]);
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

        // Written over by hand with what cannot be shown.
        let here = directory(data.path(), "app").join("review");
        std::fs::write(&here, "a\u{202e}b").expect("written");
        assert_eq!(kept(data.path(), "app", "review"), []);
        std::fs::write(&here, "Look.\n").expect("written");

        // Another project of that name is not given what was for this one.
        let theirs = check("#!/bin/sh\ntrue\n");
        keep(data.path(), "app", "check", &theirs, &first("b2")).expect("kept");
        assert_eq!(kept(data.path(), "app", "check"), theirs);
        assert_eq!(kept(data.path(), "app", "review"), []);
        assert_eq!(whose(data.path(), "app"), ["b2"]);
    }

    #[test]
    fn a_script_that_goes_with_another_goes_when_it_is_replaced() {
        let data = Folder::new("pair");
        let whole = |name| Whole {
            name,
            text: "#!/bin/sh\n".to_owned(),
        };
        let both = [whole(SETUP_SCRIPT), whole(TEARDOWN_SCRIPT)];
        let commits = ["a1".to_owned()];
        keep(data.path(), "app", "prepare", &both, &commits).expect("kept");
        assert_eq!(kept(data.path(), "app", "prepare"), both);
        keep(data.path(), "app", "prepare", &both[..1], &commits).expect("kept");
        assert_eq!(kept(data.path(), "app", "prepare"), both[..1]);
    }
}
