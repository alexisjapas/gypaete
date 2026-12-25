//! The link starts with the session of the user on a computer that is
//! paired (ADR 0050): the other computer must reach this one when no window
//! was opened here. An entry of the desktop's autostart is written at the
//! first pairing.
//!
//! Only for the Gypaete of the user: a link given a runtime or a data
//! directory of its own, as a test or a trial is, writes none, since the
//! entry would start the link of the user instead.

use std::path::{Path, PathBuf};

use gypaete_proto::local::{DATA_DIR_VARIABLE, RUNTIME_DIR_VARIABLE};

const ENTRY: &str = "gypaete-link.desktop";

/// The directory of the autostart entries of the user, as the XDG
/// specification places it.
fn directory() -> Option<PathBuf> {
    let set = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let config = set("XDG_CONFIG_HOME")
        .filter(|path| path.is_absolute())
        .or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(config.join("autostart"))
}

/// What the entry runs: the name alone when the `PATH` leads to this very
/// program, which an installation keeps up to date, else its path.
fn program() -> String {
    let own = std::env::current_exe().ok();
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|directory| directory.join("gypaete-link"))
            .find(|candidate| candidate.is_file())
    });
    let same = |one: &Path, other: &Path| {
        std::fs::canonicalize(one).ok() == std::fs::canonicalize(other).ok()
    };
    match (&own, &on_path) {
        (Some(own), Some(found)) if same(own, found) => "gypaete-link".to_owned(),
        (Some(own), _) => own.display().to_string(),
        _ => "gypaete-link".to_owned(),
    }
}

fn entry(program: &str) -> String {
    // A path with a space is quoted, as the specification of entries says.
    let exec = if program.contains(' ') {
        format!("\"{program}\" run")
    } else {
        format!("{program} run")
    };
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Gypaete link\n\
         Comment=Lets the computers paired with this one reach its Gypaete\n\
         Exec={exec}\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// Writes the entry, unless this link has directories of its own or the
/// entry is there.
pub(crate) fn add() {
    if std::env::var_os(RUNTIME_DIR_VARIABLE).is_some()
        || std::env::var_os(DATA_DIR_VARIABLE).is_some()
    {
        log::info!("no autostart entry: this link has directories of its own");
        return;
    }
    let Some(directory) = directory() else {
        return;
    };
    let path = directory.join(ENTRY);
    if path.exists() {
        return;
    }
    let written =
        std::fs::create_dir_all(&directory).and_then(|()| std::fs::write(&path, entry(&program())));
    match written {
        Ok(()) => log::info!("the link now starts with the session: {}", path.display()),
        Err(error) => log::warn!("cannot write {}: {error}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_runs_the_link() {
        let entry = entry("/nix/store/abc-gypaete/bin/gypaete-link");
        assert!(entry.contains("\nExec=/nix/store/abc-gypaete/bin/gypaete-link run\n"));
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(super::entry("/a b/gypaete-link").contains("Exec=\"/a b/gypaete-link\" run"));
    }
}
