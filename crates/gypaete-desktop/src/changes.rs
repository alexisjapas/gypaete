//! What changed in a worktree, as rows to be read from top to bottom: the
//! files, and the lines of each under it (ADR 0032).
//!
//! The files are all known at once; the lines of one are only asked for
//! when they are about to be looked at, part by part. This holds what came,
//! what is folded, and what the user has to say of it, with nothing of the
//! window in it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::SharedString;
use gypaete_client::{
    ChangedFile, ChangedLine, ChangedLines, FileChange, FileExtent, LineChange, WorktreeChanges,
};

use crate::comments::{Comment, Quoted};

/// A file with more changed lines than this is folded until it is asked
/// for: most of the time a program wrote it.
const LONG: u64 = 1000;

/// No more lines of a file than this are read. Nobody reads as many, and all
/// of them are kept while the changes are shown.
const LONGEST: usize = 50_000;

/// How many columns a tab goes to a multiple of.
const TAB: usize = 4;

/// One row, from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Row {
    /// What follows is committed, or is not.
    Section {
        uncommitted: bool,
    },
    /// A file, by its place among them: its lines are the rows after it,
    /// unless it is folded.
    File(usize),
    Line {
        file: usize,
        line: usize,
    },
    /// What the user says, under the last of the lines it is about. When
    /// they are not there any more it is `lost`: it comes after the name of
    /// the file, or before everything when the file is gone too.
    Comment {
        file: Option<usize>,
        id: u64,
        lost: bool,
    },
    /// There is more of the file, which is to be asked for.
    Unread(usize),
    /// Why there is no line to show.
    Note(usize),
    /// There are files that are not told of.
    LeftOut,
}

impl Row {
    /// The file it is about, or of.
    pub(crate) fn file(self) -> Option<usize> {
        match self {
            Self::File(file) | Self::Line { file, .. } | Self::Unread(file) | Self::Note(file) => {
                Some(file)
            }
            Self::Comment { file, .. } => file,
            Self::Section { .. } | Self::LeftOut => None,
        }
    }
}

/// How far the lines of a file were read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Reading {
    /// There is more after those that are here.
    Unread,
    /// Those that are here may be out of date: they are read again from the
    /// first, and shown until then.
    Stale,
    Whole,
    /// There is more, which is too much to be shown.
    Enough,
    /// They cannot be read, and why.
    Refused(String),
}

/// A line, ready to be drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) kind: LineChange,
    pub(crate) old: u32,
    pub(crate) new: u32,
    /// What is drawn: with spaces for tabs, and what cannot be seen made
    /// visible.
    pub(crate) shown: SharedString,
    /// What it is.
    text: SharedString,
}

/// A file that changed, with what is known of its lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct File {
    pub(crate) file: ChangedFile,
    pub(crate) folded: bool,
    pub(crate) lines: Vec<Line>,
    /// How many lines the daemon sent: those that are passed over when more
    /// are asked for.
    read: u64,
    reading: Reading,
}

impl File {
    fn new(file: ChangedFile) -> Self {
        let changed = match file.extent {
            FileExtent::Lines { added, removed } => added.saturating_add(removed),
            FileExtent::Binary | FileExtent::Large => 0,
        };
        Self {
            folded: changed > LONG,
            lines: Vec::new(),
            read: 0,
            reading: if changed > 0 {
                Reading::Unread
            } else {
                Reading::Whole
            },
            file,
        }
    }

    /// Whether they are the same file, whatever became of it since.
    fn is(&self, file: &ChangedFile) -> bool {
        self.file.path == file.path && self.file.uncommitted == file.uncommitted
    }

    /// Why no line is shown, for one that has none.
    pub(crate) fn note(&self) -> String {
        if let Reading::Refused(reason) = &self.reading {
            return format!("Its lines cannot be read: {reason}");
        }
        if self.reading == Reading::Enough {
            return format!(
                "It goes on: only its first {} lines are shown here",
                self.lines.len()
            );
        }
        let (before, after) = self.file.modes;
        let words = match self.file.extent {
            FileExtent::Binary if after == SUBMODULE => "Another repository",
            FileExtent::Binary => "A binary file: it has no lines to show",
            FileExtent::Large => "Too large to be shown here",
            FileExtent::Lines { .. } => match self.file.kind {
                FileChange::Added => "An empty file",
                FileChange::Deleted => "It was empty",
                FileChange::Renamed => "Renamed, with nothing changed in it",
                FileChange::Modified if before != after => "Nothing changed in its lines",
                FileChange::Modified | FileChange::Conflicted => "No line to show",
            },
        };
        words.to_owned()
    }

    /// The last of the lines a comment is about: where they were, or else
    /// the only other place they are.
    fn line_of(&self, comment: &Comment) -> Option<usize> {
        let is =
            |line: &Line, quoted: &Quoted| line.kind == quoted.kind && line.text == quoted.text;
        let is_at = |line: &Line, quoted: &Quoted| line.old == quoted.old && line.new == quoted.new;
        let mut found = None;
        let mut many = false;
        for (start, lines) in self.lines.windows(comment.lines.len().max(1)).enumerate() {
            let mut both = lines.iter().zip(&comment.lines);
            if !both.clone().all(|(line, quoted)| is(line, quoted)) {
                continue;
            }
            let last = start + lines.len() - 1;
            if both.all(|(line, quoted)| is_at(line, quoted)) {
                return Some(last);
            }
            many |= found.replace(last).is_some();
        }
        found.filter(|_| !many)
    }

    /// How many digits the largest number of its lines has.
    pub(crate) fn digits(&self) -> usize {
        // They only get larger.
        let last = self.lines.iter().rev().take(8);
        let largest = last.map(|line| line.old.max(line.new)).max().unwrap_or(0);
        largest.checked_ilog10().unwrap_or(0) as usize + 1
    }
}

const PROGRAM: u32 = 0o100_755;
const LINK: u32 = 0o120_000;
const SUBMODULE: u32 = 0o160_000;

/// What became of a file, in a few words, when it is more than a change of
/// its lines.
pub(crate) fn in_words(file: &ChangedFile) -> Vec<String> {
    let mut words = Vec::new();
    match file.kind {
        FileChange::Modified => {}
        FileChange::Added => words.push("new".to_owned()),
        FileChange::Deleted => words.push("deleted".to_owned()),
        FileChange::Renamed => words.push(format!("was {}", file.old_path)),
        FileChange::Conflicted => words.push("in conflict".to_owned()),
    }
    let (before, after) = file.modes;
    match (before, after) {
        (_, LINK) if before != LINK => words.push("link".to_owned()),
        (_, SUBMODULE) if before != SUBMODULE => words.push("repository".to_owned()),
        (_, PROGRAM) if before != PROGRAM => words.push("executable".to_owned()),
        (PROGRAM, after) if after != 0 => words.push("no longer executable".to_owned()),
        _ => {}
    }
    words
}

/// The lines of a file that are asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) file: ChangedFile,
    pub(crate) skip: u64,
    /// Which list of files it was asked for.
    listed: u64,
}

/// Rows that took the place of others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Replaced {
    pub(crate) rows: Range<usize>,
    pub(crate) by: usize,
}

/// What stays the same of a row when the files are listed again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    path: String,
    uncommitted: bool,
    line: Option<usize>,
    comment: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Changes {
    /// All but the files.
    pub(crate) told: WorktreeChanges,
    pub(crate) files: Vec<File>,
    rows: Vec<Row>,
    /// How many times the files were listed.
    listed: u64,
    comments: Vec<Comment>,
    /// The comment that is being written.
    edited: Option<u64>,
}

impl Changes {
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Takes the files as they are now. What was folded stays so, and lines
    /// that cannot have changed are kept; the others are shown until they
    /// are read again.
    pub(crate) fn update(&mut self, mut told: WorktreeChanges) {
        let files = std::mem::take(&mut told.files);
        let same_commits = told.base == self.told.base && told.head == self.told.head;
        let mut known = std::mem::take(&mut self.files);
        self.files = files
            .into_iter()
            .map(|file| {
                let Some(at) = known.iter().position(|known| known.is(&file)) else {
                    return File::new(file);
                };
                let before = known.swap_remove(at);
                if before.file == file && same_commits && !file.uncommitted {
                    return match before.reading {
                        // Perhaps it can be now.
                        Reading::Refused(_) => File {
                            folded: before.folded,
                            ..File::new(file)
                        },
                        _ => before,
                    };
                }
                let now = File::new(file);
                if now.reading == Reading::Whole {
                    return File {
                        folded: before.folded,
                        ..now
                    };
                }
                let was_read = !before.lines.is_empty();
                File {
                    folded: before.folded,
                    lines: before.lines,
                    read: before.read,
                    reading: if was_read {
                        Reading::Stale
                    } else {
                        Reading::Unread
                    },
                    file: now.file,
                }
            })
            .collect();
        self.told = told;
        self.listed += 1;
        self.rows = self.lay_out();
    }

    /// The files a comment can be on. What was not committed when it was
    /// written can be by now, and the other way round.
    fn files_of(&self, comment: &Comment) -> impl Iterator<Item = usize> + use<> {
        let of = |uncommitted: bool| {
            let mut files = self.files.iter();
            files.position(|file| {
                file.file.path == comment.path && file.file.uncommitted == uncommitted
            })
        };
        let files = [of(comment.uncommitted), of(!comment.uncommitted)];
        files.into_iter().flatten()
    }

    /// Where a comment goes: the file, and the line it is under. `None` for
    /// one of a file that is folded, or whose lines are still to be read.
    fn place(&self, comment: &Comment) -> Option<(Option<usize>, Option<usize>)> {
        let mut files = self.files_of(comment).peekable();
        let Some(&first) = files.peek() else {
            return Some((None, None));
        };
        let found = files.find_map(|file| Some((file, self.files[file].line_of(comment)?)));
        let (file, line) = match found {
            Some((file, line)) => (file, Some(line)),
            None => (first, None),
        };
        let is_read = line.is_some() || self.files[file].reading != Reading::Unread;
        let is_there = is_read || self.edited == Some(comment.id);
        (is_there && !self.files[file].folded).then_some((Some(file), line))
    }

    fn lay_out(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut section = None;
        let mut under: HashMap<(usize, Option<usize>), Vec<Row>> = HashMap::new();
        for comment in &self.comments {
            let Some((file, line)) = self.place(comment) else {
                continue;
            };
            let row = Row::Comment {
                file,
                id: comment.id,
                lost: line.is_none(),
            };
            match file {
                Some(file) => under.entry((file, line)).or_default().push(row),
                None => rows.push(row),
            }
        }
        for (index, file) in self.files.iter().enumerate() {
            let uncommitted = file.file.uncommitted;
            if section != Some(uncommitted) {
                section = Some(uncommitted);
                rows.push(Row::Section { uncommitted });
            }
            rows.push(Row::File(index));
            if file.folded {
                continue;
            }
            rows.extend(under.remove(&(index, None)).unwrap_or_default());
            if under.is_empty() {
                rows.extend((0..file.lines.len()).map(|line| Row::Line { file: index, line }));
            } else {
                for line in 0..file.lines.len() {
                    rows.push(Row::Line { file: index, line });
                    rows.extend(under.remove(&(index, Some(line))).unwrap_or_default());
                }
            }
            match file.reading {
                Reading::Unread => rows.push(Row::Unread(index)),
                Reading::Refused(_) | Reading::Enough => rows.push(Row::Note(index)),
                Reading::Whole if file.lines.is_empty() => rows.push(Row::Note(index)),
                Reading::Whole | Reading::Stale => {}
            }
        }
        if self.told.left_out > 0 {
            rows.push(Row::LeftOut);
        }
        rows
    }

    /// Lays the rows out again, and says which ones changed.
    fn lay_out_again(&mut self) -> Replaced {
        let rows = self.lay_out();
        let same = |(one, other): &(&Row, &Row)| one == other;
        let before = self.rows.iter().zip(&rows).take_while(same).count();
        let after = self.rows[before..]
            .iter()
            .rev()
            .zip(rows[before..].iter().rev())
            .take_while(same)
            .count();
        let replaced = Replaced {
            rows: before..self.rows.len() - after,
            by: rows.len() - after - before,
        };
        self.rows = rows;
        replaced
    }

    /// What is to be asked of a file that is looked at: nothing when all
    /// that is shown of it is there.
    pub(crate) fn to_ask(&self, file: usize) -> Option<Asked> {
        let of = self.files.get(file).filter(|file| !file.folded)?;
        let skip = match of.reading {
            Reading::Unread => of.read,
            Reading::Stale => 0,
            Reading::Whole | Reading::Enough | Reading::Refused(_) => return None,
        };
        Some(Asked {
            file: of.file.clone(),
            skip,
            listed: self.listed,
        })
    }

    /// Takes the lines that were asked for, or why they cannot be read.
    /// `None` when they are of no use any more: the files were listed again.
    /// Otherwise the rows that changed, and the file whose rows they are.
    pub(crate) fn take(
        &mut self,
        asked: &Asked,
        read: Result<ChangedLines, String>,
    ) -> Option<(usize, Replaced)> {
        if asked.listed != self.listed {
            return None;
        }
        let index = self.files.iter().position(|file| file.file == asked.file)?;
        let file = &mut self.files[index];
        if asked.skip == 0 {
            file.lines.clear();
            file.read = 0;
        }
        match read {
            Ok(read) => {
                // Without any, asking again would never end.
                let more = read.more && !read.lines.is_empty();
                file.read += read.lines.len() as u64;
                file.lines
                    .extend(read.lines.into_iter().filter(is_shown).map(line));
                file.reading = match more {
                    true if file.lines.len() >= LONGEST => Reading::Enough,
                    true => Reading::Unread,
                    false => Reading::Whole,
                };
            }
            Err(reason) => file.reading = Reading::Refused(reason),
        }
        Some((index, self.lay_out_again()))
    }

    /// Folds a file, or unfolds it.
    pub(crate) fn fold(&mut self, file: usize, folded: bool) -> Replaced {
        if let Some(file) = self.files.get_mut(file) {
            file.folded = folded;
        }
        self.lay_out_again()
    }

    /// What is to be asked first for who looks at the row `top`: the lines of
    /// the first file, among the next `rows`, that misses some.
    pub(crate) fn to_ask_from(&self, top: usize, rows: usize) -> Option<Asked> {
        let mut last = None;
        let next = self.rows.iter().skip(top).take(rows);
        next.filter_map(|row| row.file())
            .filter(|file| last.replace(*file) != Some(*file))
            .find_map(|file| self.to_ask(file))
    }

    /// The rows of a file, itself included.
    pub(crate) fn rows_of(&self, file: usize) -> Range<usize> {
        let of = |row: &Row| row.file() == Some(file);
        let Some(start) = self.rows.iter().position(of) else {
            return 0..0;
        };
        let count = self.rows[start..].iter().take_while(|row| of(row)).count();
        start..start + count
    }

    pub(crate) fn comments(&self) -> &[Comment] {
        &self.comments
    }

    pub(crate) fn comment(&self, id: u64) -> Option<&Comment> {
        self.comments.iter().find(|comment| comment.id == id)
    }

    /// How many comments there are on a file.
    pub(crate) fn comments_on(&self, file: usize) -> usize {
        let on = |comment: &&Comment| self.files_of(comment).next() == Some(file);
        self.comments.iter().filter(on).count()
    }

    /// The comments that say something, from top to bottom.
    pub(crate) fn in_order(&self) -> Vec<Comment> {
        let place = |comment: &Comment| {
            let is_it = |row: &Row| matches!(row, Row::Comment { id, .. } if *id == comment.id);
            let folded = || Some(self.rows_of(self.files_of(comment).next()?).start);
            self.rows.iter().position(is_it).or_else(folded)
        };
        let mut comments = self.comments.clone();
        comments.retain(|comment| !comment.words.is_empty());
        comments.sort_by_cached_key(place);
        comments
    }

    /// Takes the comments that were made before.
    pub(crate) fn set_comments(&mut self, comments: Vec<Comment>) -> Replaced {
        self.comments = comments;
        self.edited = None;
        self.lay_out_again()
    }

    /// Makes room for a comment on lines of a file, which is written next.
    /// Returns what tells it from the others.
    pub(crate) fn comment_on(&mut self, file: usize, lines: Range<usize>) -> (u64, Replaced) {
        let id = self.comments.iter().map(|comment| comment.id).max();
        let id = id.map_or(1, |last| last + 1);
        let of = &self.files[file];
        let quoted = of.lines[lines].iter().map(|line| Quoted {
            kind: line.kind,
            old: line.old,
            new: line.new,
            text: line.text.to_string(),
        });
        let comment = Comment {
            id,
            path: of.file.path.clone(),
            uncommitted: of.file.uncommitted,
            lines: quoted.collect(),
            words: String::new(),
        };
        self.comments.push(comment);
        self.edited = Some(id);
        (id, self.lay_out_again())
    }

    /// Says which comment is being written, if one is.
    pub(crate) fn edit(&mut self, id: Option<u64>) {
        self.edited = id;
    }

    /// Takes what a comment says. One that says nothing is no comment.
    pub(crate) fn write(&mut self, id: u64, words: &str) -> Replaced {
        let words = words.trim();
        self.comments
            .retain(|comment| comment.id != id || !words.is_empty());
        if let Some(comment) = self.comments.iter_mut().find(|comment| comment.id == id) {
            words.clone_into(&mut comment.words);
        }
        self.lay_out_again()
    }

    /// What tells a row from the others once the files are listed again.
    pub(crate) fn mark(&self, row: Row) -> Option<Mark> {
        if let Row::Comment { id, .. } = row {
            let comment = self.comment(id)?;
            return Some(Mark {
                path: comment.path.clone(),
                uncommitted: comment.uncommitted,
                line: None,
                comment: Some(id),
            });
        }
        let file = &self.files.get(row.file()?)?.file;
        Some(Mark {
            path: file.path.clone(),
            uncommitted: file.uncommitted,
            line: match row {
                Row::Line { line, .. } => Some(line),
                _ => None,
            },
            comment: None,
        })
    }

    /// Where a row is now, or the closest to it that is left of its file.
    pub(crate) fn find(&self, mark: &Mark) -> Option<usize> {
        let is_it = |row: &Row| matches!(row, Row::Comment { id, .. } if Some(*id) == mark.comment);
        if let Some(at) = self.rows.iter().position(is_it) {
            return Some(at);
        }
        let file = self.files.iter().position(|file| {
            file.file.path == mark.path && file.file.uncommitted == mark.uncommitted
        })?;
        let rows = self.rows_of(file);
        let Some(line) = mark.line else {
            return Some(rows.start);
        };
        // The comments and the name of the file come before some of them.
        let further = self.rows[rows.clone()]
            .iter()
            .rposition(|row| matches!(row, Row::Line { line: other, .. } if *other <= line));
        Some(rows.start + further.unwrap_or(0))
    }

    /// How many files changed, and how many lines came and went in all.
    pub(crate) fn totals(&self) -> (u64, u64, u64) {
        // One that is in both parts is one file.
        let paths: HashSet<&str> = self.files.iter().map(|file| &*file.file.path).collect();
        let count = paths.len() as u64 + self.told.left_out;
        let mut lines = (0_u64, 0_u64);
        for file in &self.files {
            if let FileExtent::Lines { added, removed } = file.file.extent {
                lines.0 = lines.0.saturating_add(added);
                lines.1 = lines.1.saturating_add(removed);
            }
        }
        (count, lines.0, lines.1)
    }
}

/// Whether a line says something: what follows is further down in the file,
/// but for the start of it.
fn is_shown(line: &ChangedLine) -> bool {
    line.kind != LineChange::Hunk || line.old > 1 || line.new > 1
}

fn line(line: ChangedLine) -> Line {
    // A line that ends as Windows ends them: said where it can be what
    // changed.
    let text = match line.text.strip_suffix('\r') {
        Some(text) if line.kind == LineChange::Context => text,
        _ => &line.text,
    };
    let mut shown = visible(text);
    if line.cut {
        shown.push('…');
    }
    let shown = SharedString::from(shown);
    Line {
        kind: line.kind,
        old: line.old,
        new: line.new,
        // Most of the time they are the same, and kept once.
        text: if *shown == line.text {
            shown.clone()
        } else {
            line.text.into()
        },
        shown,
    }
}

/// A text with nothing hidden in it: tabs are spaces, and characters that
/// draw nothing, or that change the order of the others, are named.
fn visible(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut column = 0;
    for character in text.chars() {
        match character {
            '\t' => {
                let spaces = TAB - column % TAB;
                shown.extend(std::iter::repeat_n(' ', spaces));
                column += spaces;
                continue;
            }
            // Each has a picture of its own.
            '\0'..='\u{1f}' => {
                shown.push(char::from_u32(0x2400 + u32::from(character)).unwrap_or('�'));
            }
            '\u{7f}'..='\u{9f}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => {
                shown.push_str(&format!("‹U+{:04X}›", u32::from(character)));
            }
            _ => shown.push(character),
        }
        column += 1;
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, added: u64, uncommitted: bool) -> ChangedFile {
        ChangedFile {
            path: path.to_owned(),
            extent: FileExtent::Lines { added, removed: 0 },
            uncommitted,
            modes: (0o100_644, 0o100_644),
            ..ChangedFile::default()
        }
    }

    fn told(head: &str, files: Vec<ChangedFile>) -> WorktreeChanges {
        WorktreeChanges {
            base: "1".to_owned(),
            head: head.to_owned(),
            files,
            ..WorktreeChanges::default()
        }
    }

    fn lines(range: Range<u32>, more: bool) -> ChangedLines {
        ChangedLines {
            lines: range
                .map(|number| ChangedLine {
                    kind: LineChange::Added,
                    new: number,
                    text: format!("line {number}"),
                    ..ChangedLine::default()
                })
                .collect(),
            more,
        }
    }

    fn row(file: usize, line: usize) -> Row {
        Row::Line { file, line }
    }

    #[test]
    fn the_lines_of_a_file_come_under_it_part_by_part() {
        let mut changes = Changes::default();
        let list = told("2", vec![file("a", 4, false), file("b", 1, true)]);
        changes.update(list);
        let committed = Row::Section { uncommitted: false };
        let uncommitted = Row::Section { uncommitted: true };
        assert_eq!(
            changes.rows(),
            [
                committed,
                Row::File(0),
                Row::Unread(0),
                uncommitted,
                Row::File(1),
                Row::Unread(1),
            ]
        );
        let asked = changes.to_ask(0).expect("there is something to read");
        assert_eq!(asked.skip, 0);
        let (index, replaced) = changes
            .take(&asked, Ok(lines(1..3, true)))
            .expect("they are of use");
        assert_eq!(index, 0);
        assert_eq!(replaced, Replaced { rows: 2..2, by: 2 });
        let asked = changes.to_ask(0).expect("there is more");
        assert_eq!(asked.skip, 2);
        let (_, replaced) = changes
            .take(&asked, Ok(lines(3..5, false)))
            .expect("they are of use");
        assert_eq!(replaced, Replaced { rows: 4..5, by: 2 });
        assert_eq!(
            changes.rows()[1..7],
            [
                Row::File(0),
                row(0, 0),
                row(0, 1),
                row(0, 2),
                row(0, 3),
                uncommitted
            ]
        );
        assert_eq!(changes.to_ask(0), None);
        assert_eq!(changes.rows_of(0), 1..6);

        // Folded, it is one row, and unfolded it is as it was.
        assert_eq!(changes.fold(0, true), Replaced { rows: 2..6, by: 0 });
        assert_eq!(changes.rows_of(0), 1..2);
        assert_eq!(changes.fold(0, false), Replaced { rows: 2..2, by: 4 });

        // What cannot be read says why, and is not asked for again.
        let asked = changes.to_ask(1).expect("there is something to read");
        changes.take(&asked, Err("it is gone".to_owned()));
        assert_eq!(changes.rows().last(), Some(&Row::Note(1)));
        assert!(changes.files[1].note().ends_with("it is gone"));
        assert_eq!(changes.to_ask(1), None);
    }

    #[test]
    fn what_is_looked_at_is_asked_for_first() {
        let mut changes = Changes::default();
        let files = ["a", "b", "c"].map(|name| file(name, 3, false));
        changes.update(told("2", files.to_vec()));
        let first = |changes: &Changes, top, rows| {
            let asked = changes.to_ask_from(top, rows);
            asked.map(|asked| asked.file.path)
        };
        assert_eq!(first(&changes, 0, 9).as_deref(), Some("a"));
        assert_eq!(first(&changes, 3, 9).as_deref(), Some("b"));
        let asked = changes.to_ask(0).expect("there is something to read");
        // The first line says where the file starts: it is not shown, and
        // was read all the same.
        let mut read = lines(1..4, true);
        read.lines.insert(
            0,
            ChangedLine {
                kind: LineChange::Hunk,
                new: 1,
                ..ChangedLine::default()
            },
        );
        changes.take(&asked, Ok(read));
        assert_eq!(changes.files[0].lines.len(), 3);
        assert_eq!(changes.to_ask(0).map(|asked| asked.skip), Some(4));
        let asked = changes.to_ask(0).expect("there is more");
        changes.take(&asked, Ok(lines(4..5, false)));
        assert_eq!(first(&changes, 0, 9).as_deref(), Some("b"));
        // Not what is further than what is looked at.
        assert_eq!(first(&changes, 0, 5), None);

        // It ends somewhere.
        let asked = changes.to_ask(1).expect("there is something to read");
        changes.take(&asked, Ok(lines(1..LONGEST as u32 + 1, true)));
        assert_eq!(changes.to_ask(1), None);
        assert!(changes.files[1].note().contains("first 50000 lines"));
        let last = changes.rows_of(1).end - 1;
        assert_eq!(changes.rows()[last], Row::Note(1));
    }

    #[test]
    fn what_cannot_have_changed_is_kept_when_the_files_are_listed_again() {
        let mut changes = Changes::default();
        let files = || vec![file("a", 2, false), file("b", 1, true)];
        changes.update(told("2", files()));
        for index in 0..2 {
            let asked = changes.to_ask(index).expect("there is something to read");
            changes.take(&asked, Ok(lines(1..3, false)));
        }
        let mark = changes.mark(row(1, 1)).expect("a line of a file");
        let late = Asked {
            skip: 0,
            ..changes.to_ask(0).unwrap_or(Asked {
                file: file("a", 2, false),
                skip: 0,
                listed: changes.listed,
            })
        };

        // The same commits: only what is not committed is read again, and
        // is there meanwhile.
        let mut more = files();
        more.insert(0, file("0", 1, false));
        changes.update(told("2", more));
        assert_eq!(changes.to_ask(1), None);
        assert_eq!(changes.to_ask(2).map(|asked| asked.skip), Some(0));
        assert_eq!(changes.files[2].lines.len(), 2);
        let found = changes.find(&mark).expect("it is still there");
        assert_eq!(changes.rows()[found], row(2, 1));
        // What was asked for before is of no use.
        assert_eq!(changes.take(&late, Ok(lines(1..9, false))), None);

        // Fewer lines than there were: the closest one is found.
        let asked = changes.to_ask(2).expect("it is read again");
        changes.take(&asked, Ok(lines(1..2, false)));
        let found = changes.find(&mark).expect("it is still there");
        assert_eq!(changes.rows()[found], row(2, 0));

        // Another commit: the lines of all can have changed.
        changes.update(told("3", files()));
        assert_eq!(changes.to_ask(0).map(|asked| asked.skip), Some(0));
        changes.update(told("3", vec![file("a", 2, false)]));
        assert_eq!(changes.find(&mark), None);
    }

    #[test]
    fn a_comment_stays_under_its_lines() {
        let mut changes = Changes::default();
        let read = |changes: &mut Changes, index: usize, range: Range<u32>| {
            let asked = changes.to_ask(index).expect("there is something to read");
            changes.take(&asked, Ok(lines(range, false)));
        };
        let comment = |file, id, lost| Row::Comment { file, id, lost };
        changes.update(told("2", vec![file("a", 5, true), file("b", 1, true)]));
        read(&mut changes, 0, 1..6);
        read(&mut changes, 1, 1..2);
        let (id, replaced) = changes.comment_on(0, 1..3);
        assert_eq!((id, replaced), (1, Replaced { rows: 5..5, by: 1 }));
        let quoted = &changes.comment(1).expect("it is there").lines;
        assert_eq!(quoted.len(), 2);
        assert_eq!((quoted[1].new, &*quoted[1].text), (3, "line 3"));
        // It says nothing yet, and then it does.
        assert_eq!(changes.in_order(), []);
        changes.edit(None);
        changes.write(1, " Why?\n");
        let (second, _) = changes.comment_on(0, 0..1);
        changes.write(second, "First.");
        let (nothing, _) = changes.comment_on(1, 0..1);
        changes.write(nothing, "  ");
        changes.edit(None);
        let ids = |changes: &Changes| {
            let comments = changes.in_order();
            comments
                .iter()
                .map(|comment| comment.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&changes), [2, 1]);
        assert_eq!(changes.comments_on(0), 2);
        assert_eq!(changes.rows_of(0), 1..9);
        let mark = changes.mark(comment(Some(0), 1, false)).expect("a row");
        assert_eq!(changes.find(&mark), Some(6));

        // It was committed meanwhile, and lines were added above.
        changes.update(told("3", vec![file("a", 7, false)]));
        assert_eq!(changes.rows()[2], Row::Unread(0));
        let asked = changes.to_ask(0).expect("there is something to read");
        let mut moved = lines(1..6, false);
        moved.lines.insert(
            0,
            ChangedLine {
                kind: LineChange::Added,
                new: 1,
                text: "above".to_owned(),
                ..ChangedLine::default()
            },
        );
        for (at, line) in moved.lines.iter_mut().enumerate() {
            line.new = at as u32 + 1;
        }
        changes.take(&asked, Ok(moved));
        assert_eq!(changes.rows()[4], comment(Some(0), 2, false));
        assert_eq!(changes.rows()[7], comment(Some(0), 1, false));

        // Its lines are gone, then the file is: it is still there.
        changes.update(told("4", vec![file("a", 1, false)]));
        read(&mut changes, 0, 1..2);
        assert_eq!(
            changes.rows()[1..],
            [
                Row::File(0),
                comment(Some(0), 1, true),
                row(0, 0),
                comment(Some(0), 2, false),
            ]
        );
        changes.fold(0, true);
        assert_eq!(changes.rows()[1..], [Row::File(0)]);
        assert_eq!(changes.in_order().len(), 2);
        changes.update(told("5", Vec::new()));
        assert_eq!(
            changes.rows(),
            [comment(None, 1, true), comment(None, 2, true)]
        );
        changes.write(1, "");
        assert_eq!(ids(&changes), [2]);
    }

    #[test]
    fn lines_that_are_there_twice_are_not_guessed() {
        let mut changes = Changes::default();
        let read = |changes: &mut Changes, numbers: [u32; 3]| {
            let asked = changes.to_ask(0).expect("there is something to read");
            let lines = numbers.map(|new| ChangedLine {
                kind: LineChange::Added,
                new,
                text: "}".to_owned(),
                ..ChangedLine::default()
            });
            let read = ChangedLines {
                lines: lines.to_vec(),
                more: false,
            };
            changes.take(&asked, Ok(read));
        };
        changes.update(told("2", vec![file("a", 3, true)]));
        read(&mut changes, [3, 6, 9]);
        let (id, _) = changes.comment_on(0, 1..2);
        changes.write(id, "Why?");
        changes.edit(None);
        let lost = |changes: &Changes| {
            let mut rows = changes.rows().iter();
            rows.any(|row| matches!(row, Row::Comment { lost: true, .. }))
        };
        assert!(!lost(&changes));
        changes.update(told("2", vec![file("a", 3, true)]));
        read(&mut changes, [4, 7, 10]);
        assert!(lost(&changes));
    }

    #[test]
    fn a_long_file_is_folded_until_it_is_asked_for() {
        let mut changes = Changes::default();
        changes.update(told("2", vec![file("lock", LONG + 1, false)]));
        assert_eq!(changes.rows().len(), 2);
        assert_eq!(changes.to_ask(0), None);
        changes.fold(0, false);
        assert!(changes.to_ask(0).is_some());
        // It stays as the user left it.
        changes.update(told("3", vec![file("lock", LONG + 2, false)]));
        assert!(!changes.files[0].folded);
    }

    #[test]
    fn a_file_without_lines_says_what_it_is() {
        let note = |kind, extent, modes| {
            let file = ChangedFile {
                kind,
                extent,
                modes,
                ..file("a", 0, false)
            };
            let mut changes = Changes::default();
            changes.update(told("2", vec![file.clone()]));
            assert_eq!(changes.rows()[1..], [Row::File(0), Row::Note(0)]);
            (changes.files[0].note(), in_words(&file).join(", "))
        };
        let none = FileExtent::default();
        let plain = 0o100_644;
        let told = |note: &str, words: &str| (note.to_owned(), words.to_owned());
        assert_eq!(
            note(FileChange::Modified, FileExtent::Binary, (plain, plain)),
            told("A binary file: it has no lines to show", "")
        );
        assert_eq!(
            note(FileChange::Added, none, (0, PROGRAM)),
            told("An empty file", "new, executable")
        );
        assert_eq!(
            note(FileChange::Modified, none, (PROGRAM, plain)),
            told("Nothing changed in its lines", "no longer executable")
        );
        assert_eq!(
            note(FileChange::Added, FileExtent::Large, (0, plain)),
            told("Too large to be shown here", "new")
        );
        assert_eq!(
            in_words(&ChangedFile {
                kind: FileChange::Deleted,
                modes: (PROGRAM, 0),
                ..ChangedFile::default()
            }),
            ["deleted"]
        );
    }

    #[test]
    fn nothing_is_hidden_in_a_line() {
        assert_eq!(visible("\tif x\t{"), "    if x    {");
        assert_eq!(visible("a\u{1b}[31m"), "a␛[31m");
        assert_eq!(visible("a\u{202e}b\u{200b}"), "a‹U+202E›b‹U+200B›");
        assert_eq!(visible("été 👩‍👩‍👧"), "été 👩‍👩‍👧");
        let ended = |kind| {
            line(ChangedLine {
                kind,
                text: "end\r".to_owned(),
                ..ChangedLine::default()
            })
            .shown
        };
        assert_eq!(ended(LineChange::Context), "end");
        assert_eq!(ended(LineChange::Added), "end␍");
    }
}
