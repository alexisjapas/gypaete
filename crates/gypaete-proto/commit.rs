//! The build script of each program of Gypaete: which commit it is built
//! from, for `gypaete_proto::software::built_from`. It is not one of
//! `gypaete-proto` itself, on which every crate depends: a commit has cargo
//! build the programs again, and nothing else of the workspace.
//!
//! The commit is the one that is checked out, as the package and the archives
//! say it (flake.nix). What is not committed is not told.
//! Without git, outside a checkout or in a package, nothing is said, and the
//! build goes on.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=../gypaete-proto/commit.rs");
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let Some(root) = Path::new(&here).ancestors().nth(2) else {
        return;
    };
    let git = |args: &[&str]| {
        let output = Command::new("git").arg("-C").arg(root).args(args).output();
        let output = output.ok().filter(|output| output.status.success())?;
        let said = String::from_utf8(output.stdout).ok()?.trim().to_owned();
        (!said.is_empty()).then_some(said)
    };
    // The sources unpacked somewhere in another repository are not of it.
    let top = git(&["rev-parse", "--show-toplevel"]);
    let is_ours =
        top.is_some_and(|top| Path::new(&top).canonicalize().ok() == root.canonicalize().ok());
    if !is_ours {
        return;
    }
    // Written each time what is checked out changes, in this worktree. Cargo
    // would run this at every build for a file that is not there.
    for file in ["logs/HEAD", "HEAD"] {
        if let Some(path) = git(&["rev-parse", "--git-path", file]).map(|path| root.join(path))
            && path.exists()
        {
            println!("cargo::rerun-if-changed={}", path.display());
            break;
        }
    }
    // Cut and not abbreviated by git, which takes more digits in a
    // repository that has more objects.
    if let Some(commit) = git(&["rev-parse", "HEAD"])
        && let Some(short) = commit.get(..7)
    {
        println!("cargo::rustc-env=GYPAETE_COMMIT={short}");
    }
}
