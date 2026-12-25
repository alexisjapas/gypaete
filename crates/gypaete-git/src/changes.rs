//! What changed in a working tree: which files, and their lines.
//!
//! Both are read from git's own comparison, in the forms it keeps for
//! programs. The lines of a file are read as git writes them and no further
//! than asked, so that a file of a million lines costs what is shown of it.
//! A file git does not track is in none of its comparisons: it is read from
//! the disk, and all of it is new.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read as _};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::cli::{GitCli, refusal, said, unexpected};
use crate::{GitError, porcelain};

/// How many bytes git looks at to tell whether a file is binary, and so does
/// this: one that has a zero byte among them is.
const LOOKED_AT: usize = 8000;

/// The largest file git does not track that is read, and how much of all of
/// them together. Git compares what it tracks whatever its size.
const LARGEST: u64 = 32 << 20;
const LARGEST_TOGETHER: u64 = 256 << 20;

/// How much of what is around a change is shown with it, in lines.
const CONTEXT: &str = "--unified=3";

/// What a commit is compared to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Against<'a> {
    /// Another commit.
    Commit(&'a str),
    /// What is on the disk, whether git was told of it or not. Files that
    /// git ignores are left out.
    WorkingTree,
}

/// What became of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
    /// It is called otherwise, and may have been modified too.
    Renamed,
    /// A merge left it with a conflict.
    Conflicted,
}

/// How much of a file changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// So many lines came, and so many went.
    Lines { added: u64, removed: u64 },
    /// It is not made of lines.
    Binary,
    /// It is too large to be read.
    Large,
}

/// A file that changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Where it is, or was, from the top of the working tree. A repository
    /// that is inside this one ends with a slash.
    pub path: PathBuf,
    /// Where it was, when it was renamed.
    pub old_path: Option<PathBuf>,
    pub kind: ChangeKind,
    pub extent: Extent,
    /// What the file is for git, before and after: `0o100644` for a file,
    /// `0o100755` for a program, `0o120000` for a link, `0o160000` for a
    /// submodule, and 0 where there is none.
    pub modes: (u32, u32),
    /// Git does not track it.
    pub untracked: bool,
}

/// The files that changed, in the order of their paths.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub files: Vec<Change>,
    /// How many more there are.
    pub left_out: u64,
}

/// Which part of the lines of a file is asked for, and how much of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    /// How many lines are passed over: those that were read already.
    pub skip: u64,
    /// The most lines, and the most bytes of text in them. It ends with the
    /// first of the two.
    pub lines: usize,
    pub bytes: usize,
    /// The most bytes of one line. The rest of it is left out.
    pub line_bytes: usize,
}

/// What a line of a comparison is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// Not a line of the file: what follows is further down in it. The text
    /// is what git says it is in, as the name of a function.
    Hunk,
    /// It did not change.
    Context,
    Added,
    Removed,
    /// Not a line of the file: something git says of the one before.
    Note,
}

/// A line of a comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    /// Its number in the file before and after, from 1; 0 where it is not.
    /// For [`LineKind::Hunk`], those of the line that follows.
    pub old: u32,
    pub new: u32,
    pub text: String,
    /// It was longer.
    pub cut: bool,
}

/// Part of the lines of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub lines: Vec<Line>,
    /// There are more after them.
    pub more: bool,
}

impl GitCli {
    pub(crate) fn find_first_commits(&self, directory: &Path) -> Result<Vec<String>, GitError> {
        // A branch without a commit is not an error here: it has none.
        let head = ["rev-parse", "--verify", "--quiet", "HEAD"];
        if !self.git(Some(directory), head)?.status.success() {
            return Ok(Vec::new());
        }
        let output = self.git(
            Some(directory),
            ["rev-list", "--max-parents=0", "HEAD", "--"],
        )?;
        refusal(&output)?;
        let listed = String::from_utf8_lossy(&output.stdout);
        let commits: Vec<String> = listed.lines().map(str::to_owned).collect();
        if commits.is_empty() {
            return Err(unexpected("rev-list", &output));
        }
        Ok(commits)
    }

    pub(crate) fn find_common_ancestor(
        &self,
        directory: &Path,
        one: &str,
        other: &str,
    ) -> Result<Option<String>, GitError> {
        let args = ["merge-base", "--end-of-options", one, other];
        let output = self.git(Some(directory), args)?;
        // It answers nothing, and says nothing, when there is none.
        if output.status.code() == Some(1) && output.stderr.is_empty() {
            return Ok(None);
        }
        refusal(&output)?;
        let commit = String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned();
        if commit.is_empty() {
            return Err(unexpected("merge-base", &output));
        }
        Ok(Some(commit))
    }

    pub(crate) fn list_changes(
        &self,
        path: &Path,
        from: &str,
        against: Against<'_>,
        most: usize,
    ) -> Result<Changes, GitError> {
        let mut args = compare(&["--raw", "--numstat", "-z"]);
        args.extend(sides(from, against));
        args.push("--".into());
        let output = self.git(Some(path), args)?;
        refusal(&output)?;
        let mut files = porcelain::changes(&output.stdout)
            .ok_or_else(|| unexpected("diff --raw --numstat -z", &output))?;
        if against == Against::WorkingTree {
            self.add_what_only_the_disk_has(path, &mut files)?;
            files.sort_by(|one, other| one.path.cmp(&other.path));
        }
        let left_out = files.len().saturating_sub(most);
        files.truncate(most);
        // Only those that are told of are read.
        let mut left = LARGEST_TOGETHER;
        for change in files.iter_mut().filter(|change| change.untracked) {
            (change.extent, change.modes.1) = measure(&path.join(&change.path), &mut left);
        }
        Ok(Changes {
            files,
            left_out: left_out as u64,
        })
    }

    /// Adds to `files` those git was not told of, without what it ignores,
    /// and marks those a merge left with a conflict: compared with a commit,
    /// they are files that were modified. How much is in the first ones is
    /// not looked at yet.
    fn add_what_only_the_disk_has(
        &self,
        path: &Path,
        files: &mut Vec<Change>,
    ) -> Result<(), GitError> {
        let args = [
            "--no-optional-locks",
            "ls-files",
            "--others",
            "--exclude-standard",
            "--unmerged",
            // Each with a letter that tells them apart.
            "-t",
            "-z",
        ];
        let output = self.git(Some(path), args)?;
        refusal(&output)?;
        for listed in output.stdout.split(|byte| *byte == 0) {
            if let Some(untracked) = listed.strip_prefix(b"? ") {
                files.push(Change {
                    path: PathBuf::from(OsStr::from_bytes(untracked)),
                    old_path: None,
                    kind: ChangeKind::Added,
                    extent: Extent::Binary,
                    modes: (0, 0),
                    untracked: true,
                });
            } else if let Some(at) = listed.iter().position(|byte| *byte == b'\t') {
                let path = Path::new(OsStr::from_bytes(&listed[at + 1..]));
                for file in files.iter_mut().filter(|file| file.path == path) {
                    file.kind = ChangeKind::Conflicted;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn read_changed_lines(
        &self,
        path: &Path,
        from: &str,
        against: Against<'_>,
        file: &Change,
        part: Part,
    ) -> Result<Lines, GitError> {
        let mut taken = Taken::new(part);
        if file.untracked {
            read_new_file(&path.join(&file.path), &mut taken).map_err(GitError::Read)?;
            return Ok(taken.lines);
        }
        let mut args = compare(&["--patch", CONTEXT]);
        args.extend(sides(from, against));
        args.push("--".into());
        args.extend(file.old_path.iter().map(OsString::from));
        args.push(file.path.clone().into());
        self.check_version()?;
        let mut command = self.command(Some(path));
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut git = command.spawn().map_err(GitError::Run)?;
        let Some(written) = git.stdout.take() else {
            return Err(GitError::Run(io::ErrorKind::BrokenPipe.into()));
        };
        let read = read_patch(&mut BufReader::new(written), file.kind, &mut taken);
        // What was asked for is there: git need not write the rest, and
        // finds nobody to write it to.
        if taken.lines.more || read.is_err() {
            let _ = git.kill();
            let _ = git.wait();
            read.map_err(GitError::Run)?;
            return Ok(taken.lines);
        }
        let output = git.wait_with_output().map_err(GitError::Run)?;
        if !output.status.success() {
            return Err(GitError::Refused(said(&output.stderr)));
        }
        Ok(taken.lines)
    }
}

/// `git diff`, in a form that does not depend on what the user configured
/// for their eyes.
fn compare(form: &[&str]) -> Vec<OsString> {
    [
        // The names of files are names, whatever they look like.
        "--literal-pathspecs",
        // Nothing is written to the index, under a lock that a program
        // working there may want; what git finds there is still up to date.
        "--no-optional-locks",
        "-c",
        "diff.autoRefreshIndex=true",
        "-c",
        "diff.suppressBlankEmpty=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        "--find-renames",
        "--inter-hunk-context=0",
        "--submodule=short",
        "--ignore-submodules=none",
    ]
    .iter()
    .chain(form)
    .map(OsString::from)
    .collect()
}

/// What is compared: what follows is one name of a commit or two, whatever
/// they start with.
fn sides(from: &str, against: Against<'_>) -> Vec<OsString> {
    let mut sides = vec!["--end-of-options".into(), from.into()];
    if let Against::Commit(to) = against {
        sides.push(to.into());
    }
    sides
}

/// How much there is in a file git does not track, and what it would be for
/// git. `left` is how much can still be read of such files.
fn measure(path: &Path, left: &mut u64) -> (Extent, u32) {
    use std::os::unix::fs::PermissionsExt as _;

    let Ok(metadata) = path.symlink_metadata() else {
        // It went away meanwhile.
        return (
            Extent::Lines {
                added: 0,
                removed: 0,
            },
            0,
        );
    };
    if metadata.is_dir() {
        return (Extent::Binary, 0o160_000);
    }
    if metadata.is_symlink() {
        let one = Extent::Lines {
            added: 1,
            removed: 0,
        };
        return (one, 0o120_000);
    }
    let mode = if metadata.permissions().mode() & 0o100 == 0 {
        0o100_644
    } else {
        0o100_755
    };
    if metadata.len() > LARGEST.min(*left) {
        return (Extent::Large, mode);
    }
    *left -= metadata.len();
    let extent = match count_lines(path) {
        Ok(Some(added)) => Extent::Lines { added, removed: 0 },
        Ok(None) => Extent::Binary,
        // It is said when its lines are asked for.
        Err(_) => Extent::Lines {
            added: 0,
            removed: 0,
        },
    };
    (extent, mode)
}

/// How many lines a file has. `None` when it is binary.
fn count_lines(path: &Path) -> io::Result<Option<u64>> {
    let mut file = BufReader::with_capacity(64 << 10, File::open(path)?);
    let mut count = 0;
    let mut last = b'\n';
    let mut first = true;
    loop {
        let read = file.fill_buf()?;
        if read.is_empty() {
            break;
        }
        if std::mem::take(&mut first) && read.iter().take(LOOKED_AT).any(|byte| *byte == 0) {
            return Ok(None);
        }
        count += read.iter().filter(|byte| **byte == b'\n').count() as u64;
        last = read[read.len() - 1];
        let length = read.len();
        file.consume(length);
    }
    // The last line need not end.
    Ok(Some(count + u64::from(last != b'\n')))
}

/// What was taken of the lines of a file, up to what was asked for.
struct Taken {
    part: Part,
    passed: u64,
    bytes: usize,
    lines: Lines,
}

impl Taken {
    fn new(part: Part) -> Self {
        Self {
            part,
            passed: 0,
            bytes: 0,
            lines: Lines::default(),
        }
    }

    /// Takes the next line. Returns whether another one is wanted.
    fn take(&mut self, kind: LineKind, (old, new): (u32, u32), text: &[u8], cut: bool) -> bool {
        if self.passed < self.part.skip {
            self.passed += 1;
            return true;
        }
        let some = !self.lines.lines.is_empty();
        let full =
            self.lines.lines.len() >= self.part.lines || self.bytes + text.len() > self.part.bytes;
        // One line at least, or asking for more would never end.
        if some && full {
            self.lines.more = true;
            return false;
        }
        self.bytes += text.len();
        self.lines.lines.push(Line {
            kind,
            old,
            new,
            text: String::from_utf8_lossy(text).into_owned(),
            cut,
        });
        true
    }
}

/// Reads one line into `line`, without its end, and no more than `most`
/// bytes of it: the rest is passed over. Returns whether something was, or
/// nothing at the end.
fn read_line(from: &mut impl BufRead, line: &mut Vec<u8>, most: usize) -> io::Result<Option<bool>> {
    line.clear();
    let mut cut = false;
    let mut any = false;
    loop {
        let read = from.fill_buf()?;
        if read.is_empty() {
            break;
        }
        any = true;
        let end = read.iter().position(|byte| *byte == b'\n');
        let text = &read[..end.unwrap_or(read.len())];
        let kept = text.len().min(most.saturating_sub(line.len()));
        line.extend_from_slice(&text[..kept]);
        cut |= kept < text.len();
        let length = end.map_or(read.len(), |end| end + 1);
        from.consume(length);
        if end.is_some() {
            break;
        }
    }
    if cut {
        // Not in the middle of a character.
        let end = line.iter().rposition(|byte| byte & 0xC0 != 0x80);
        if let Some(start) = end
            && std::str::from_utf8(&line[start..]).is_err()
        {
            line.truncate(start);
        }
    }
    Ok(any.then_some(cut))
}

/// Reads a file that is all new.
fn read_new_file(path: &Path, taken: &mut Taken) -> io::Result<()> {
    let metadata = path.symlink_metadata()?;
    if metadata.is_symlink() {
        // What git keeps of a link is where it leads.
        let leads_to = path.read_link()?.into_os_string().into_vec();
        taken.take(LineKind::Added, (0, 1), &leads_to, false);
        return Ok(());
    }
    // Neither a directory, nor what would wait for somebody to write in it.
    if !metadata.is_file() || metadata.len() > LARGEST {
        return Ok(());
    }
    let mut file = BufReader::new(File::open(path)?.take(LARGEST));
    if file
        .fill_buf()?
        .iter()
        .take(LOOKED_AT)
        .any(|byte| *byte == 0)
    {
        return Ok(());
    }
    let mut line = Vec::new();
    let mut number = 0;
    while let Some(cut) = read_line(&mut file, &mut line, taken.part.line_bytes)? {
        number += 1;
        if !taken.take(LineKind::Added, (0, number), &line, cut) {
            break;
        }
    }
    Ok(())
}

/// What git says of a file before its lines.
#[derive(Default)]
struct Header {
    deleted: bool,
    renamed: bool,
}

impl Header {
    /// Whether it is that of the file that is asked for. Git takes a name for
    /// that of a directory too: where a directory took the place of a file,
    /// or the other way round, it tells of what is in it as well.
    fn is_of(&self, kind: ChangeKind) -> bool {
        match kind {
            ChangeKind::Added => !self.deleted && !self.renamed,
            ChangeKind::Deleted => self.deleted,
            ChangeKind::Renamed => self.renamed,
            // The file is on both sides: nothing else has its name. One that
            // became a link is told of as deleted, then as added.
            ChangeKind::Modified | ChangeKind::Conflicted => true,
        }
    }
}

/// Reads what `git diff --patch` writes of one file.
fn read_patch(from: &mut impl BufRead, kind: ChangeKind, taken: &mut Taken) -> io::Result<()> {
    let mut line = Vec::new();
    let mut header = Header::default();
    // The numbers of the next line, and how many are left in the hunk.
    let (mut old, mut new) = (0_u32, 0_u32);
    let (mut old_left, mut new_left) = (0_u32, 0_u32);
    let mut in_file = false;
    // The mark of the line comes before its text.
    let most = taken.part.line_bytes.saturating_add(1);
    while let Some(cut) = read_line(from, &mut line, most)? {
        let wanted = in_file && header.is_of(kind);
        if old_left > 0 || new_left > 0 {
            let (mark, text) = line.split_first().map_or((b' ', &[][..]), |(m, t)| (*m, t));
            let (kind, numbers) = match mark {
                b'+' => (LineKind::Added, (0, new)),
                b'-' => (LineKind::Removed, (old, 0)),
                b'\\' => (LineKind::Note, (0, 0)),
                _ => (LineKind::Context, (old, new)),
            };
            if matches!(kind, LineKind::Added | LineKind::Context) {
                new = new.saturating_add(1);
                new_left = new_left.saturating_sub(1);
            }
            if matches!(kind, LineKind::Removed | LineKind::Context) {
                old = old.saturating_add(1);
                old_left = old_left.saturating_sub(1);
            }
            let text = if kind == LineKind::Note {
                text.trim_ascii()
            } else {
                text
            };
            if wanted && !taken.take(kind, numbers, text, cut) {
                return Ok(());
            }
        } else if line.starts_with(b"@@ ") {
            let Some(hunk) = Hunk::read(&line) else {
                return Err(io::Error::other("git wrote a comparison that is not one"));
            };
            in_file = true;
            (old, new) = (hunk.old.0, hunk.new.0);
            (old_left, new_left) = (hunk.old.1, hunk.new.1);
            let is_wanted = header.is_of(kind);
            if is_wanted && !taken.take(LineKind::Hunk, (old, new), hunk.within, cut) {
                return Ok(());
            }
        } else if line.starts_with(b"\\") {
            // Of the last line of a hunk, which was the last of its count.
            if wanted && !taken.take(LineKind::Note, (0, 0), line[1..].trim_ascii(), cut) {
                return Ok(());
            }
        } else if line.starts_with(b"diff --git ") {
            header = Header::default();
            in_file = false;
        } else if line.starts_with(b"deleted file mode ") {
            header.deleted = true;
        } else if line.starts_with(b"rename from ") {
            header.renamed = true;
        }
    }
    Ok(())
}

/// The line that starts a hunk: `@@ -12,7 +12,9 @@ fn name()`.
struct Hunk<'a> {
    /// The number of its first line and how many it has, before and after.
    old: (u32, u32),
    new: (u32, u32),
    within: &'a [u8],
}

impl<'a> Hunk<'a> {
    fn read(line: &'a [u8]) -> Option<Self> {
        let rest = line.strip_prefix(b"@@ ")?;
        let end = rest.windows(3).position(|bytes| bytes == b" @@")?;
        let ranges = std::str::from_utf8(&rest[..end]).ok()?;
        let (old, new) = ranges.split_once(' ')?;
        // One line is told without a count.
        let range = |range: &str| {
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            Some((start.parse().ok()?, count.parse().ok()?))
        };
        Some(Self {
            old: range(old.strip_prefix('-')?)?,
            new: range(new.strip_prefix('+')?)?,
            within: rest[end + 3..].trim_ascii(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(skip: u64, lines: usize) -> Part {
        Part {
            skip,
            lines,
            bytes: 1000,
            line_bytes: 100,
        }
    }

    fn read(patch: &str, kind: ChangeKind, part: Part) -> Lines {
        let mut taken = Taken::new(part);
        read_patch(&mut patch.as_bytes(), kind, &mut taken).expect("it is read");
        taken.lines
    }

    fn shown(lines: &Lines) -> Vec<String> {
        lines
            .lines
            .iter()
            .map(|line| {
                let mark = match line.kind {
                    LineKind::Hunk => '@',
                    LineKind::Context => ' ',
                    LineKind::Added => '+',
                    LineKind::Removed => '-',
                    LineKind::Note => '\\',
                };
                format!("{mark}{}:{} {}", line.old, line.new, line.text)
            })
            .collect()
    }

    const PATCH: &str = "diff --git a/one b/one\nindex 1..2 100644\n--- a/one\n+++ b/one\n\
        @@ -3,3 +3,3 @@ fn name()\n before\n--- gone\n+++ came\n\n\
        @@ -40 +40,2 @@\n-last\n\\ No newline at end of file\n+last\n+and more\n";

    #[test]
    fn lines_have_their_numbers_whatever_they_look_like() {
        let all = read(PATCH, ChangeKind::Modified, part(0, 100));
        assert_eq!(
            shown(&all),
            [
                "@3:3 fn name()",
                " 3:3 before",
                "-4:0 -- gone",
                "+0:4 ++ came",
                // A git told to leave out the blank of an empty line.
                " 5:5 ",
                "@40:40 ",
                "-40:0 last",
                "\\0:0 No newline at end of file",
                "+0:40 last",
                "+0:41 and more",
            ]
        );
        assert!(!all.more);
    }

    #[test]
    fn lines_are_read_part_by_part() {
        let all = read(PATCH, ChangeKind::Modified, part(0, 100));
        for length in 1..=11 {
            let mut lines = Vec::new();
            loop {
                let next = read(
                    PATCH,
                    ChangeKind::Modified,
                    part(lines.len() as u64, length),
                );
                assert!(next.lines.len() <= length);
                lines.extend(next.lines);
                if !next.more {
                    break;
                }
            }
            assert_eq!(lines, all.lines, "{length} at a time");
        }
        // One line at least, however long.
        let little = Part {
            bytes: 1,
            ..part(1, 100)
        };
        assert_eq!(
            shown(&read(PATCH, ChangeKind::Modified, little)),
            [" 3:3 before"]
        );
    }

    #[test]
    fn a_long_line_is_cut_between_two_characters() {
        let long = format!("@@ -0,0 +1 @@\n+{}\n", "é".repeat(30));
        let read = |line_bytes| {
            let part = Part {
                line_bytes,
                ..part(0, 10)
            };
            read(&long, ChangeKind::Modified, part).lines[1].clone()
        };
        for (bytes, characters) in [(20, 10), (21, 10), (22, 11)] {
            let line = read(bytes);
            assert_eq!((line.text, line.cut), ("é".repeat(characters), true));
        }
        assert!(!read(60).cut);
    }

    #[test]
    fn only_the_file_that_is_asked_for_is_told_of() {
        // A directory took the place of a file.
        let patch = "diff --git a/a b/a\ndeleted file mode 100644\n@@ -1 +0,0 @@\n-file\n\
            diff --git a/a/b b/a/b\nnew file mode 100644\n@@ -0,0 +1 @@\n+inside\n";
        let deleted = read(patch, ChangeKind::Deleted, part(0, 10));
        assert_eq!(shown(&deleted), ["@1:0 ", "-1:0 file"]);
        let added = read(patch, ChangeKind::Added, part(0, 10));
        assert_eq!(shown(&added), ["@0:1 ", "+0:1 inside"]);
        // A file that became a link is both.
        let both = read(patch, ChangeKind::Modified, part(0, 10));
        assert_eq!(both.lines.len(), 4);
    }
}
