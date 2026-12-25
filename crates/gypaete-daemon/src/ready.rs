//! The worktrees whose work was said to be ready to be merged (ADR 0028).
//!
//! What is stored is what git does not hold: for the path of a worktree, the
//! commit that was said to be ready, and the words that came with it.
//! Whether it still is ready is asked of git each time. An entry about a
//! worktree that is gone, or that has another commit checked out, says
//! nothing: it does no harm, and goes away when the file is next written.
//!
//! Everything here touches the disk: it is called from a thread of its own,
//! never from the one that owns the state of the daemon.

use std::path::{Path, PathBuf};

use gypaete_proto::{ErrorCode, ErrorReply, SessionId};
use serde_json::{Value, json};

use crate::files;
use crate::reviews::{self, Kept};

const FILE_NAME: &str = "ready.json";

/// The version of the file this program writes. A file of another version
/// is left alone.
const FILE_VERSION: u64 = 1;

/// The longest summary that is kept: it is shown on a line or two.
const SUMMARY_CHARACTERS: usize = 200;

/// What was said of a worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    /// The worktree, as git names its directory.
    pub(crate) path: PathBuf,
    /// The commit that is ready.
    pub(crate) head: String,
    /// What was done, or nothing.
    pub(crate) summary: String,
    /// The session it was said from, if it was from one. It only leads the
    /// user to what the agent there said.
    pub(crate) session: Option<SessionId>,
    /// Its review, when it is reviewed (ADR 0058).
    pub(crate) review: Option<Kept>,
}

#[derive(Debug)]
pub(crate) struct Marks {
    /// What the daemon keeps from one run to the next.
    data_dir: PathBuf,
}

impl Marks {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// Everything that was said, in no order that matters.
    pub(crate) fn load(&self) -> Result<Vec<Mark>, ErrorReply> {
        let path = self.data_dir.join(FILE_NAME);
        let Some(text) = files::read(&path)? else {
            return Ok(Vec::new());
        };
        parse(&text).map_err(|reason| {
            ErrorReply::new(
                ErrorCode::Failed,
                format!(
                    "the list of what is ready, {}, cannot be used: {reason}",
                    path.display()
                ),
            )
        })
    }

    /// Keeps what is said of a worktree, in the place of what was.
    pub(crate) fn set(&self, mark: Mark) -> Result<(), ErrorReply> {
        self.change(|marks| {
            marks.retain(|other| other.path != mark.path);
            marks.push(Mark {
                summary: in_a_line(&mark.summary),
                ..mark
            });
        })
    }

    /// Keeps where the review of what was said of the worktree at `path`, at
    /// the commit `head`, is. Nothing is written when something else was
    /// said of it since. Returns whether it was written.
    pub(crate) fn set_review(
        &self,
        path: &Path,
        head: &str,
        kept: &Kept,
    ) -> Result<bool, ErrorReply> {
        let mut written = false;
        self.change(|marks| {
            let found = marks
                .iter_mut()
                .find(|mark| mark.path == path && mark.head == head);
            if let Some(mark) = found {
                mark.review = Some(kept.clone());
                written = true;
            }
        })?;
        Ok(written)
    }

    /// Forgets what was said of the worktree at `path`, if anything was.
    pub(crate) fn forget(&self, path: &Path) -> Result<(), ErrorReply> {
        // Most worktrees were never said to be ready: nothing is written
        // for them, not even the lock.
        if self.load()?.iter().all(|mark| mark.path != path) {
            return Ok(());
        }
        self.change(|marks| marks.retain(|mark| mark.path != path))
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Mark>)) -> Result<(), ErrorReply> {
        let _lock = files::lock(&self.data_dir, "ready.lock")?;
        let mut marks = self.load()?;
        // Worktrees are also removed with git itself.
        marks.retain(|mark| mark.path.exists());
        change(&mut marks);
        files::replace(&self.data_dir, FILE_NAME, &render(&marks))
    }
}

/// A summary as it can be shown on a line: without what would break it, and
/// cut when it is too long.
fn in_a_line(summary: &str) -> String {
    let words: Vec<&str> = summary.split_whitespace().collect();
    let line: String = words
        .join(" ")
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();
    if line.chars().count() <= SUMMARY_CHARACTERS {
        return line;
    }
    let kept: String = line.chars().take(SUMMARY_CHARACTERS - 1).collect();
    format!("{}…", kept.trim_end())
}

fn parse(text: &str) -> Result<Vec<Mark>, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("it does not say which version it is")?;
    if version != FILE_VERSION {
        return Err(format!(
            "it is of version {version}, and this Gypaete reads version {FILE_VERSION}"
        ));
    }
    let entries = value
        .get("ready")
        .and_then(Value::as_array)
        .ok_or("it holds no list of worktrees")?;
    entries
        .iter()
        .map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("a worktree in it has no {key}"))
            };
            Ok(Mark {
                path: PathBuf::from(text("path")?),
                head: text("head")?.to_owned(),
                summary: text("summary")?.to_owned(),
                session: entry
                    .get("session")
                    .and_then(Value::as_str)
                    .map(SessionId::new),
                review: entry
                    .get("review")
                    .filter(|review| !review.is_null())
                    .map(reviews::from_json)
                    .transpose()?,
            })
        })
        .collect()
}

fn render(marks: &[Mark]) -> String {
    let entries: Vec<Value> = marks
        .iter()
        .map(|mark| {
            json!({
                "path": mark.path.to_string_lossy(),
                "head": mark.head,
                "summary": mark.summary,
                "session": mark.session.as_ref().map(SessionId::as_str),
                "review": mark.review.as_ref().map(reviews::to_json),
            })
        })
        .collect();
    let mut text = format!("{:#}", json!({ "version": FILE_VERSION, "ready": entries }));
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let marks = vec![
            Mark {
                path: PathBuf::from("/data/worktrees/app/fix"),
                head: "16e6af1".to_owned(),
                summary: "the \"wheel\" scrolls".to_owned(),
                session: Some(SessionId::new("7")),
                review: Some(Kept::default()),
            },
            Mark {
                path: PathBuf::from("/data/worktrees/app/tarn"),
                head: "1090fda".to_owned(),
                summary: String::new(),
                session: None,
                review: None,
            },
        ];
        assert_eq!(parse(&render(&marks)), Ok(marks));
        assert_eq!(parse(&render(&[])), Ok(Vec::new()));
    }

    #[test]
    fn a_file_that_cannot_be_used_says_why() {
        for (text, reason) in [
            ("{}", "it does not say which version it is"),
            (
                r#"{"version": 2, "ready": []}"#,
                "it is of version 2, and this Gypaete reads version 1",
            ),
            (r#"{"version": 1}"#, "it holds no list of worktrees"),
            (
                r#"{"version": 1, "ready": [{"path": "/a", "summary": ""}]}"#,
                "a worktree in it has no head",
            ),
        ] {
            assert_eq!(parse(text), Err(reason.to_owned()), "{text}");
        }
    }

    #[test]
    fn a_summary_is_kept_on_one_line_and_not_too_long() {
        assert_eq!(in_a_line("  two\nlines\tof\u{1b} it "), "two lines of it");
        assert_eq!(in_a_line(" \n"), "");
        let long = in_a_line(&"é".repeat(500));
        assert_eq!(long.chars().count(), SUMMARY_CHARACTERS);
        assert!(long.ends_with("é…"));
    }
}
