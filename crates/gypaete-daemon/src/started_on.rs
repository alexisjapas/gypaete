//! The topic that an agent was last started on in each worktree.
//!
//! A branch is tied to a topic by its name, or by what the file of the topic
//! says. A worktree that got another name, such as a second one for the same
//! topic, would be tied to nothing until its agent writes it down: what it was
//! started for is kept here, by the path of the worktree.
//!
//! Everything here touches the disk: it is called from a thread of its own,
//! never from the one that owns the state of the daemon.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gypaete_proto::{ErrorCode, ErrorReply};
use serde_json::{Value, json};

use crate::files;
use crate::records::check_version;

const FILE_NAME: &str = "worktree-topics.json";
const LOCK_NAME: &str = "worktree-topics.lock";
const FILE_VERSION: u64 = 1;

/// The name of the topic of each worktree, by the path of the worktree.
pub(crate) type ByPath = BTreeMap<PathBuf, String>;

#[derive(Debug)]
pub(crate) struct StartedOn {
    data_dir: PathBuf,
}

impl StartedOn {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// What is kept. Nothing when it cannot be used, which is logged: the
    /// names of the branches still say most of it.
    pub(crate) fn load(&self) -> ByPath {
        self.read().unwrap_or_else(|error| {
            log::warn!("{}", error.message);
            ByPath::new()
        })
    }

    /// Keeps that an agent is started on `topic` in the worktree at `path`.
    pub(crate) fn set(&self, path: &Path, topic: &str) -> Result<(), ErrorReply> {
        let path = &as_git_names_it(path);
        if self.read()?.get(path).is_some_and(|known| known == topic) {
            return Ok(());
        }
        self.change(|known| {
            known.insert(path.to_owned(), topic.to_owned());
        })
    }

    /// Forgets the worktree at `path`: it is gone, or another one is made
    /// there.
    pub(crate) fn forget(&self, path: &Path) -> Result<(), ErrorReply> {
        let path = &as_git_names_it(path);
        if !self.read()?.contains_key(path) {
            return Ok(());
        }
        self.change(|known| {
            known.remove(path);
        })
    }

    /// A file that cannot be used is an error, and is not written over.
    fn read(&self) -> Result<ByPath, ErrorReply> {
        let path = self.data_dir.join(FILE_NAME);
        let Some(text) = files::read(&path)? else {
            return Ok(ByPath::new());
        };
        parse(&text).map_err(|reason| {
            ErrorReply::new(
                ErrorCode::Failed,
                format!("{} cannot be used: {reason}", path.display()),
            )
        })
    }

    fn change(&self, change: impl FnOnce(&mut ByPath)) -> Result<(), ErrorReply> {
        let _lock = files::lock(&self.data_dir, LOCK_NAME)?;
        let mut known = self.read()?;
        // Worktrees are also removed with git itself.
        known.retain(|path, _| path.exists());
        change(&mut known);
        files::replace(&self.data_dir, FILE_NAME, &render(&known))
    }
}

/// Git tells where a worktree really is, whatever the way to it was called.
/// One that is gone is called as it was.
fn as_git_names_it(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

fn render(known: &ByPath) -> String {
    let worktrees: Vec<Value> = known
        .iter()
        // What is not text cannot be kept in this file, as for the others.
        .filter_map(|(path, topic)| Some(json!({"path": path.to_str()?, "topic": topic})))
        .collect();
    format!(
        "{:#}\n",
        json!({"version": FILE_VERSION, "worktrees": worktrees})
    )
}

fn parse(text: &str) -> Result<ByPath, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    check_version(&value, FILE_VERSION)?;
    let worktrees = value
        .get("worktrees")
        .and_then(Value::as_array)
        .ok_or("it holds no list of worktrees")?;
    Ok(worktrees
        .iter()
        .filter_map(|entry| {
            let text = |key: &str| entry.get(key)?.as_str();
            Some((PathBuf::from(text("path")?), text("topic")?.to_owned()))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_keeps_the_topic_it_was_started_on_until_it_is_gone() {
        let data = std::env::temp_dir().join(format!("gypaete-started-on-{}", std::process::id()));
        std::fs::create_dir_all(&data).expect("a directory");
        let data = data.canonicalize().expect("it is there");
        let (one, two) = (data.join("one"), data.join("two"));
        for path in [&one, &two] {
            std::fs::create_dir_all(path).expect("a directory");
        }
        let kept = StartedOn::new(data.clone());
        kept.set(&one, "voice").expect("it is written");
        kept.set(&two, "voice").expect("it is written");
        kept.set(&one, "phone").expect("it is written");
        let again = StartedOn::new(data.clone()).load();
        assert_eq!(again[&one], "phone");
        assert_eq!(again[&two], "voice");

        kept.forget(&one).expect("it is written");
        assert!(!kept.load().contains_key(&one));
        // Removed without Gypaete: it goes with the next change.
        std::fs::remove_dir(&two).expect("it is there");
        kept.set(&one, "voice").expect("it is written");
        assert_eq!(kept.load().len(), 1);

        std::fs::write(data.join(FILE_NAME), "{}").expect("write");
        assert!(kept.load().is_empty());
        kept.set(&one, "voice").expect_err("not written over");
        let _ = std::fs::remove_dir_all(&data);
    }
}
