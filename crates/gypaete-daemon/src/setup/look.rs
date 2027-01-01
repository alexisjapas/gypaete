//! Looking at the files of a repository, which can come from anywhere: what
//! is read has a limit, no link is followed out of it, and what cannot be
//! known is told from what is not there.

use std::fs::File;
use std::io::{self, Read as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use crate::overview::text_of;

/// The most entries of a folder that are gone through.
const ENTRIES: usize = 10_000;

/// Whether something is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Found<T> {
    There(T),
    NotThere,
    /// Why, in words that follow the name of the file.
    CannotTell(String),
}

impl<T> Found<T> {
    pub(super) fn there(&self) -> Option<&T> {
        match self {
            Found::There(found) => Some(found),
            _ => None,
        }
    }

    pub(super) fn is_there(&self) -> bool {
        self.there().is_some()
    }
}

/// A folder that is looked in: the main working tree.
#[derive(Clone, Debug)]
pub(super) struct Root(PathBuf);

impl Root {
    pub(super) fn new(path: &Path) -> io::Result<Self> {
        path.canonicalize().map(Self)
    }

    /// Where `name` is once links are followed.
    fn find(&self, name: &str) -> Found<PathBuf> {
        let path = self.0.join(name);
        match path.symlink_metadata() {
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Found::NotThere;
            }
            Err(error) => return Found::CannotTell(format!("cannot be looked at: {error}")),
        }
        match path.canonicalize() {
            Ok(real) if real.starts_with(&self.0) => Found::There(real),
            Ok(_) => Found::CannotTell("leads out of the project, and is not followed".to_owned()),
            Err(_) => Found::CannotTell("leads nowhere".to_owned()),
        }
    }

    /// A file, and whether it can be run.
    pub(super) fn file(&self, name: &str) -> Found<bool> {
        match self.find(name) {
            Found::There(path) => match path.metadata() {
                Ok(about) if about.is_file() => {
                    Found::There(about.permissions().mode() & 0o111 != 0)
                }
                Ok(_) => Found::CannotTell("is not a file".to_owned()),
                Err(error) => Found::CannotTell(format!("cannot be looked at: {error}")),
            },
            Found::NotThere => Found::NotThere,
            Found::CannotTell(why) => Found::CannotTell(why),
        }
    }

    /// Whether two names lead to the same file.
    pub(super) fn is_one_file(&self, one: &str, other: &str) -> bool {
        match (self.find(one), self.find(other)) {
            (Found::There(one), Found::There(other)) => one == other,
            _ => false,
        }
    }

    /// The text of a file, no more than `most` bytes of it.
    pub(super) fn text(&self, name: &str, most: usize) -> Found<String> {
        match self.file(name) {
            // It is a file: opening a pipe waits.
            Found::There(_) => {
                let mut bytes = Vec::new();
                let read = File::open(self.0.join(name))
                    .and_then(|file| file.take(most as u64).read_to_end(&mut bytes));
                match read {
                    Ok(_) => Found::There(text_of(bytes)),
                    Err(error) => Found::CannotTell(format!("cannot be read: {error}")),
                }
            }
            Found::NotThere => Found::NotThere,
            Found::CannotTell(why) => Found::CannotTell(why),
        }
    }

    /// The names of what is in a folder of the project, in their order. `""`
    /// is its top.
    pub(super) fn names(&self, folder: &str) -> Found<Vec<String>> {
        let path = if folder.is_empty() {
            self.0.clone()
        } else {
            match self.find(folder) {
                Found::There(path) => path,
                Found::NotThere => return Found::NotThere,
                Found::CannotTell(why) => return Found::CannotTell(why),
            }
        };
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) => return Found::CannotTell(format!("cannot be read: {error}")),
        };
        let mut names = Vec::new();
        for entry in entries {
            if names.len() == ENTRIES {
                return Found::CannotTell("has too many files to be gone through".to_owned());
            }
            // One whose name is not text is none that is looked for.
            if let Some(name) = entry
                .ok()
                .and_then(|entry| entry.file_name().into_string().ok())
            {
                names.push(name);
            }
        }
        names.sort();
        Found::There(names)
    }
}

/// The first file that is there, by its name, of those that `names` are. One
/// that cannot be looked at counts only when none is there.
pub(super) fn first<'a>(root: &Root, names: impl IntoIterator<Item = &'a str>) -> Found<String> {
    let mut found = Found::NotThere;
    for name in names {
        match root.file(name) {
            Found::There(_) => return Found::There(name.to_owned()),
            Found::NotThere => {}
            Found::CannotTell(why) => found = Found::CannotTell(format!("{name} {why}")),
        }
    }
    found
}

#[cfg(test)]
pub(super) mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A folder of its own, removed after.
    pub(in crate::setup) struct Folder(PathBuf);

    impl Folder {
        pub(in crate::setup) fn new(name: &str) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "gypaete-setup-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("a directory");
            Self(path.canonicalize().expect("a real path"))
        }

        pub(in crate::setup) fn path(&self) -> &Path {
            &self.0
        }

        pub(in crate::setup) fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().expect("it has one")).expect("a directory");
            std::fs::write(path, text).expect("written");
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_cannot_be_known_is_told_from_what_is_not_there() {
        let outside = Folder::new("outside");
        outside.write("secret", "secret");
        outside.write("top/README.md", "# Title\n");
        std::fs::create_dir(outside.path().join("top/docs")).expect("a directory");
        let top = outside.path().join("top");
        symlink("../secret", top.join("LICENSE")).expect("a link");
        symlink("nowhere", top.join("AGENTS.md")).expect("a link");
        symlink("README.md", top.join("CLAUDE.md")).expect("a link");
        symlink("..", top.join("up")).expect("a link");
        let root = Root::new(&top).expect("it is there");

        assert_eq!(root.file("README.md"), Found::There(false));
        assert_eq!(root.file("CLAUDE.md"), Found::There(false));
        assert_eq!(root.file("other"), Found::NotThere);
        assert_eq!(root.file("README.md/other"), Found::NotThere);
        for name in ["LICENSE", "AGENTS.md", "docs", "up/secret", "../secret"] {
            let found = root.file(name);
            assert!(matches!(found, Found::CannotTell(_)), "{name}: {found:?}");
            assert!(matches!(root.text(name, 10), Found::CannotTell(_)));
        }
        assert!(matches!(root.names("up"), Found::CannotTell(_)));
        assert_eq!(root.text("README.md", 3), Found::There("# T".to_owned()));
        // One that is there is enough.
        assert_eq!(
            first(&root, ["LICENSE", "README.md"]),
            Found::There("README.md".to_owned())
        );
        assert!(matches!(
            first(&root, ["LICENSE", "other"]),
            Found::CannotTell(why) if why.starts_with("LICENSE leads out")
        ));
    }

    #[test]
    fn a_script_is_one_that_can_be_run() {
        let folder = Folder::new("script");
        folder.write("check", "#!/bin/sh\n");
        let root = Root::new(folder.path()).expect("it is there");
        assert_eq!(root.file("check"), Found::There(false));
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(folder.path().join("check"), runs).expect("changed");
        assert_eq!(root.file("check"), Found::There(true));
        assert_eq!(root.names(""), Found::There(vec!["check".to_owned()]));
    }
}
