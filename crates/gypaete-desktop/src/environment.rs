//! The environment the window gives to what it starts: the sessions, and the
//! other programs of Gypaete.
//!
//! A session is started as if from where the window was: with its variables.
//! Not all of them are meant for it. GPUI opens some libraries when it runs,
//! and whoever packages the window puts their directories on
//! `LD_LIBRARY_PATH` for it to find them. A program started in a session
//! would look there first for its own libraries, and find those of another
//! build of the system than its own.

/// Names the directories that were added to `LD_LIBRARY_PATH` for the
/// window alone, separated by colons. Whoever adds them sets it; the Nix
/// package does.
pub(crate) const ADDED_LIBRARIES_VARIABLE: &str = "GYPAETE_DESKTOP_LIBRARY_PATH";

const LIBRARY_PATH: &str = "LD_LIBRARY_PATH";

/// The environment of this application, as a session is to get it.
pub(crate) fn for_a_session() -> Vec<(String, String)> {
    without_what_was_added(
        std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .filter(|(name, _)| !is_of_whoever_runs_the_tests(name))
            .collect(),
    )
}

/// Whether a variable tells of the shell the tests are run from, and is not
/// for the sessions they start. `direnv` sets this one where it loaded an
/// environment, as it does in the development shell: the daemon then has
/// `gypaete` load that of the session before its program, which these tests
/// have not built, and which says itself that a program is not found.
///
/// A test cannot take it out of its own environment: that is unsafe, which
/// this project forbids.
fn is_of_whoever_runs_the_tests(name: &str) -> bool {
    cfg!(test) && name == "DIRENV_DIFF"
}

/// Takes out of `variables` what was added for the window alone: the
/// directories [`ADDED_LIBRARIES_VARIABLE`] names leave `LD_LIBRARY_PATH`,
/// which goes too if nothing is left in it, and so does the variable that
/// named them. Everything else is as it was, an empty entry of the path
/// included: it stands for the current directory.
fn without_what_was_added(mut variables: Vec<(String, String)>) -> Vec<(String, String)> {
    let Some(at) = variables
        .iter()
        .position(|(name, _)| name == ADDED_LIBRARIES_VARIABLE)
    else {
        return variables;
    };
    let (_, added) = variables.remove(at);
    let added: Vec<&str> = added.split(':').filter(|added| !added.is_empty()).collect();
    if added.is_empty() {
        return variables;
    }

    variables.retain_mut(|(name, value)| {
        if name != LIBRARY_PATH {
            return true;
        }
        let kept: Vec<&str> = value
            .split(':')
            .filter(|directory| !added.contains(directory))
            .collect();
        // Nothing but what was added: the variable was not set before.
        let was_set = !kept.is_empty();
        *value = kept.join(":");
        was_set
    });
    variables
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    #[test]
    fn what_was_added_for_the_window_is_not_for_the_sessions() {
        // The path was not set before the window was started.
        assert_eq!(
            without_what_was_added(variables(&[
                ("HOME", "/home/me"),
                (
                    ADDED_LIBRARIES_VARIABLE,
                    "/store/vulkan/lib:/store/wayland/lib"
                ),
                (LIBRARY_PATH, "/store/vulkan/lib:/store/wayland/lib"),
                ("PATH", "/bin"),
            ])),
            variables(&[("HOME", "/home/me"), ("PATH", "/bin")])
        );
        // It was: what it held is all that is left, in its order, an empty
        // entry included.
        assert_eq!(
            without_what_was_added(variables(&[
                (
                    LIBRARY_PATH,
                    "/store/vulkan/lib:/store/wayland/lib:/opt/lib::/usr/lib"
                ),
                (
                    ADDED_LIBRARIES_VARIABLE,
                    "/store/wayland/lib:/store/vulkan/lib"
                ),
            ])),
            variables(&[(LIBRARY_PATH, "/opt/lib::/usr/lib")])
        );
    }

    #[test]
    fn without_anything_added_the_environment_is_as_it_was() {
        let plain = variables(&[(LIBRARY_PATH, "/opt/lib"), ("PATH", "/bin")]);
        assert_eq!(without_what_was_added(plain.clone()), plain);

        // Named but empty: nothing to take out, and the name itself goes.
        let mut named = plain.clone();
        named.push((ADDED_LIBRARIES_VARIABLE.to_owned(), String::new()));
        assert_eq!(without_what_was_added(named), plain);

        // Something was added and the path is not set: nothing to take it
        // out of.
        assert_eq!(
            without_what_was_added(variables(&[
                (ADDED_LIBRARIES_VARIABLE, "/store/wayland/lib"),
                ("PATH", "/bin"),
            ])),
            variables(&[("PATH", "/bin")])
        );
    }
}
