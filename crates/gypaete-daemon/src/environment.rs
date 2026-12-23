//! Whether what a session runs is to be given the environment of its
//! project first (ADR 0030). `gypaete with-environment` is what loads it, in
//! the terminal of the session; this only says whether there is something for
//! it to do, so that everything else is started as it was asked.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use gypaete_proto::local::ENVIRONMENT_FILE;

/// The program that loads it.
const DIRENV: &str = "direnv";

/// Set where `direnv` changed something: a window that was opened from the
/// shell of one project gives its environment to the sessions of another.
const LOADED_VARIABLE: &str = "DIRENV_DIFF";

/// What a session is about to run, and where.
#[derive(Debug)]
pub(crate) struct About<'a> {
    pub(crate) directory: &'a Path,
    /// The environment it is started with.
    pub(crate) env: &'a [(OsString, OsString)],
    /// It is the shell of the user, which loads the environment by itself.
    pub(crate) shell: bool,
    /// It is in a worktree attached to a repository. `direnv` was not told
    /// yet that what is allowed in the repository is allowed there too.
    pub(crate) attached: bool,
}

impl About<'_> {
    pub(crate) fn has_an_environment_to_load(&self) -> bool {
        if self.shell && !self.attached {
            return false;
        }
        let described = self
            .directory
            .ancestors()
            .any(|directory| directory.join(ENVIRONMENT_FILE).is_file());
        let loaded = !self.shell && self.variable(LOADED_VARIABLE).is_some();
        (described || loaded) && self.has_direnv()
    }

    fn variable(&self, name: &str) -> Option<&OsStr> {
        self.env
            .iter()
            .rev()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_os_str())
    }

    fn has_direnv(&self) -> bool {
        self.variable("PATH").is_some_and(|path| {
            std::env::split_paths(path).any(|directory| directory.join(DIRENV).is_file())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_would_miss_its_environment_is_given_it() {
        let root = std::env::temp_dir().join(format!("gypaete-env-{}", std::process::id()));
        let (project, bin) = (root.join("app"), root.join("bin"));
        for directory in [&project.join("src"), &root.join("plain"), &bin] {
            std::fs::create_dir_all(directory).expect("create a directory");
        }
        std::fs::write(project.join(ENVIRONMENT_FILE), "use flake\n").expect("write");
        std::fs::write(bin.join(DIRENV), "").expect("write");
        let variable = |name: &str, value: &Path| (name.into(), value.as_os_str().to_owned());
        let with = [variable("PATH", &bin)];
        let without = [variable("PATH", &project)];
        let elsewhere = [variable("PATH", &bin), variable(LOADED_VARIABLE, &root)];
        let asked = |directory: &str, env: &[_], shell, attached| {
            About {
                directory: &root.join(directory),
                env,
                shell,
                attached,
            }
            .has_an_environment_to_load()
        };

        assert!(asked("app", &with, false, false));
        assert!(asked("app/src", &with, false, true));
        // Nothing describes one, or nothing could load it.
        assert!(!asked("plain", &with, false, false));
        assert!(!asked("app", &without, false, false));
        assert!(!asked("app", &[], false, false));
        // A shell loads its own, once it is allowed to.
        assert!(!asked("app", &with, true, false));
        assert!(asked("app", &with, true, true));
        // That of another project is not for this one.
        assert!(asked("plain", &elsewhere, false, false));
        assert!(!asked("plain", &elsewhere, true, true));
        std::fs::remove_dir_all(&root).expect("remove the directory");
    }
}
