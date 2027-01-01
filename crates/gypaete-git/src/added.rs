//! What some commits add, line by line, for whoever looks for something in it
//! before it goes elsewhere.

use std::io::{self, BufRead, BufReader, Read as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::cli::{GitCli, refusal};
use crate::{GitError, Version};

/// The most bytes of a line that are given at once: the rest of a longer one
/// comes after, as the same line.
const LINE_BYTES: u64 = 1 << 20;

/// How many commits a remote is known to have are named, at most, to say
/// what it lacks. Without the others more is looked at than need be, and
/// nothing is missed.
const NAMED_COMMITS: usize = 500;

/// The first git that reads attributes from elsewhere than the working tree.
const KNOWS_ATTR_SOURCE: Version = Version {
    major: 2,
    minor: 41,
};

/// One thing that a commit adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added<'a> {
    /// A line of its message.
    Message(&'a str),
    /// The path of a file it adds, changes or gives another name, from the top
    /// of the tree.
    Path(&'a str),
    /// The path of one whose lines git does not show: it is not text. Before
    /// git 2.41, also one whose attributes say so.
    Unread(&'a str),
    /// A line of a file, or a part of a line that is very long.
    Line {
        path: &'a str,
        number: u32,
        text: &'a str,
    },
}

/// Starts each commit. No line of a change starts with it: those start with a
/// sign, and git writes no such character itself.
const COMMIT: char = '\u{1}';
/// Ends its message, on a line of its own.
const MESSAGE_ENDS: &str = "\u{2}";

/// Reads what `git log` writes, line after line.
#[derive(Default)]
struct Reader {
    commit: String,
    in_message: bool,
    /// The lines that are left of a part of a change, before and after it.
    before: u32,
    after: u32,
    path: String,
    number: u32,
    /// The last line was added.
    adding: bool,
}

impl Reader {
    /// `goes_on` is whether it is more of the line before, which was very
    /// long.
    fn take(&mut self, line: &str, goes_on: bool, each: &mut dyn FnMut(&str, Added<'_>)) {
        if goes_on {
            if self.adding {
                let (path, number) = (self.path.as_str(), self.number - 1);
                let text = line;
                each(&self.commit, Added::Line { path, number, text });
            }
            return;
        }
        self.adding = false;
        if self.in_message {
            if line == MESSAGE_ENDS {
                self.in_message = false;
            } else {
                each(&self.commit, Added::Message(line));
            }
            return;
        }
        // What a part of a change says is told by its count of lines, not by
        // how they look: a line that was taken away can be written as a
        // heading is.
        if self.before > 0 || self.after > 0 {
            if let Some(text) = line.strip_prefix('+') {
                let (path, number) = (self.path.as_str(), self.number);
                each(&self.commit, Added::Line { path, number, text });
                self.number = self.number.saturating_add(1);
                self.adding = true;
                self.after = self.after.saturating_sub(1);
            } else if line.starts_with('-') {
                self.before = self.before.saturating_sub(1);
            }
            return;
        }
        if let Some(commit) = line.strip_prefix(COMMIT) {
            commit.clone_into(&mut self.commit);
            self.in_message = true;
        } else if line.starts_with(':') {
            if let Some(path) = named(line) {
                each(&self.commit, Added::Path(path));
            }
        } else if let Some(path) = line.strip_prefix("+++ ") {
            // One with a space in it ends with a tab.
            let path = path.strip_suffix('\t').unwrap_or(path);
            // A file that goes away adds nothing, and has no name here.
            let path = unquoted(path).strip_prefix("b/").unwrap_or_default();
            path.clone_into(&mut self.path);
        } else if let Some(path) = not_shown(line) {
            each(&self.commit, Added::Unread(path));
        } else if let Some((before, after, number)) = part(line) {
            (self.before, self.after, self.number) = (before, after, number);
        }
    }
}

/// A path without the quotes that git puts around one with a character which is
/// not to be printed.
fn unquoted(path: &str) -> &str {
    let inside = path
        .strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'));
    inside.unwrap_or(path)
}

/// The name that a file has from now on, in the list of what a commit changes:
/// `:100644 100644 2c8eac4 489ce0f R100`, then its paths, each after a tab.
/// Nothing for one that goes away.
fn named(line: &str) -> Option<&str> {
    let (about, paths) = line.split_once('\t')?;
    let goes_away = about.ends_with(" D");
    let path = paths.rsplit('\t').next()?;
    (!goes_away).then(|| unquoted(path))
}

/// The path of a file that git says no more of than that it changed: `Binary
/// files a/x and b/x differ`. Nothing for one that goes away.
fn not_shown(line: &str) -> Option<&str> {
    let paths = line
        .strip_prefix("Binary files ")?
        .strip_suffix(" differ")?;
    let last = |and: &str| Some(paths.rfind(and)? + " and ".len());
    let at = last(" and b/").or_else(|| last(" and \"b/"))?;
    unquoted(&paths[at..]).strip_prefix("b/")
}

/// How many lines a part of a change takes away and adds, and the number of
/// the first one it adds: `@@ -12,3 +12,4 @@`.
fn part(line: &str) -> Option<(u32, u32, u32)> {
    let mut words = line.strip_prefix("@@ ")?.split(' ');
    let mut extent = |sign: char| {
        let extent = words.next()?.strip_prefix(sign)?;
        let (first, count) = extent.split_once(',').unwrap_or((extent, "1"));
        Some((first.parse::<u32>().ok()?, count.parse::<u32>().ok()?))
    };
    let (_, before) = extent('-')?;
    let (number, after) = extent('+')?;
    Some((before, after, number))
}

/// The lines of what is read, whatever they hold, with whether each is more of
/// the one before.
fn lines(from: impl io::Read, mut each: impl FnMut(&str, bool)) -> io::Result<()> {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    let mut goes_on = false;
    loop {
        line.clear();
        if from
            .by_ref()
            .take(LINE_BYTES)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        let ends = line.last() == Some(&b'\n');
        if ends {
            line.pop();
        }
        each(&String::from_utf8_lossy(&line), goes_on);
        goes_on = !ends;
    }
}

impl GitCli {
    /// The commits that `remote` lacks of those that lead to `commit`, as
    /// `git log` takes them. Nothing when it has them all.
    pub(crate) fn list_not_on(
        &self,
        directory: &Path,
        commit: &str,
        remote: &str,
    ) -> Result<Vec<String>, GitError> {
        let remotes = format!("--remotes={remote}");
        let args = ["rev-list", "--boundary", commit, "--not", &remotes];
        let output = self.git(Some(directory), args)?;
        refusal(&output)?;
        let listed = String::from_utf8_lossy(&output.stdout);
        // Those the remote has, that the others come right after.
        let known = |line: &&str| line.starts_with('-');
        if !listed.lines().any(|line| !known(&line)) {
            return Ok(Vec::new());
        }
        let known = listed.lines().filter(known).take(NAMED_COMMITS);
        Ok([commit.to_owned()]
            .into_iter()
            .chain(known.map(|line| line.replacen('-', "^", 1)))
            .collect())
    }

    pub(crate) fn read_added(
        &self,
        directory: &Path,
        commits: &[String],
        within: Duration,
        each: &mut dyn FnMut(&str, Added<'_>),
    ) -> Result<(), GitError> {
        let version = self.check_version()?;
        let mut command = self.command(Some(directory));
        if version >= KNOWS_ATTR_SOURCE {
            // The attributes of a tree that is empty: a file whose own say that
            // its lines are not shown can be read all the same.
            let empty = self.git(Some(directory), ["hash-object", "-t", "tree", "--stdin"])?;
            refusal(&empty)?;
            let empty = String::from_utf8_lossy(&empty.stdout).trim().to_owned();
            command.arg(format!("--attr-source={empty}"));
        }
        command
            .args([
                "-c",
                "core.quotePath=false",
                "log",
                // The names too: a patch has none for a file that is empty.
                "--raw",
                "--patch",
                "--unified=0",
                // What a merge adds is what its sides do not make by
                // themselves.
                "--diff-merges=remerge",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-show-signature",
                "--find-renames",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--format=%x01%H%n%B%n%x02",
                "--end-of-options",
            ])
            .args(commits)
            .arg("--")
            .process_group(0)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = self.spawn(command)?;
        let stdout = child.stdout.take();
        // It is ended when it takes too long, which ends what is read.
        let group = rustix::process::Pid::from_raw(child.id().cast_signed());
        let (done, is_done) = mpsc::channel::<()>();
        let watch = thread::Builder::new()
            .name("gypaete-git-limit".to_owned())
            .spawn(move || {
                let late = is_done.recv_timeout(within) == Err(mpsc::RecvTimeoutError::Timeout);
                if late && let Some(group) = group {
                    let _ =
                        rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
                }
                late
            });
        let mut reader = Reader::default();
        let read = stdout.map_or(Ok(()), |stdout| {
            lines(stdout, |line, goes_on| reader.take(line, goes_on, each))
        });
        // Until it was waited for, its number is its own.
        drop(done);
        let late = watch.is_ok_and(|watch| watch.join().unwrap_or(false));
        let ended = child.wait().map_err(GitError::Run)?;
        if late {
            return Err(GitError::NoAnswer { after: within });
        }
        read.map_err(GitError::Run)?;
        if ended.success() {
            Ok(())
        } else {
            Err(GitError::Refused("these commits cannot be read".to_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(written: &str) -> Vec<String> {
        let mut told = Vec::new();
        let mut reader = Reader::default();
        lines(written.as_bytes(), |line, goes_on| {
            reader.take(line, goes_on, &mut |commit, added| {
                told.push(match added {
                    Added::Message(text) => format!("{commit} says {text}"),
                    Added::Path(path) => format!("{commit} has {path}"),
                    Added::Unread(path) => format!("{commit} hides {path}"),
                    Added::Line { path, number, text } => {
                        format!("{commit} {path}:{number} {text}")
                    }
                });
            });
        })
        .expect("it is read");
        told
    }

    #[test]
    fn what_a_commit_adds_is_told_line_by_line() {
        let written = "\u{1}c1\nfix: one\n\n\u{2}\n\n:100644 100644 1 2 M\ta\n\
            :100644 000000 3 0 D\tgone\n:100644 100644 4 4 R100\told\ta b\n\
            :000000 100644 0 5 A\t\"c\\n\"\n\ndiff --git a/a b/a\nindex 1..2 100644\n\
            --- a/a\n+++ b/a\n@@ -1 +1,2 @@ fn\n--- a/not a heading\n+++ b/an added line\n+two\n\
            @@ -9,0 +11 @@\n+three\n\\ No newline at end of file\n\
            diff --git a/gone b/gone\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-was\n\
            diff --git a/a b b/a b\n--- /dev/null\n+++ b/a b\t\n@@ -0,0 +1 @@\n+new\n\
            Binary files a/x and b/y and b/y differ\nBinary files a/gone and /dev/null differ\n\
            Binary files /dev/null and \"b/c\\n\" differ\n\
            \u{1}c2\nsecond\n\u{2}\n";
        assert_eq!(
            told(written),
            [
                "c1 says fix: one",
                "c1 says ",
                "c1 has a",
                "c1 has a b",
                "c1 has c\\n",
                "c1 a:1 ++ b/an added line",
                "c1 a:2 two",
                "c1 a:11 three",
                "c1 a b:1 new",
                "c1 hides y",
                "c1 hides c\\n",
                "c2 says second",
            ]
        );
    }

    #[test]
    fn a_very_long_line_is_one_line() {
        let long = "x".repeat(LINE_BYTES as usize + 10);
        let written =
            format!("\u{1}c\nm\n\u{2}\n--- a/a\n+++ b/a\n@@ -0,0 +1,2 @@\n+{long}\n+after\n");
        let told = told(&written);
        assert!(told[1].starts_with("c a:1 xxx") && told[2].starts_with("c a:1 xxx"));
        assert_eq!(told[3..], ["c a:2 after"]);
    }

    #[test]
    fn a_part_of_a_change_says_where_it_is() {
        assert_eq!(part("@@ -12,3 +14,4 @@ fn x()"), Some((3, 4, 14)));
        assert_eq!(part("@@ -1 +1 @@"), Some((1, 1, 1)));
        assert_eq!(part("+++ b/x"), None);
        assert_eq!(part("@@ nothing"), None);
    }
}
