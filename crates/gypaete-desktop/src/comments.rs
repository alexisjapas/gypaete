//! What the user has to say on the lines of a change, until it is handed to
//! an agent in one message (ADR 0032). With nothing of the window in it.

use std::fmt::Write as _;

use gypaete_client::LineChange;
use serde_json::{Value, json};

/// No more lines than this are quoted for one comment: the agent has the
/// file, and is told which lines they are.
const QUOTED: usize = 60;

/// What the message starts with, as typed by the user. Plain words, on one
/// line: they are what the agent takes for the request.
pub(crate) const REQUEST: &str =
    "I read the changes of this working tree. Please deal with each of my comments:";

/// A line a comment is about, as it was when the comment was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Quoted {
    pub(crate) kind: LineChange,
    /// Its numbers before and after the change; 0 where it is not.
    pub(crate) old: u32,
    pub(crate) new: u32,
    pub(crate) text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Comment {
    /// Tells it from the others of the same place.
    pub(crate) id: u64,
    pub(crate) path: String,
    /// The lines are of what was not committed.
    pub(crate) uncommitted: bool,
    /// In the order of the file, without a hole.
    pub(crate) lines: Vec<Quoted>,
    /// What is said of them. Empty while it is being written.
    pub(crate) words: String,
}

impl Comment {
    /// Which lines it is about, in words. Those that are gone have the
    /// numbers they had before the change.
    pub(crate) fn where_it_is(&self) -> String {
        let numbers = |number: fn(&Quoted) -> u32| {
            // What says that lines are left out has numbers of its own.
            let is_line =
                |line: &&Quoted| !matches!(line.kind, LineChange::Hunk | LineChange::Note);
            let lines = self.lines.iter().filter(is_line);
            let mut numbers = lines.map(number).filter(|number| *number > 0);
            let first = numbers.next()?;
            Some((first, numbers.next_back().unwrap_or(first)))
        };
        let in_words = |(first, last): (u32, u32)| {
            if first == last {
                format!("line {first}")
            } else {
                format!("lines {first} to {last}")
            }
        };
        let is_gone = |line: &Quoted| line.kind == LineChange::Removed;
        match numbers(|line| line.new) {
            Some(after) if !self.lines.iter().all(is_gone) => in_words(after),
            _ => match numbers(|line| line.old) {
                Some(before) => format!("removed {}", in_words(before)),
                None => "lines".to_owned(),
            },
        }
    }

    /// The lines it is about, with the sign of what became of each.
    fn quote(&self) -> String {
        let mut quote = String::new();
        for line in self.lines.iter().take(QUOTED) {
            let sign = match line.kind {
                LineChange::Added => '+',
                LineChange::Removed => '-',
                LineChange::Context => ' ',
                LineChange::Hunk | LineChange::Note => {
                    quote.push_str("[...]\n");
                    continue;
                }
            };
            let _ = writeln!(quote, "{sign}{}", line.text);
        }
        if let Some(more) = self
            .lines
            .len()
            .checked_sub(QUOTED)
            .filter(|more| *more > 0)
        {
            let _ = writeln!(quote, "[{more} more lines]");
        }
        quote
    }

    pub(crate) fn to_json(&self) -> Value {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|line| json!([sign_of(line.kind), line.old, line.new, line.text]))
            .collect();
        json!({
            "id": self.id,
            "path": self.path,
            "uncommitted": self.uncommitted,
            "lines": lines,
            "words": self.words,
        })
    }

    /// `None` for what makes no comment.
    pub(crate) fn from_json(kept: &Value) -> Option<Self> {
        let line = |kept: &Value| {
            let number = |at: usize| u32::try_from(kept[at].as_u64()?).ok();
            Some(Quoted {
                kind: kind_of(kept[0].as_str()?)?,
                old: number(1)?,
                new: number(2)?,
                text: kept[3].as_str()?.to_owned(),
            })
        };
        let lines: Option<Vec<Quoted>> = kept["lines"].as_array()?.iter().map(line).collect();
        Some(Self {
            id: kept["id"].as_u64()?,
            path: kept["path"].as_str()?.to_owned(),
            uncommitted: kept["uncommitted"].as_bool()?,
            lines: lines.filter(|lines| !lines.is_empty())?,
            words: kept["words"]
                .as_str()
                .filter(|words| !words.is_empty())?
                .to_owned(),
        })
    }
}

const SIGNS: [(LineChange, &str); 5] = [
    (LineChange::Added, "+"),
    (LineChange::Removed, "-"),
    (LineChange::Context, " "),
    (LineChange::Hunk, "@"),
    (LineChange::Note, "\\"),
];

fn sign_of(kind: LineChange) -> &'static str {
    let known = SIGNS.iter().find(|(known, _)| *known == kind);
    known.map_or(" ", |(_, sign)| sign)
}

fn kind_of(sign: &str) -> Option<LineChange> {
    let known = SIGNS.iter().find(|(_, known)| *known == sign);
    known.map(|(kind, _)| *kind)
}

/// So many comments, in words.
pub(crate) fn in_words(count: usize) -> String {
    match count {
        1 => "1 comment".to_owned(),
        _ => format!("{count} comments"),
    }
}

/// All of them as one message, which goes with [`REQUEST`]: for each, the
/// file, the lines, the code as it was when it was commented on, and what is
/// said of it.
pub(crate) fn message(comments: &[Comment]) -> String {
    let mut message = String::from(
        "The code is quoted as I saw it: + is a line that was added, - one that was removed.\n",
    );
    for (index, comment) in comments.iter().enumerate() {
        let quote = comment.quote();
        let fence = fence_of(&quote);
        let _ = write!(
            message,
            "\n{}. {}, {}{}\n{fence}\n{quote}{fence}\n{}\n",
            index + 1,
            comment.path,
            comment.where_it_is(),
            if comment.uncommitted {
                " (not committed)"
            } else {
                ""
            },
            comment.words.trim(),
        );
    }
    message
}

/// What is put around code for none of it to be read as the end of it.
fn fence_of(quote: &str) -> String {
    let mut longest = 2;
    let mut run = 0;
    for character in quote.chars() {
        run = if character == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat(longest + 1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn quoted(kind: LineChange, old: u32, new: u32, text: &str) -> Quoted {
        Quoted {
            kind,
            old,
            new,
            text: text.to_owned(),
        }
    }

    pub(crate) fn comment(id: u64, path: &str, lines: Vec<Quoted>, words: &str) -> Comment {
        Comment {
            id,
            path: path.to_owned(),
            uncommitted: false,
            lines,
            words: words.to_owned(),
        }
    }

    #[test]
    fn a_message_has_each_file_its_lines_and_the_code() {
        use LineChange::{Added, Context, Hunk, Removed};
        let changed = comment(
            1,
            "src/list.rs",
            vec![
                quoted(Context, 11, 12, "fn scroll() {"),
                quoted(Removed, 12, 0, "    offset += lines;"),
                quoted(Added, 0, 13, "\toffset -= lines;"),
            ],
            "Clamp it.\n\nAt zero.\n",
        );
        let removed = Comment {
            uncommitted: true,
            ..comment(
                2,
                "notes.md",
                vec![
                    quoted(Removed, 3, 0, "```sh"),
                    quoted(Hunk, 9, 8, ""),
                    quoted(Removed, 9, 0, "ls"),
                ],
                "Keep it.",
            )
        };
        assert_eq!(
            message(&[changed, removed]),
            "The code is quoted as I saw it: + is a line that was added, - one that was \
             removed.\n\
             \n1. src/list.rs, lines 12 to 13\n\
             ```\n fn scroll() {\n-    offset += lines;\n+\toffset -= lines;\n```\n\
             Clamp it.\n\nAt zero.\n\
             \n2. notes.md, removed lines 3 to 9 (not committed)\n\
             ````\n-```sh\n[...]\n-ls\n````\n\
             Keep it.\n"
        );
    }

    #[test]
    fn a_long_quote_is_cut_and_says_so() {
        let lines = (1..=100).map(|number| quoted(LineChange::Added, 0, number, "x"));
        let long = comment(1, "a", lines.collect(), "Shorter.");
        assert_eq!(long.where_it_is(), "lines 1 to 100");
        let quote = long.quote();
        assert_eq!(quote.lines().count(), QUOTED + 1);
        assert!(quote.ends_with("[40 more lines]\n"));
    }

    #[test]
    fn a_comment_is_read_as_it_was_written() {
        let kept = comment(
            7,
            "a \"b\".rs",
            vec![
                quoted(LineChange::Added, 0, 3, "é\t"),
                quoted(LineChange::Removed, 4, 0, ""),
            ],
            "One\ntwo",
        );
        let written = kept.to_json().to_string();
        let read = serde_json::from_str(&written).expect("it is JSON");
        assert_eq!(Comment::from_json(&read), Some(kept));
        for nothing in [
            "null",
            "{}",
            r#"{"id":1,"path":"a","uncommitted":false,"lines":[],"words":"x"}"#,
        ] {
            let read = serde_json::from_str(nothing).expect("it is JSON");
            assert_eq!(Comment::from_json(&read), None, "{nothing}");
        }
    }
}
