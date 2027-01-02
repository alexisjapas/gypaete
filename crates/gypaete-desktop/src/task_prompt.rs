//! What the window asks to be typed: a task, which is a branch in whose
//! worktree a program is started, the name of a new worktree, or another
//! name for a branch.
//!
//! This is the state of each prompt and what keys do to it, with nothing
//! of the window in it. For a task one line is typed: the branch, then the
//! command if it is not the shell. The command is split into words as a
//! shell would for the simple cases, so that an argument can hold blanks:
//! what an agent is asked to do is one.

use std::cell::Cell;

use gpui::{Keystroke, ScrollHandle, point};
use gypaete_client::{InWorktree, RepositoryInfo};

use crate::menu::Runs;
use crate::zoom::px;

/// One line that is being typed, and where typing goes in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Line {
    text: String,
    /// Where what is typed goes: an index into `text`, between two
    /// characters.
    cursor: usize,
}

impl Line {
    /// A line that holds `text` already, with typing going after it.
    fn holding(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            cursor: text.len(),
        }
    }

    /// What is typed, as the part before where typing goes and the part
    /// after it.
    fn around_cursor(&self) -> (&str, &str) {
        self.text.split_at(self.cursor)
    }

    /// Puts characters where typing goes.
    fn insert(&mut self, characters: impl Iterator<Item = char>) {
        let after = self.text.split_off(self.cursor);
        self.text.extend(characters);
        self.cursor = self.text.len();
        self.text.push_str(&after);
    }

    /// Puts text where typing goes, for the name of a branch: it holds no
    /// blank, and one that is typed becomes a dash, which is what is meant.
    /// What else is not text is left out.
    fn insert_name(&mut self, text: &str) {
        self.insert(text.chars().filter_map(|character| match character {
            blank if blank.is_whitespace() => Some('-'),
            other => (!other.is_control()).then_some(other),
        }));
    }

    /// Where the character before the cursor starts.
    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    /// Where the character after the cursor ends.
    fn next(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |character| self.cursor + character.len_utf8())
    }

    /// Where the word before the cursor starts, past the blanks between
    /// that word and the cursor.
    fn word_start(&self) -> usize {
        let before = &self.text[..self.cursor];
        let word = before.trim_end_matches(char::is_whitespace);
        word.rfind(char::is_whitespace).map_or(0, |blank| {
            blank + word[blank..].chars().next().map_or(0, char::len_utf8)
        })
    }

    /// Takes a key that moves in the line or takes something out of it.
    /// Returns whether it was one.
    fn edit(&mut self, keystroke: &Keystroke) -> bool {
        let held = keystroke.modifiers;
        match keystroke.key.as_str() {
            "backspace" => {
                let from = self.previous();
                self.text.replace_range(from..self.cursor, "");
                self.cursor = from;
            }
            "delete" => {
                let to = self.next();
                self.text.replace_range(self.cursor..to, "");
            }
            "left" => self.cursor = self.previous(),
            "right" => self.cursor = self.next(),
            "home" => self.cursor = 0,
            "end" => self.cursor = self.text.len(),
            "a" if held.control => self.cursor = 0,
            "e" if held.control => self.cursor = self.text.len(),
            "u" if held.control => {
                self.text.clear();
                self.cursor = 0;
            }
            "w" if held.control => {
                let from = self.word_start();
                self.text.replace_range(from..self.cursor, "");
                self.cursor = from;
            }
            _ => return false,
        }
        true
    }
}

/// A prompt for a task that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TaskPrompt {
    /// The repositories the daemon knows. With none, the prompt can only
    /// say so.
    repositories: Vec<RepositoryInfo>,
    /// Which of them the task is for.
    chosen: usize,
    /// The same repository on another computer, by the name the window gives
    /// it, when the task is for that one.
    elsewhere: Option<String>,
    line: Line,
}

/// Asking what to call a new worktree and its branch: one line, which holds
/// a name that is proposed. It is there to be agreed to, or replaced: the
/// first thing that is typed takes its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorktreePrompt {
    pub(crate) repository: String,
    /// What the worktree opens with.
    pub(crate) runs: Runs,
    /// What its agent is asked as it starts; empty for nothing.
    pub(crate) request: String,
    /// The topic its agent is for, by name: a computer that does not have its
    /// file cannot be asked to work on it.
    pub(crate) topic: Option<String>,
    /// The branch that has the work it goes on with: the name of the
    /// repository where it is, then its own.
    pub(crate) goes_on_with: Option<(String, String)>,
    /// It is for something only that computer has.
    pub(crate) stays: bool,
    shown: Shown,
    line: Line,
    /// The line is the name that was proposed, as it was.
    untouched: bool,
}

/// How far what an agent is to be asked was read.
#[derive(Clone, Debug, Default)]
struct Shown {
    scroll: ScrollHandle,
    /// Its end was on the screen once.
    whole: Cell<bool>,
}

/// How it is shown is no part of what is asked for.
impl PartialEq for Shown {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Shown {}

impl WorktreePrompt {
    /// Without a name to propose, the line is empty.
    pub(crate) fn new(repository: String, runs: Runs, proposed: &str) -> Self {
        Self {
            repository,
            runs,
            request: String::new(),
            topic: None,
            goes_on_with: None,
            stays: false,
            shown: Shown::default(),
            line: Line::holding(proposed),
            untouched: !proposed.is_empty(),
        }
    }

    /// The same, for an agent that is asked something as it starts.
    pub(crate) fn asking(self, request: String) -> Self {
        Self { request, ..self }
    }

    /// The same, for an agent that is started on a topic; empty for none.
    pub(crate) fn on_topic(self, topic: String) -> Self {
        let topic = Some(topic).filter(|topic| !topic.is_empty());
        Self { topic, ..self }
    }

    /// Makes it one of another computer, which has its own name for the
    /// repository and its own agents.
    pub(crate) fn go_to(&mut self, repository: String, runs: Runs) {
        self.repository = repository;
        self.runs = runs;
    }

    /// Takes another name to agree to, unless the user typed one meanwhile.
    pub(crate) fn propose(&mut self, name: &str) {
        if self.untouched {
            self.line = Line::holding(name);
            self.untouched = !name.is_empty();
        }
    }

    /// Where the request is scrolled to.
    pub(crate) fn request_shown(&self) -> &ScrollHandle {
        &self.shown.scroll
    }

    /// Whether the user had all of the request before them, be it a part at
    /// a time.
    pub(crate) fn is_all_shown(&self) -> bool {
        let scroll = &self.shown.scroll;
        let is_drawn = scroll.bounds().size.height > px(0.);
        let is_at_end = -scroll.offset().y + px(1.) >= scroll.max_offset().y;
        if self.request.is_empty() || (is_drawn && is_at_end) {
            self.shown.whole.set(true);
        }
        self.shown.whole.get()
    }

    /// Goes on to what follows in the request. Returns whether there was
    /// something left to show.
    pub(crate) fn shows_more(&self) -> bool {
        if self.is_all_shown() {
            return false;
        }
        let scroll = &self.shown.scroll;
        // A line of what was read stays, to go on from.
        let page = (scroll.bounds().size.height - px(24.)).max(px(20.));
        let (at, end) = (scroll.offset(), scroll.max_offset().y);
        scroll.set_offset(point(at.x, (at.y - page).max(-end)));
        true
    }

    /// The program it opens with, and its arguments; nothing for the shell.
    pub(crate) fn program(&self) -> Vec<String> {
        self.runs.asking(&self.request)
    }

    /// The name as it is typed so far.
    pub(crate) fn text(&self) -> &str {
        &self.line.text
    }

    /// Whether what is typed next takes the place of the whole line.
    pub(crate) fn is_untouched(&self) -> bool {
        self.untouched
    }

    /// What is typed, as the part before where typing goes and the part
    /// after it.
    pub(crate) fn around_cursor(&self) -> (&str, &str) {
        self.line.around_cursor()
    }

    /// Puts text where typing goes, as typed or pasted, or in the place of
    /// the name that was proposed.
    pub(crate) fn insert(&mut self, text: &str) {
        if std::mem::take(&mut self.untouched) {
            self.line = Line::default();
        }
        self.line.insert_name(text);
    }

    /// Takes a key press. Enter asks for the name as it is, also when there
    /// is none: the daemon then gives one.
    pub(crate) fn key(&mut self, keystroke: &Keystroke) -> Named {
        let held = keystroke.modifiers;
        match keystroke.key.as_str() {
            "escape" => return Named::Cancelled,
            "enter" => return Named::Asked(self.line.text.clone()),
            "backspace" | "delete" if self.untouched => {
                self.untouched = false;
                self.line = Line::default();
            }
            _ if self.line.edit(keystroke) => self.untouched = false,
            _ if held.control || held.alt || held.platform => {}
            _ => {
                if let Some(typed) = &keystroke.key_char {
                    self.insert(typed);
                }
            }
        }
        Named::Open
    }
}

/// Asking what to call the branch of a worktree: one line, which starts as
/// the name the branch has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenamePrompt {
    pub(crate) repository: String,
    /// The name of the worktree, which it keeps.
    pub(crate) worktree: String,
    /// What its branch is called now.
    pub(crate) branch: String,
    line: Line,
}

/// What a key did to a prompt for a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    /// It is still open.
    Open,
    Cancelled,
    /// The name that was asked for.
    Asked(String),
}

impl RenamePrompt {
    pub(crate) fn new(repository: &str, worktree: &str, branch: &str) -> Self {
        Self {
            repository: repository.to_owned(),
            worktree: worktree.to_owned(),
            branch: branch.to_owned(),
            line: Line::holding(branch),
        }
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.line.text
    }

    /// What is typed, as the part before where typing goes and the part
    /// after it.
    pub(crate) fn around_cursor(&self) -> (&str, &str) {
        self.line.around_cursor()
    }

    /// Puts text where typing goes, as typed or pasted.
    pub(crate) fn insert(&mut self, text: &str) {
        self.line.insert_name(text);
    }

    /// What Enter, or the button that stands for it, does: it asks for the
    /// name that is typed, unless there is none; the name the branch has
    /// already asks for nothing.
    pub(crate) fn submit(&self) -> Named {
        if self.line.text.is_empty() {
            Named::Open
        } else if self.line.text == self.branch {
            Named::Cancelled
        } else {
            Named::Asked(self.line.text.clone())
        }
    }

    /// Takes a key press.
    pub(crate) fn key(&mut self, keystroke: &Keystroke) -> Named {
        let held = keystroke.modifiers;
        match keystroke.key.as_str() {
            "escape" => return Named::Cancelled,
            "enter" => return self.submit(),
            _ if self.line.edit(keystroke) => {}
            _ if held.control || held.alt || held.platform => {}
            _ => {
                if let Some(typed) = &keystroke.key_char {
                    self.insert(typed);
                }
            }
        }
        Named::Open
    }
}

/// A task that was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Task {
    pub(crate) worktree: InWorktree,
    /// The main working tree of the repository. Empty on another computer,
    /// where it is another one.
    pub(crate) directory: String,
    /// The program and its arguments; empty for the shell.
    pub(crate) program: Vec<String>,
}

/// Why a line cannot be split into words yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unfinished {
    /// A quote is not closed.
    Quote,
    /// Nothing follows a backslash.
    Backslash,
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
            elsewhere: None,
            line: Line::default(),
        }
    }

    /// The repository the task is for, if the daemon knows any.
    pub(crate) fn repository(&self) -> Option<&RepositoryInfo> {
        self.repositories.get(self.chosen)
    }

    pub(crate) fn repositories(&self) -> &[RepositoryInfo] {
        &self.repositories
    }

    /// Makes the task one for another repository of the list.
    pub(crate) fn choose(&mut self, index: usize) {
        if index < self.repositories.len() {
            self.chosen = index;
            self.elsewhere = None;
        }
    }

    /// What the window calls the repository on the computer it is for.
    pub(crate) fn place(&self) -> Option<&str> {
        let here = self.repository()?;
        Some(self.elsewhere.as_deref().unwrap_or(&here.name))
    }

    /// Makes the task one for the same repository on another computer, or on
    /// this one.
    pub(crate) fn go_to(&mut self, name: String) {
        let is_here = self.repository().is_some_and(|here| here.name == name);
        self.elsewhere = (!is_here).then_some(name);
    }

    /// Whether there is another repository to choose.
    pub(crate) fn has_a_choice(&self) -> bool {
        self.repositories.len() > 1
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.line.text
    }

    /// What is typed, as the part before where typing goes and the part
    /// after it.
    pub(crate) fn around_cursor(&self) -> (&str, &str) {
        self.line.around_cursor()
    }

    /// What keeps the line from being a task yet, if something in it is
    /// not finished.
    pub(crate) fn unfinished(&self) -> Option<Unfinished> {
        words(&self.line.text).err()
    }

    /// The task as it is typed so far, if a branch is and the line is
    /// finished.
    pub(crate) fn task(&self) -> Option<Task> {
        let repository = self.repository()?;
        let mut words = words(&self.line.text).ok()?.into_iter();
        let branch = words.next()?;
        Some(Task {
            worktree: InWorktree {
                repository: self.place()?.to_owned(),
                branch,
                base: String::new(),
            },
            directory: match self.elsewhere {
                None => repository.path.clone(),
                Some(_) => String::new(),
            },
            program: words.collect(),
        })
    }

    /// Puts text where typing goes, as typed or pasted. The prompt is one
    /// line: a line break or a tab becomes a blank, and what else is not
    /// text is left out.
    pub(crate) fn insert(&mut self, text: &str) {
        if self.repositories.is_empty() {
            return;
        }
        self.line
            .insert(text.chars().filter_map(|character| match character {
                '\n' | '\r' | '\t' => Some(' '),
                other => (!other.is_control()).then_some(other),
            }));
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
            "tab" => {
                let count = self.repositories.len();
                let step = if held.shift { count - 1 } else { 1 };
                self.chosen = (self.chosen + step) % count;
                self.elsewhere = None;
            }
            _ if self.line.edit(keystroke) => {}
            _ if held.control || held.alt || held.platform => {}
            _ => {
                if let Some(typed) = &keystroke.key_char {
                    self.insert(typed);
                }
            }
        }
        Outcome::Open
    }
}

/// Splits a line into words the way a shell does for the simple cases:
/// blanks separate words, single and double quotes keep what is between
/// them together, and a backslash takes the character after it as it is.
/// Between double quotes a backslash only does so before a double quote or
/// another backslash; between single quotes it is a character like any
/// other. Nothing else of a shell is there: no variable, no pattern.
///
/// A line that is not finished has no words yet.
fn words(line: &str) -> Result<Vec<String>, Unfinished> {
    let mut words = Vec::new();
    // `Some` from the first character of a word on, were it a quote: `''`
    // is a word that is empty.
    let mut word: Option<String> = None;
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                let kept = characters.next().ok_or(Unfinished::Backslash)?;
                word.get_or_insert_default().push(kept);
            }
            quote @ ('"' | '\'') => {
                let word = word.get_or_insert_default();
                loop {
                    match characters.next().ok_or(Unfinished::Quote)? {
                        closing if closing == quote => break,
                        '\\' if quote == '"' => match characters.next().ok_or(Unfinished::Quote)? {
                            kept @ ('"' | '\\') => word.push(kept),
                            other => word.extend(['\\', other]),
                        },
                        other => word.push(other),
                    }
                }
            }
            blank if blank.is_whitespace() => words.extend(word.take()),
            other => word.get_or_insert_default().push(other),
        }
    }
    words.extend(word);
    Ok(words)
}

/// What to show of a line in `width` characters when typing goes between
/// `before` and `after`: the end of what is before and the start of what is
/// after, each with a mark where it was cut. Most of the room is for what
/// is before, which is what is being typed.
pub(crate) fn window(before: &str, after: &str, width: usize) -> (String, String) {
    let (before_count, after_count) = (before.chars().count(), after.chars().count());
    if before_count + after_count <= width {
        return (before.to_owned(), after.to_owned());
    }
    // A third at most for what follows, and what it does not need is for
    // what precedes.
    let after_width = after_count.min(width / 3);
    let before_width = (width - after_width).min(before_count);
    let after_width = width - before_width;
    (tail(before, before_width), head(after, after_width))
}

/// The start of `text` that fits in `width` characters, with a mark where
/// the end was cut.
fn head(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut head: String = text.chars().take(width.saturating_sub(1)).collect();
    head.push('…');
    head
}

/// The end of `text` that fits in `width` characters, with a mark where the
/// start was cut: what is being typed is at the end.
fn tail(text: &str, width: usize) -> String {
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
            review: true,
            pull_requests: false,
            first_commits: Vec::new(),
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
        // One can be chosen by its place in the list, and only one that is
        // there.
        prompt.choose(0);
        assert_eq!(prompt.repository(), Some(&repository("app")));
        prompt.choose(2);
        assert_eq!(prompt.repository(), Some(&repository("app")));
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
        // Nothing is pasted into what is only a message.
        prompt.insert("fix");
        assert_eq!(prompt.text(), "");
        assert_eq!(prompt.key(&typed("a")), Outcome::Cancelled);
    }

    fn control(name: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key_char: Some(name.to_owned()),
            ..key(name)
        }
    }

    fn press(prompt: &mut TaskPrompt, keys: &[&str]) {
        for name in keys {
            assert_eq!(prompt.key(&key(name)), Outcome::Open);
        }
    }

    #[test]
    fn the_line_is_changed_where_the_cursor_is() {
        let mut prompt = TaskPrompt::new(vec![repository("app")], "app");
        type_text(&mut prompt, "fx/été claude");
        assert_eq!(prompt.around_cursor(), ("fx/été claude", ""));

        // Back to the start, one character forward, and the letter that
        // was missing.
        press(&mut prompt, &["home", "right"]);
        type_text(&mut prompt, "i");
        assert_eq!(prompt.around_cursor(), ("fi", "x/été claude"));

        // Characters of several bytes are one step each, both ways.
        press(
            &mut prompt,
            &[
                "end", "left", "left", "left", "left", "left", "left", "left",
            ],
        );
        assert_eq!(prompt.around_cursor(), ("fix/été", " claude"));
        press(&mut prompt, &["backspace", "backspace", "left", "delete"]);
        assert_eq!(prompt.around_cursor(), ("fix/", " claude"));
        type_text(&mut prompt, "scroll");
        assert_eq!(prompt.text(), "fix/scroll claude");

        // The ends stop the cursor, and there is nothing to erase past
        // them.
        press(&mut prompt, &["home", "left", "backspace"]);
        assert_eq!(prompt.around_cursor(), ("", "fix/scroll claude"));
        press(&mut prompt, &["end", "right", "delete"]);
        assert_eq!(prompt.around_cursor(), ("fix/scroll claude", ""));

        // Control+A and Control+E go to the ends, Control+W erases the
        // word before the cursor with the blanks after it.
        assert_eq!(prompt.key(&control("a")), Outcome::Open);
        assert_eq!(prompt.around_cursor(), ("", "fix/scroll claude"));
        assert_eq!(prompt.key(&control("e")), Outcome::Open);
        type_text(&mut prompt, "  ");
        assert_eq!(prompt.key(&control("w")), Outcome::Open);
        assert_eq!(prompt.around_cursor(), ("fix/scroll ", ""));
        press(&mut prompt, &["left"]);
        assert_eq!(prompt.key(&control("w")), Outcome::Open);
        assert_eq!(prompt.around_cursor(), ("", " "));
        assert_eq!(prompt.key(&control("w")), Outcome::Open);
        assert_eq!(prompt.text(), " ");
    }

    #[test]
    fn what_is_pasted_goes_where_the_cursor_is_on_one_line() {
        let mut prompt = TaskPrompt::new(vec![repository("app")], "app");
        type_text(&mut prompt, "fix claude");
        press(
            &mut prompt,
            &["left", "left", "left", "left", "left", "left", "left"],
        );
        prompt.insert("/the\tscroll\r\n\u{7}");
        // The line break is two characters and each became a blank.
        assert_eq!(prompt.around_cursor(), ("fix/the scroll  ", " claude"));
    }

    #[test]
    fn quotes_keep_the_words_of_an_argument_together() {
        let split = |line: &str| words(line);
        let owned = |words: &[&str]| Ok(words.iter().map(|&word| word.to_owned()).collect());

        assert_eq!(split(""), owned(&[]));
        assert_eq!(split("  fix \t claude  "), owned(&["fix", "claude"]));
        assert_eq!(
            split(r#"fix claude "the wheel  scrolls" 'the "wrong" way'"#),
            owned(&["fix", "claude", "the wheel  scrolls", "the \"wrong\" way"])
        );
        // Quotes inside a word, and a word that is empty.
        assert_eq!(split(r#"a"b c"d '' """#), owned(&["ab cd", "", ""]));
        // A backslash takes the next character as it is. Between double
        // quotes only before a quote or a backslash, between single quotes
        // never.
        assert_eq!(split(r"one\ word it\'s"), owned(&["one word", "it's"]));
        assert_eq!(
            split(r#""say \"hi\" \\ C:\dir" '\n'"#),
            owned(&[r#"say "hi" \ C:\dir"#, r"\n"])
        );
        // Not finished.
        assert_eq!(split(r#"fix claude "the wheel"#), Err(Unfinished::Quote));
        assert_eq!(split("fix claude 'the wheel"), Err(Unfinished::Quote));
        assert_eq!(split(r"fix claude\"), Err(Unfinished::Backslash));
        assert_eq!(split(r#"fix "claude\"#), Err(Unfinished::Quote));
    }

    #[test]
    fn a_task_holds_an_argument_with_blanks_once_its_quote_is_closed() {
        let mut prompt = TaskPrompt::new(vec![repository("app")], "app");
        type_text(&mut prompt, "fix claude \"the wheel");
        assert_eq!(prompt.unfinished(), Some(Unfinished::Quote));
        // Enter does nothing to a line that is not finished.
        assert_eq!(prompt.key(&key("enter")), Outcome::Open);
        assert_eq!(prompt.text(), "fix claude \"the wheel");

        type_text(&mut prompt, " scrolls\"");
        assert_eq!(prompt.unfinished(), None);
        let Outcome::Asked(task) = prompt.key(&key("enter")) else {
            panic!("the line is finished");
        };
        assert_eq!(task.worktree.branch, "fix");
        assert_eq!(task.program, ["claude", "the wheel scrolls"]);
    }

    #[test]
    fn a_long_line_shows_what_is_around_the_cursor() {
        let shown = |before: &str, after: &str, width| {
            let (before, after) = window(before, after, width);
            format!("{before}|{after}")
        };
        // What fits is shown whole.
        assert_eq!(shown("fix/", "scroll", 10), "fix/|scroll");
        // Typing at the end: the end is shown.
        assert_eq!(shown("fix/scrolling", "", 10), "…scrolling|");
        // In the middle: a third at most for what follows.
        assert_eq!(shown("fix/scrolling", " claude now", 12), "…rolling| cl…");
        // What follows gets what the start does not need.
        assert_eq!(shown("fix", "/scrolling claude", 12), "fix|/scrolli…");
        assert_eq!(shown("", "fix/scrolling", 6), "|fix/s…");
    }

    #[test]
    fn a_branch_is_given_another_name_in_a_line_that_starts_as_its_own() {
        let mut prompt = RenamePrompt::new("app", "marmot", "marmot");
        assert_eq!(prompt.around_cursor(), ("marmot", ""));
        // The name it has asks for nothing.
        assert_eq!(prompt.clone().key(&key("enter")), Named::Cancelled);
        assert_eq!(prompt.clone().key(&key("escape")), Named::Cancelled);

        // The line is edited as that of a task is.
        let held = |name: &str| Keystroke {
            modifiers: Modifiers::control(),
            ..key(name)
        };
        assert_eq!(prompt.key(&held("u")), Named::Open);
        assert_eq!(prompt.text(), "");
        // No name is not one: the prompt stays open.
        assert_eq!(prompt.key(&key("enter")), Named::Open);
        for character in ["f", "i", "x"] {
            assert_eq!(prompt.key(&typed(character)), Named::Open);
        }
        // A blank is not part of the name of a branch: a dash is meant.
        let space = Keystroke {
            key_char: Some(" ".to_owned()),
            ..key("space")
        };
        prompt.key(&space);
        prompt.insert("the\tscroll\n");
        assert_eq!(prompt.text(), "fix-the-scroll-");
        prompt.key(&key("backspace"));
        // What is held with a letter is not typed.
        prompt.key(&Keystroke {
            key_char: Some("x".to_owned()),
            ..held("x")
        });
        prompt.key(&key("home"));
        prompt.key(&typed("a"));
        prompt.key(&typed("/"));
        assert_eq!(prompt.around_cursor(), ("a/", "fix-the-scroll"));
        assert_eq!(
            prompt.key(&key("enter")),
            Named::Asked("a/fix-the-scroll".to_owned())
        );
        assert_eq!(
            (prompt.repository.as_str(), prompt.worktree.as_str()),
            ("app", "marmot")
        );
    }

    #[test]
    fn a_new_worktree_is_called_as_proposed_or_as_typed() {
        let prompt = || WorktreePrompt::new("app".to_owned(), Runs::Terminal, "marmot");
        let asked = |name: &str| Named::Asked(name.to_owned());
        // Enter agrees to the name that is proposed.
        assert!(prompt().is_untouched());
        assert_eq!(prompt().key(&key("enter")), asked("marmot"));
        assert_eq!(prompt().key(&key("escape")), Named::Cancelled);

        // What is typed takes its place, and is edited from there.
        let mut typing = prompt();
        for character in ["f", "i", "x", "x"] {
            assert_eq!(typing.key(&typed(character)), Named::Open);
        }
        typing.key(&key("backspace"));
        assert_eq!(typing.text(), "fix");
        assert_eq!(typing.key(&key("enter")), asked("fix"));
        // So does what is pasted.
        let mut pasting = prompt();
        pasting.insert("fix the scroll");
        assert_eq!(pasting.text(), "fix-the-scroll");

        // Moving in it keeps it, to change a part of it.
        let mut moving = prompt();
        moving.key(&key("home"));
        assert!(!moving.is_untouched());
        moving.key(&typed("a"));
        assert_eq!(moving.around_cursor(), ("a", "marmot"));

        // Erased, there is no name: the daemon gives one.
        let mut erased = prompt();
        erased.key(&key("backspace"));
        assert_eq!(erased.key(&key("enter")), asked(""));
        assert!(!WorktreePrompt::new("app".to_owned(), Runs::Terminal, "").is_untouched());
    }

    #[test]
    fn a_long_line_shows_its_end() {
        assert_eq!(tail("fix/scroll", 10), "fix/scroll");
        assert_eq!(tail("fix/scrolling", 10), "…scrolling");
        assert_eq!(tail("été/été/été", 4), "…été");
        assert_eq!(tail("abc", 0), "…");
    }
}
