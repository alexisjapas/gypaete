//! What a change touches, in words (ADR 0059): the paths of its files, named
//! by `.gypaete/areas` of the main working tree, an optional file with one
//! line for each prefix, such as `crates/gypaete-desktop/ the window`.
//! Without it, the top folders are named.
//!
//! It is git that says which files a change touches, never its author: what
//! is said here is checked.

use std::path::Path;

/// Where the areas are named, from the top of the main working tree.
pub(crate) const AREAS_FILE: &str = ".gypaete/areas";

/// The most bytes of the file that are read: it is a list of names.
const AREAS_BYTES: u64 = 64 << 10;

/// One area: the paths that start with its prefix, and what it is called.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Area {
    prefix: String,
    name: String,
}

/// What some paths touch, and what they leave alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Touched {
    /// Each area once, in the order of the file; without one, each top
    /// folder once, in the order of the paths.
    pub(crate) touches: Vec<String>,
    /// The areas of the file that none of the paths is in.
    pub(crate) untouched: Vec<String>,
    /// The repository names its areas.
    pub(crate) named: bool,
}

/// What `paths` touch, as the main working tree at `main` names it.
pub(crate) fn touched<'a>(main: &Path, paths: impl IntoIterator<Item = &'a str>) -> Touched {
    let areas = read(main);
    let named = areas.is_some();
    let areas = areas.unwrap_or_default();
    let mut found = vec![false; areas.len()];
    let mut folders: Vec<String> = Vec::new();
    for path in paths {
        let longest = areas
            .iter()
            .enumerate()
            .filter(|(_, area)| path.starts_with(&area.prefix))
            .max_by_key(|(_, area)| area.prefix.len());
        match longest {
            Some((at, _)) => found[at] = true,
            None => {
                let top = path.split('/').next().unwrap_or(path).to_owned();
                if !folders.contains(&top) {
                    folders.push(top);
                }
            }
        }
    }
    let mut touches: Vec<String> = Vec::new();
    let mut untouched: Vec<String> = Vec::new();
    for (area, found) in areas.iter().zip(&found) {
        let list = if *found { &mut touches } else { &mut untouched };
        if !list.contains(&area.name) {
            list.push(area.name.clone());
        }
    }
    // An area that has several prefixes is touched when one of them is.
    untouched.retain(|name| !touches.contains(name));
    touches.extend(folders);
    Touched {
        touches,
        untouched,
        named,
    }
}

/// The areas the main working tree at `main` names, or `None` without the
/// file.
fn read(main: &Path) -> Option<Vec<Area>> {
    use std::io::Read as _;
    let file = std::fs::File::open(main.join(AREAS_FILE)).ok()?;
    let mut text = String::new();
    file.take(AREAS_BYTES).read_to_string(&mut text).ok()?;
    Some(parse(&text))
}

/// The areas a file names: one on each line, its prefix then its name.
/// Empty lines and those that start with `#` say nothing, and nor does a
/// prefix without a name.
fn parse(text: &str) -> Vec<Area> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                return None;
            }
            let (prefix, name) = line.split_once(char::is_whitespace)?;
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            let prefix = prefix.trim_start_matches("./");
            (!name.is_empty() && !prefix.is_empty()).then(|| Area {
                prefix: prefix.to_owned(),
                name,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, removed after.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("gypaete-areas-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join(".gypaete")).expect("a directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn named(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_areas_of_a_repository_name_what_a_change_touches() {
        let main = Folder::new("named");
        let text = "# What the user calls each part\n\
                    crates/app-window/   the   window\n\
                    crates/app-tray/ the icon\n\
                    crates/app-daemon/ the daemon\n\
                    docs/adr/ the decisions\n\
                    docs/ the documentation\n\
                    crates/app-window/assets/ the window\n\
                    lonely\n";
        std::fs::write(main.path().join(AREAS_FILE), text).expect("written");
        let paths = [
            "crates/app-window/src/main.rs",
            "docs/adr/0001-x.md",
            "Cargo.lock",
            "crates/app-window/assets/eye.svg",
        ];
        assert_eq!(
            touched(main.path(), paths),
            Touched {
                // The longest prefix is the one: an ADR is not the rest of
                // the documentation.
                touches: named(&["the window", "the decisions", "Cargo.lock"]),
                untouched: named(&["the icon", "the daemon", "the documentation"]),
                named: true,
            }
        );
        assert_eq!(
            touched(main.path(), []),
            Touched {
                touches: Vec::new(),
                untouched: named(&[
                    "the window",
                    "the icon",
                    "the daemon",
                    "the decisions",
                    "the documentation"
                ]),
                named: true,
            }
        );
    }

    #[test]
    fn without_areas_the_top_folders_are_named() {
        let main = Folder::new("folders");
        let paths = [
            "docs/guide.md",
            "crates/a/src/lib.rs",
            "docs/status.md",
            "flake.nix",
        ];
        assert_eq!(
            touched(main.path(), paths),
            Touched {
                touches: named(&["docs", "crates", "flake.nix"]),
                untouched: Vec::new(),
                named: false,
            }
        );
    }
}
