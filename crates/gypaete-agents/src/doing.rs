//! What an agent is doing, in a few words that can be shown to anybody who
//! looks over the shoulder of its user (ADR 0067).
//!
//! What a tool is given can hold anything: the content of a file, a password
//! on a command line, a key in an address. So nothing is taken from it but
//! the name of a file, the name of a program, and the word that follows it
//! for the few programs known to take the name of a task there. All the rest
//! is said by the kind of the tool.

use std::path::Path;

/// The most characters of the name of a file or of a program.
const NAME_CHARACTERS: usize = 40;

/// The programs whose first argument is the name of what they are to do.
const WITH_TASKS: &[&str] = &[
    "apt",
    "brew",
    "bun",
    "cargo",
    "deno",
    "docker",
    "dotnet",
    "gh",
    "git",
    "glab",
    "go",
    "gradle",
    "gypaete",
    "just",
    "kubectl",
    "make",
    "mvn",
    "nix",
    "npm",
    "npx",
    "pip",
    "pnpm",
    "podman",
    "poetry",
    "rustup",
    "systemctl",
    "terraform",
    "uv",
    "yarn",
];

/// What runs another program, with options that are numbers at most.
const WRAPPERS: &[&str] = &[
    "command", "exec", "ionice", "nice", "nohup", "time", "timeout",
];

/// What is done before what matters, and says nothing.
const PREAMBLES: &[&str] = &[
    ".", ":", "cd", "export", "pushd", "set", "shopt", "source", "true", "ulimit", "umask", "unset",
];

/// What the use of a tool is, of those of Claude Code. `field` gives the text
/// of a field of what the tool was given, or an empty one.
pub(crate) fn doing<'a>(tool: &str, field: impl Fn(&str) -> &'a str) -> String {
    let on_file = |verb: &str, name: &str| match file(field(name)) {
        Some(file) => format!("{verb} {file}"),
        None => format!("{verb} a file"),
    };
    let known = match tool {
        "Edit" | "MultiEdit" => return on_file("Edits", "file_path"),
        "Write" => return on_file("Writes", "file_path"),
        "Read" => return on_file("Reads", "file_path"),
        "NotebookEdit" => return on_file("Edits", "notebook_path"),
        "Bash" => {
            return match command(field("command")) {
                Some(command) => format!("Runs {command}"),
                None => "Runs a command".to_owned(),
            };
        }
        "Grep" | "Glob" | "LS" | "LSP" => "Searches the files",
        "WebSearch" => "Searches the web",
        "WebFetch" => "Reads a web page",
        "Agent" | "Task" => "Hands work to a sub-agent",
        "AskUserQuestion" => "Asks a question",
        "EnterPlanMode" | "ExitPlanMode" => "Makes a plan",
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet" => {
            "Keeps its list of tasks"
        }
        "BashOutput" | "TaskOutput" | "Monitor" => "Looks at what runs",
        "KillShell" | "TaskStop" => "Stops what it ran",
        "Skill" => "Follows a skill",
        "ToolSearch" => "Looks for a tool",
        // The name of one that was added can say more than its user would.
        _ => "Uses a tool",
    };
    known.to_owned()
}

/// The name of a file, without where it is. A decision record goes by its
/// number, which says it better than the start of its name.
fn file(path: &str) -> Option<String> {
    let path = Path::new(path);
    let name = path.file_name()?.to_str()?;
    let folder = path.parent().and_then(Path::file_name);
    if folder.is_some_and(|folder| folder == "adr")
        && let Some((number, _)) = name.split_once('-')
        && number.len() == 4
        && number.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Some(format!("ADR-{number}"));
    }
    let mut short: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(NAME_CHARACTERS)
        .collect();
    if name.chars().count() > NAME_CHARACTERS {
        short.push('…');
    }
    (!short.trim().is_empty()).then_some(short)
}

/// The program a command runs, and what it is asked for where that is a plain
/// word. `None` when it is not clear which one it is: a word that is quoted or
/// computed is never shown.
fn command(text: &str) -> Option<String> {
    let mut rest = text;
    loop {
        let (words, after) = simple_command(rest);
        let mut words = words.into_iter().skip_while(Word::is_assignment).peekable();
        while words.next_if(|word| word.is_one_of(WRAPPERS)).is_some() {
            while words
                .next_if(|word| word.is_option() || word.is_assignment())
                .is_some()
            {}
        }
        match words.next() {
            Some(program) if !program.is_one_of(PREAMBLES) => {
                let name = program.program()?;
                let task = words
                    .next()
                    .filter(|_| WITH_TASKS.contains(&name))
                    .and_then(|word| word.task());
                return Some(match task {
                    Some(task) => format!("{name} {task}"),
                    None => name.to_owned(),
                });
            }
            _ => rest = after?,
        }
    }
}

/// A word of a command, as it is written. Whether it is only plain
/// characters is all that is known of what the shell makes of it.
struct Word<'a> {
    text: &'a str,
    is_plain: bool,
}

impl<'a> Word<'a> {
    fn is_one_of(&self, names: &[&str]) -> bool {
        self.is_plain && names.contains(&self.text)
    }

    /// `NAME=value`, whatever the value is.
    fn is_assignment(&self) -> bool {
        self.text.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && !name.starts_with(|first: char| first.is_ascii_digit())
                && (name.bytes()).all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
    }

    /// An option of a wrapper, or its value: how nice, or for how long.
    fn is_option(&self) -> bool {
        self.text
            .starts_with(|first: char| first == '-' || first.is_ascii_digit())
    }

    fn program(&self) -> Option<&'a str> {
        let name = self.text.rsplit('/').next()?;
        let is_name = self.is_plain
            && name.len() <= NAME_CHARACTERS
            && name.starts_with(|first: char| first.is_ascii_alphanumeric())
            && (name.bytes()).all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte));
        is_name.then_some(name)
    }

    /// The name of a task: a lowercase word, short enough not to be a secret.
    fn task(&self) -> Option<&'a str> {
        let is_task = self.is_plain
            && self.text.len() <= 20
            && self
                .text
                .starts_with(|first: char| first.is_ascii_lowercase())
            && (self.text.bytes()).all(|byte| byte.is_ascii_lowercase() || b"-:".contains(&byte));
        is_task.then_some(self.text)
    }
}

/// The words of the first simple command of `text`, and what follows it, if
/// anything does. It knows of the shell what it takes not to mistake a part of
/// a quoted text for a command.
fn simple_command(text: &str) -> (Vec<Word<'_>>, Option<&str>) {
    let mut words = Vec::new();
    let mut start = None;
    let mut is_plain = true;
    let mut quote = None;
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        if let Some(open) = quote {
            if character == '\\' && open == '"' {
                characters.next();
            } else if character == open {
                quote = None;
            }
            continue;
        }
        let ends = character.is_whitespace() || ";&|()".contains(character);
        if ends {
            if let Some(start) = start.take() {
                let text = &text[start..at];
                words.push(Word { text, is_plain });
                is_plain = true;
            }
            if character == '\n' || !character.is_whitespace() {
                return (words, Some(&text[at + 1..]));
            }
            continue;
        }
        if start.is_none() && character == '#' {
            // To the end of the line, which ends the command too.
            let line = text[at..].find('\n');
            return (words, line.map(|end| &text[at + end + 1..]));
        }
        start.get_or_insert(at);
        match character {
            '\'' | '"' | '`' => {
                quote = Some(character);
                is_plain = false;
            }
            '\\' => {
                characters.next();
                is_plain = false;
            }
            '$' | '*' | '?' | '<' | '>' | '{' | '}' | '~' | '!' => is_plain = false,
            _ => {}
        }
    }
    if let Some(start) = start {
        let text = &text[start..];
        words.push(Word { text, is_plain });
    }
    (words, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(command: &str) -> String {
        doing("Bash", |name| if name == "command" { command } else { "" })
    }

    fn on(tool: &str, path: &str) -> String {
        doing(tool, |name| if name == "file_path" { path } else { "" })
    }

    #[test]
    fn a_file_is_told_by_its_name_alone() {
        assert_eq!(on("Edit", "/home/someone/secret/view.rs"), "Edits view.rs");
        assert_eq!(on("Write", "notes.md"), "Writes notes.md");
        assert_eq!(
            on("Read", "/work/docs/adr/0053-each-computer.md"),
            "Reads ADR-0053"
        );
        assert_eq!(on("Read", "/work/docs/adr/README.md"), "Reads README.md");
        assert_eq!(on("Read", ""), "Reads a file");
        assert_eq!(on("Read", "/"), "Reads a file");
        let long = on("Edit", &format!("/work/{}.rs", "x".repeat(200)));
        assert_eq!(long.chars().count(), "Edits ".len() + NAME_CHARACTERS + 1);
        assert_eq!(on("Edit", "/work/a\u{1b}[2J\n.rs"), "Edits a[2J.rs");
    }

    #[test]
    fn a_command_is_told_by_its_program_and_its_task() {
        for (command, told) in [
            ("cargo test --workspace -- some_test", "Runs cargo test"),
            ("git commit -m 'a secret'", "Runs git commit"),
            ("ls -la /home/someone", "Runs ls"),
            ("/usr/bin/perl -e 'print 1'", "Runs perl"),
            ("cd \"/a && b\" && cargo clippy", "Runs cargo clippy"),
            ("set -e\n\n# Count; them\ngrep -c x y", "Runs grep"),
            ("nice -n 15 ionice -c3 cargo build", "Runs cargo build"),
            ("timeout 10s npm run dev:all", "Runs npm run"),
            ("(cd sub; make all)", "Runs make all"),
            ("nix develop -c cargo test", "Runs nix develop"),
            ("", "Runs a command"),
            ("# nothing", "Runs a command"),
        ] {
            assert_eq!(runs(command), told, "{command}");
        }
    }

    #[test]
    fn no_argument_that_could_be_a_secret_is_told() {
        for command in [
            "TOKEN=hunter2 curl -H 'X: hunter2' https://example.org/?key=hunter2",
            "export TOKEN=hunter2; curl https://hunter2@example.org",
            "TOKEN='a b; hunter2' ./deploy.sh hunter2",
            "mysql -phunter2",
            "git -c http.extraHeader=hunter2 fetch",
            "git hunter2",
            "npm HUNTER",
            "\"hunter2\" x",
            "$(cat hunter2) x",
            "`hunter2 y`",
            "echo hunter2 | sudo -S ls",
            "echo \"it \\\" ; hunter2\" x",
            "cat <<E\nhunter2\nE",
            "cd \"hunter2",
        ] {
            let told = runs(command);
            assert!(!told.to_lowercase().contains("hunter"), "{command}: {told}");
            assert!(told.chars().count() < 60, "{told}");
        }
    }

    #[test]
    fn the_other_tools_are_told_by_what_they_are() {
        let secret = |_: &str| "https://example.org/?key=hunter2";
        for (tool, told) in [
            ("WebFetch", "Reads a web page"),
            ("WebSearch", "Searches the web"),
            ("Grep", "Searches the files"),
            ("Agent", "Hands work to a sub-agent"),
            ("mcp__private-server__send", "Uses a tool"),
            ("", "Uses a tool"),
        ] {
            assert_eq!(doing(tool, secret), told);
        }
    }
}
