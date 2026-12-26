//! Runs a program that waits for another machine, and ends it when that
//! takes too long.

use std::io::{self, Read, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// What a program wrote, and how it ended.
#[derive(Debug)]
pub(crate) struct Ran {
    pub(crate) status: ExitStatus,
    pub(crate) out: Vec<u8>,
    pub(crate) words: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum NotRun {
    Missing,
    Io(io::Error),
    NoAnswer { after: Duration },
}

impl From<io::Error> for NotRun {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => NotRun::Missing,
            _ => NotRun::Io(error),
        }
    }
}

/// Runs `command`, given `input`. No more than about the last `most` bytes
/// of what it prints are kept: a log can be of any size.
pub(crate) fn within(
    limit: Duration,
    mut command: Command,
    input: &[u8],
    most: usize,
) -> Result<Ran, NotRun> {
    let until = Instant::now() + limit;
    let mut child = command
        // It leaves the talking to programs it starts: they are to end with
        // it.
        .process_group(0)
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = child.stdout.take().map(|out| read_aside(out, most));
    let words = child.stderr.take().map(|words| read_aside(words, most));
    let given = child.stdin.take().map(|mut stdin| {
        let input = input.to_owned();
        // One that ends without reading it all says why itself.
        thread::Builder::new()
            .name("gypaete-git-input".to_owned())
            .spawn(move || drop(stdin.write_all(&input)))
    });
    // They end with the last program that can write there: it, and what it
    // started.
    let wait = |from: Option<io::Result<mpsc::Receiver<Vec<u8>>>>| {
        let left = until.saturating_duration_since(Instant::now());
        from?.ok()?.recv_timeout(left).ok()
    };
    let read = wait(out).and_then(|out| Some((out, wait(words)?)));
    let (Some((out, words)), None | Some(Ok(_))) = (read, given) else {
        if let Some(group) = rustix::process::Pid::from_raw(child.id().cast_signed()) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = child.wait();
        return Err(NotRun::NoAnswer { after: limit });
    };
    let status = child.wait().map_err(NotRun::Io)?;
    Ok(Ran { status, out, words })
}

/// Reads all there is on a thread of its own, which hands over the end of it.
fn read_aside(
    mut from: impl Read + Send + 'static,
    most: usize,
) -> io::Result<mpsc::Receiver<Vec<u8>>> {
    let (told, read) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("gypaete-git-words".to_owned())
        .spawn(move || {
            let mut kept = Vec::new();
            let mut piece = [0; 16 << 10];
            loop {
                match from.read(&mut piece) {
                    Ok(0) => break,
                    Ok(count) => kept.extend_from_slice(&piece[..count]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
                if kept.len() > most.saturating_mul(2) {
                    kept.drain(..kept.len() - most);
                }
            }
            let _ = told.send(kept);
        })?;
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn what_does_not_answer_is_ended_with_what_it_started() {
        let begun = Instant::now();
        let ended = within(
            Duration::from_millis(50),
            shell("sleep 60 & sleep 60"),
            b"",
            1 << 10,
        );
        assert!(matches!(ended, Err(NotRun::NoAnswer { .. })), "{ended:?}");
        assert!(begun.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn it_is_given_its_input_and_the_end_of_what_it_prints_is_kept() {
        let limit = Duration::from_secs(20);
        let ran =
            within(limit, shell("cat; echo why >&2; exit 3"), b"given", 1 << 10).expect("it runs");
        assert_eq!(
            (ran.status.code(), &ran.out[..], &ran.words[..]),
            (Some(3), &b"given"[..], &b"why\n"[..])
        );
        let long = shell("i=0; while [ $i -lt 20000 ]; do echo line $i; i=$((i+1)); done");
        let ran = within(limit, long, b"", 1 << 10).expect("it runs");
        assert!(ran.out.len() < 40 << 10, "{}", ran.out.len());
        assert!(ran.out.ends_with(b"line 19999\n"));
    }

    #[test]
    fn one_that_is_not_there_is_missing() {
        let missing = within(Duration::from_secs(1), Command::new("/nowhere/gh"), b"", 1);
        assert!(matches!(missing, Err(NotRun::Missing)), "{missing:?}");
    }
}
