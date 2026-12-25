//! The link starts with the session of the user on a computer that is
//! paired (ADR 0050): the other computer must reach this one when no window
//! was opened here. An entry of the desktop's autostart is written by the
//! link that runs paired, and written again when it names another program
//! (ADR 0062).
//!
//! Only for the Gypaete of the user: a link with a runtime or a data
//! directory of its own, as a test or a trial has, writes none, since the
//! entry would start the link of the user instead. A client gives the link
//! it starts the variable of the runtime directory: that alone does not
//! make it a trial.

use std::path::PathBuf;

use gypaete_proto::local::directories_are_the_users;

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

/// What the entry runs: the `gypaete-link` that the `PATH` leads to, which
/// an installation keeps up to date, as the `PATH` names it; else this very
/// program. A build in a worktree goes with the worktree.
fn program() -> String {
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join("gypaete-link"))
            .find(|candidate| candidate.is_file())
    });
    match on_path.or_else(|| std::env::current_exe().ok()) {
        Some(program) => program.display().to_string(),
        None => "gypaete-link".to_owned(),
    }
}

fn exec(program: &str) -> String {
    // A path with a space is quoted, as the specification of entries says.
    if program.contains(' ') {
        format!("\"{program}\" run")
    } else {
        format!("{program} run")
    }
}

fn entry(program: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Gypaete link\n\
         Comment=Lets the computers paired with this one reach its Gypaete\n\
         Exec={}\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exec(program)
    )
}

/// What to do with the entry there is, for a link of `program`.
#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    Write,
    Keep,
}

fn wanted(there: Option<&str>, program: &str) -> Wanted {
    let Some(there) = there else {
        return Wanted::Write;
    };
    let line = |key: &str| {
        there
            .lines()
            .find_map(|line| line.strip_prefix(key)?.trim_start().strip_prefix('='))
            .map(str::trim)
    };
    // The user turned it off: it stays so.
    let off = line("Hidden") == Some("true") || line("X-GNOME-Autostart-enabled") == Some("false");
    if off || line("Exec") == Some(exec(program).as_str()) {
        Wanted::Keep
    } else {
        Wanted::Write
    }
}

/// Writes the entry, unless this link has directories of its own, or the
/// entry there runs this program or was turned off.
pub(crate) fn add() {
    if !directories_are_the_users() {
        log::info!("no autostart entry: this link has directories of its own");
        return;
    }
    let Some(directory) = directory() else {
        return;
    };
    let path = directory.join(ENTRY);
    let program = program();
    let there = std::fs::read_to_string(&path).ok();
    if wanted(there.as_deref(), &program) == Wanted::Keep {
        return;
    }
    let written =
        std::fs::create_dir_all(&directory).and_then(|()| std::fs::write(&path, entry(&program)));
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

    #[test]
    fn an_entry_of_another_program_is_written_again_unless_it_was_turned_off() {
        let program = "/home/someone/gypaete/target/debug/gypaete-link";
        assert_eq!(wanted(None, program), Wanted::Write);
        assert_eq!(wanted(Some(&entry(program)), program), Wanted::Keep);
        let removed_worktree = entry("/home/someone/worktrees/gone/target/debug/gypaete-link");
        assert_eq!(wanted(Some(&removed_worktree), program), Wanted::Write);
        for off in ["Hidden=true\n", "X-GNOME-Autostart-enabled = false\n"] {
            let turned_off =
                format!("{removed_worktree}{off}").replace("X-GNOME-Autostart-enabled=true\n", "");
            assert_eq!(wanted(Some(&turned_off), program), Wanted::Keep, "{off}");
        }
    }
}
