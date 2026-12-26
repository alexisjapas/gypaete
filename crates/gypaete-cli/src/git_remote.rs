//! `git-remote-gypaete`: what git runs to fetch from the repository of a
//! paired computer, which it is given as `gypaete::<computer>/<repository>`
//! (ADR 0053). It is this program under another name, and hands git over to
//! the link, which reaches the other computer.
//!
//! Git talks to it as gitremote-helpers(7) says. It only fetches: nothing is
//! ever pushed into another computer.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use gypaete_client::fetch_through_link;
use gypaete_proto::local::RuntimeDir;

/// The name git looks for, for addresses that start with `gypaete::`.
const NAME: &str = "git-remote-gypaete";

/// Whether this program was started as that one.
pub(crate) fn is_asked(program: Option<&OsString>) -> bool {
    program.is_some_and(|program| Path::new(program).file_name() == Some(NAME.as_ref()))
}

/// The address of a repository of a paired computer.
pub(crate) fn address(computer: &str, repository: &str) -> String {
    format!("gypaete::{computer}/{repository}")
}

/// Makes a directory in the runtime directory where git finds `program`
/// under the name it looks for. Returns the directory.
pub(crate) fn install(directory: &RuntimeDir, program: &Path) -> io::Result<PathBuf> {
    let place = directory.path().join("git");
    let link = place.join(NAME);
    if std::fs::read_link(&link).is_ok_and(|to| to == program) {
        return Ok(place);
    }
    std::fs::create_dir_all(&place)?;
    // Another build was there: replaced at once, for a git that looks.
    let new = place.join(format!("{NAME}.{}", std::process::id()));
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(program, &new)?;
    std::fs::rename(&new, &link)?;
    Ok(place)
}

/// Runs as git runs it: with the name of the remote, or the address again,
/// then the address without `gypaete::`.
pub(crate) fn run(args: &[OsString]) -> ExitCode {
    let address = args.get(1).and_then(|address| address.to_str());
    let Some((computer, repository)) = address.and_then(|address| address.split_once('/')) else {
        return failed("git gives no computer and repository to fetch from");
    };
    let mut stdin = io::stdin().lock();
    loop {
        let line = match line(&mut stdin) {
            Ok(Some(line)) => line,
            Ok(None) => return ExitCode::SUCCESS,
            Err(error) => return failed(&format!("cannot read what git asks: {error}")),
        };
        let answered = match line.as_str() {
            "" => return ExitCode::SUCCESS,
            "capabilities" => say(b"connect\n\n"),
            "connect git-upload-pack" => {
                // The lock is let go of for the thread that reads next.
                drop(stdin);
                return fetch(computer, repository);
            }
            "connect git-receive-pack" => {
                return failed("nothing is pushed into another computer: it fetches what it needs");
            }
            other => return failed(&format!("git asks for something else: {other}")),
        };
        if answered.is_err() {
            return ExitCode::FAILURE;
        }
    }
}

fn failed(why: &str) -> ExitCode {
    eprintln!("gypaete: {why}");
    ExitCode::FAILURE
}

fn say(words: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(words)?;
    stdout.flush()
}

/// The next line of git, and nothing of what follows it: that is for the
/// other computer.
fn line(input: &mut impl Read) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    let mut byte = [0];
    loop {
        if input.read(&mut byte)? == 0 {
            return Ok(None);
        }
        if byte == *b"\n" {
            let line = String::from_utf8(line).map_err(io::Error::other)?;
            return Ok(Some(line));
        }
        line.push(byte[0]);
        if line.len() > 4096 {
            return Err(io::Error::other("a line that is too long"));
        }
    }
}

fn fetch(computer: &str, repository: &str) -> ExitCode {
    let there = match fetch_through_link(&RuntimeDir::from_env(), computer, repository) {
        Ok(there) => there,
        Err(error) => return failed(&error.to_string()),
    };
    let carried = say(b"\n").and_then(|()| {
        let mut to = there.try_clone()?;
        thread::Builder::new().spawn(move || {
            let _ = copy(&mut io::stdin(), &mut to);
            // It has asked for all it wants; the answers still come.
            let _ = to.shutdown(Shutdown::Write);
        })?;
        copy(&mut &there, &mut io::stdout())
    });
    match carried {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => failed(&format!("the connection to {computer} was lost: {error}")),
    }
}

/// Copies what comes as it comes: git waits for each answer.
fn copy(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        to.write_all(&buffer[..read])?;
        to.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_knows_the_name_git_runs_it_under() {
        let asked = |name: &str| is_asked(Some(&OsString::from(name)));
        assert!(asked("/run/user/1000/gypaete/git/git-remote-gypaete"));
        assert!(asked("git-remote-gypaete"));
        assert!(!asked("/usr/bin/gypaete"));
        assert!(!is_asked(None));
    }

    #[test]
    fn a_line_is_read_without_what_follows_it() {
        let mut input = &b"connect git-upload-pack\n0032want"[..];
        let read = line(&mut input).expect("read");
        assert_eq!(read.as_deref(), Some("connect git-upload-pack"));
        assert_eq!(input, b"0032want");
        assert_eq!(line(&mut &b"cut"[..]).expect("read"), None);
    }
}
