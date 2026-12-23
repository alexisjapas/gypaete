//! Asking for a task from the window: a branch, in whose worktree a program
//! is started.
//!
//! This is the state of the prompt and what keys do to it, with nothing of
//! the window in it. One line is typed: the branch, then the command if it
//! is not the shell. The line is only ever changed at its end, which is
//! enough for the name of a branch.

use gpui::Keystroke;
use gypaete_client::{InWorktree, RepositoryInfo};

/// A prompt that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TaskPrompt {
    /// The repositories the daemon knows. With none, the prompt can only
    /// say so.
    repositories: Vec<RepositoryInfo>,
    /// Which of them the task is for.
    chosen: usize,
    text: String,
    /// Why there is nothing to choose from, when the daemon did not say
    /// which repositories it knows.
    refusal: Option<String>,
}

/// A task that was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Task {
    pub(crate) worktree: InWorktree,
    /// The main working tree of the repository.
    pub(crate) directory: String,
    /// The program and its arguments; empty for the shell.
    pub(crate) program: Vec<String>,
}

/// What a key did to the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It is still open.
    Open,
    Cancelled,
    Asked(Task),
}

impl TaskPrompt {
    /// Opens the prompt on the repositories the daemon knows, with
    /// `preferred` chosen if it is one of them: the repository of what the
    /// user is looking at.
    pub(crate) fn new(repositories: Vec<RepositoryInfo>, preferred: &str) -> Self {
        let chosen = repositories
            .iter()
            .position(|repository| repository.name == preferred)
            .unwrap_or(0);
        Self {
            repositories,
            chosen,
            text: String::new(),
            refusal: None,
        }
    }

    /// A prompt that only says why no task can be asked for: the daemon
    /// did not tell which repositories it knows.
    pub(crate) fn refused(reason: String) -> Self {
        Self {
            refusal: Some(reason),
            ..Self::new(Vec::new(), "")
        }
    }

    /// Why the repositories could not be listed, if they could not.
    pub(crate) fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// The repository the task is for, if the daemon knows any.
    pub(crate) fn repository(&self) -> Option<&RepositoryInfo> {
        self.repositories.get(self.chosen)
    }

    /// Whether there is another repository to choose.
    pub(crate) fn has_a_choice(&self) -> bool {
        self.repositories.len() > 1
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// The task as it is typed so far, if a branch is.
    fn task(&self) -> Option<Task> {
        let repository = self.repository()?;
        let mut words = self.text.split_whitespace().map(str::to_owned);
        let branch = words.next()?;
        Some(Task {
            worktree: InWorktree {
                repository: repository.name.clone(),
                branch,
                base: String::new(),
            },
            directory: repository.path.clone(),
            program: words.collect(),
        })
    }

    /// Takes a key press.
    pub(crate) fn key(&mut self, keystroke: &Keystroke) -> Outcome {
        let held = keystroke.modifiers;
        // With no repository there is nothing to type: any key closes what
        // was only a message.
        if self.repositories.is_empty() {
            return Outcome::Cancelled;
        }
        match keystroke.key.as_str() {
            "escape" => return Outcome::Cancelled,
            "enter" => {
                return match self.task() {
                    Some(task) => Outcome::Asked(task),
                    None => Outcome::Open,
                };
            }
            "backspace" => {
                self.text.pop();
            }
            "tab" => {
                let count = self.repositories.len();
                let step = if held.shift { count - 1 } else { 1 };
                self.chosen = (self.chosen + step) % count;
            }
            "u" if held.control => self.text.clear(),
            _ if held.control || held.alt || held.platform => {}
            _ => {
                if let Some(typed) = &keystroke.key_char {
                    self.text
                        .extend(typed.chars().filter(|typed| !typed.is_control()));
                }
            }
        }
        Outcome::Open
    }
}

/// The end of `text` that fits in `width` characters, with a mark where the
/// start was cut: what is being typed is at the end.
pub(crate) fn tail(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.to_owned();
    }
    let kept = width.saturating_sub(1);
    let mut tail = String::from("…");
    tail.extend(text.chars().skip(count - kept));
    tail
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::*;

    fn repository(name: &str) -> RepositoryInfo {
        RepositoryInfo {
            name: name.to_owned(),
            path: format!("/code/{name}"),
        }
    }

    fn key(name: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: name.to_owned(),
            key_char: None,
        }
    }

    fn typed(text: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: text.to_lowercase(),
            key_char: Some(text.to_owned()),
        }
    }

    fn type_text(prompt: &mut TaskPrompt, text: &str) {
        for character in text.chars() {
            let keystroke = match character {
                ' ' => Keystroke {
                    key_char: Some(" ".to_owned()),
                    ..key("space")
                },
                other => typed(&other.to_string()),
            };
            assert_eq!(prompt.key(&keystroke), Outcome::Open);
        }
    }

    #[test]
    fn a_branch_and_a_command_are_typed_on_one_line() {
        let mut prompt = TaskPrompt::new(vec![repository("app"), repository("site")], "site");
        assert_eq!(prompt.repository(), Some(&repository("site")));
        assert!(prompt.has_a_choice());

        // Nothing is asked for before a branch is typed.
        assert_eq!(prompt.key(&key("enter")), Outcome::Open);
        type_text(&mut prompt, "Fix/Scrolk");
        assert_eq!(prompt.text(), "Fix/Scrolk");
        assert_eq!(prompt.key(&key("backspace")), Outcome::Open);
        type_text(&mut prompt, "l  claude --model haiku ");
        assert_eq!(
            prompt.key(&key("enter")),
            Outcome::Asked(Task {
                worktree: InWorktree {
                    repository: "site".to_owned(),
                    branch: "Fix/Scroll".to_owned(),
                    base: String::new(),
                },
                directory: "/code/site".to_owned(),
                program: vec![
                    "claude".to_owned(),
                    "--model".to_owned(),
                    "haiku".to_owned()
                ],
            })
        );
    }

    #[test]
    fn keys_choose_the_repository_clear_the_line_and_cancel() {
        let mut prompt = TaskPrompt::new(vec![repository("app"), repository("site")], "other");
        assert_eq!(prompt.repository(), Some(&repository("app")));
        assert_eq!(prompt.key(&key("tab")), Outcome::Open);
        assert_eq!(prompt.repository(), Some(&repository("site")));
        assert_eq!(prompt.key(&key("tab")), Outcome::Open);
        assert_eq!(prompt.repository(), Some(&repository("app")));
        let back = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            ..key("tab")
        };
        assert_eq!(prompt.key(&back), Outcome::Open);
        assert_eq!(prompt.repository(), Some(&repository("site")));

        type_text(&mut prompt, "fix");
        // A key held with Control types nothing, and Control+U starts over.
        let control = |name: &str| Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key_char: Some(name.to_owned()),
            ..key(name)
        };
        assert_eq!(prompt.key(&control("a")), Outcome::Open);
        assert_eq!(prompt.text(), "fix");
        assert_eq!(prompt.key(&control("u")), Outcome::Open);
        assert_eq!(prompt.text(), "");
        // Only a branch: the shell is what is started.
        type_text(&mut prompt, "fix");
        let Outcome::Asked(task) = prompt.key(&key("enter")) else {
            panic!("a branch is enough");
        };
        assert_eq!(task.program, Vec::<String>::new());
        assert_eq!(prompt.key(&key("escape")), Outcome::Cancelled);
    }

    #[test]
    fn without_a_repository_any_key_closes_it() {
        let mut prompt = TaskPrompt::new(Vec::new(), "");
        assert_eq!(prompt.repository(), None);
        assert!(!prompt.has_a_choice());
        assert_eq!(prompt.key(&typed("a")), Outcome::Cancelled);
    }

    #[test]
    fn a_long_line_shows_its_end() {
        assert_eq!(tail("fix/scroll", 10), "fix/scroll");
        assert_eq!(tail("fix/scrolling", 10), "…scrolling");
        assert_eq!(tail("été/été/été", 4), "…été");
        assert_eq!(tail("abc", 0), "…");
    }
}
