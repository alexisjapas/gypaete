//! What an agent is doing, in a few words that can be shown to anybody who
//! looks over the shoulder of its user (ADR 0067).
//!
//! What a tool is given can hold anything: the content of a file, a password
//! on a command line, a key in an address. So nothing is taken from it but
//! the name of a file. A command is told in words of our own, which are in
//! [`programs`]: it is only looked at to choose one of them. The shell is read
//! roughly, and what is misread there gives a word that is wrong, never one of
//! the command. All the rest is said by the kind of the tool.

mod programs;

use std::path::Path;

use self::programs::PROGRAMS;

/// The most characters of the name of a file.
const NAME_CHARACTERS: usize = 40;

/// What runs another program, with options that are numbers at most.
const WRAPPERS: &[&str] = &[
    "command", "env", "exec", "ionice", "nice", "nohup", "time", "timeout",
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
                Some((program, Some(task))) => format!("Runs {program} {task}"),
                Some((program, None)) => format!("Runs {program}"),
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
        .filter(|character| is_shown(*character))
        .take(NAME_CHARACTERS)
        .collect();
    if name.chars().filter(|it| is_shown(*it)).count() > NAME_CHARACTERS {
        short.push('…');
    }
    (!short.trim().is_empty()).then_some(short)
}

/// Whether a character is seen where it is, and changes nothing around it. The
/// others can make a name look like another one: those that turn the direction
/// of the text, and those that take no room.
#[must_use]
pub fn is_shown(character: char) -> bool {
    !character.is_control()
        && !matches!(
            character,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// The program a command runs, and what it is asked for, as they are in our
/// list: nothing of what is returned comes from the command. `None` when it is
/// not there, or when what comes before it is not plain.
fn command(text: &str) -> Option<(&'static str, Option<&'static str>)> {
    let mut rest = text;
    loop {
        let (words, after) = simple_command(rest);
        let mut words = words.into_iter().peekable();
        let mut is_plain = true;
        while let Some(word) = words.next_if(Word::is_assignment) {
            is_plain &= !word.is_computed;
        }
        while words.next_if(|word| word.is_one_of(WRAPPERS)).is_some() {
            while let Some(word) = words.next_if(|word| word.is_option() || word.is_assignment()) {
                is_plain &= !word.is_computed;
            }
        }
        match words.next() {
            Some(program) if !program.is_one_of(PREAMBLES) => {
                let name = program.text.rsplit('/').next()?;
                let known = PROGRAMS.iter().find(|(known, _)| *known == name);
                let (name, tasks) = known.filter(|_| is_plain && !program.is_computed)?;
                let task = words.next().and_then(|word| {
                    let task = tasks.iter().find(|task| **task == word.text);
                    task.copied()
                });
                return Some((name, task));
            }
            _ => {
                if !is_plain || words.any(|word| word.is_computed) {
                    return None;
                }
                rest = after?;
            }
        }
    }
}

/// A word of a command, as it is written.
struct Word<'a> {
    text: &'a str,
    /// It is not only text: the shell makes something of it, or takes more
    /// than the word.
    is_computed: bool,
}

impl Word<'_> {
    fn is_one_of(&self, names: &[&str]) -> bool {
        names.contains(&self.text)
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
}

/// The words of the first simple command of `text`, and what follows it, if
/// anything does. It knows no more of the shell than quotes and comments.
fn simple_command(text: &str) -> (Vec<Word<'_>>, Option<&str>) {
    let mut words = Vec::new();
    let mut start = None;
    let mut is_computed = false;
    let mut quote = None;
    for (at, character) in text.char_indices() {
        // Even between quotes: what is in there may have quotes of its own.
        let computes = "$`\\<>".contains(character);
        if let Some(open) = quote {
            is_computed |= computes;
            if character == open {
                quote = None;
            }
            continue;
        }
        if character.is_whitespace() || ";&|()".contains(character) {
            if let Some(start) = start.take() {
                // An array, or a function.
                is_computed |= character == '(';
                let text = &text[start..at];
                words.push(Word { text, is_computed });
                is_computed = false;
            }
            if character == '\n' || !character.is_whitespace() {
                return (words, Some(&text[at + character.len_utf8()..]));
            }
            continue;
        }
        if start.is_none() && character == '#' {
            // To the end of the line, which ends the command too.
            let line = text[at..].find('\n');
            return (words, line.map(|end| &text[at + end + 1..]));
        }
        start.get_or_insert(at);
        is_computed |= computes;
        if "'\"".contains(character) {
            quote = Some(character);
        }
    }
    if let Some(start) = start {
        // A quote that nothing closes: it was not understood.
        is_computed |= quote.is_some();
        let text = &text[start..];
        words.push(Word { text, is_computed });
    }
    (words, None)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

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
        // Nothing that turns the text around, or that is not seen.
        let odd = "/work/a\u{202e}sr\u{2066}b\u{200b}\u{feff}\u{ad}\u{e0041}.rs";
        assert_eq!(on("Edit", odd), "Edits asrb.rs");
        assert_eq!(on("Edit", "/work/\u{202e}\u{200b}"), "Edits a file");
        assert_eq!(
            on("Edit", "/work/\u{e9}t\u{e9}.rs"),
            "Edits \u{e9}t\u{e9}.rs"
        );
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
            ("A='b c' env D=1 cargo test", "Runs cargo test"),
            ("cargo secret-task", "Runs cargo"),
            ("./deploy.sh now", "Runs a command"),
            ("timeout -s KILL 5 cargo test", "Runs a command"),
            ("cd \"$HERE\" && ls", "Runs a command"),
            ("exec 2>&1; ls", "Runs a command"),
            ("nix develop -c cargo test", "Runs nix develop"),
            ("", "Runs a command"),
            ("# nothing", "Runs a command"),
        ] {
            assert_eq!(runs(command), told, "{command}");
        }
    }

    /// All that can be said of a command.
    fn vocabulary() -> HashSet<String> {
        let programs = PROGRAMS.iter().flat_map(|(program, tasks)| {
            let tasks = tasks
                .iter()
                .map(move |task| format!("Runs {program} {task}"));
            tasks.chain([format!("Runs {program}")])
        });
        programs.chain(["Runs a command".to_owned()]).collect()
    }

    #[test]
    fn the_list_has_plain_names_once_each() {
        let mut names = HashSet::new();
        for (program, tasks) in PROGRAMS {
            assert!(names.insert(program), "{program} is there twice");
            for word in tasks.iter().chain([program]) {
                let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-+".contains(&byte);
                assert!(word.len() <= 12 && word.bytes().all(is_plain), "{word}");
            }
        }
    }

    #[test]
    fn nothing_of_a_command_is_told() {
        let vocabulary = vocabulary();
        for command in [
            "TOKEN=hunter2 curl -H 'X: hunter2' https://example.org/?key=hunter2",
            "export TOKEN=hunter2; curl https://hunter2@example.org",
            "TOKEN='a b; hunter2' ./deploy.sh hunter2",
            "mysql -phunter2",
            "git -c http.extraHeader=hunter2 fetch",
            "git hunter2",
            "git hunter",
            "npm HUNTER",
            "\"hunter2\" x",
            "$(cat hunter2) x",
            "`hunter2 y`",
            "echo hunter2 | sudo -S ls",
            "echo \"it \\\" ; hunter2\" x",
            "cat <<E\nhunter2\nE",
            "cd \"hunter2",
            // Those that a parser that knew more of the shell let out.
            "TOKENS=(ghp_hunter2abcdefghijklmnopqrstuvwxyz123 b)",
            "KEYS=(hunter2)",
            "export KEYS=(hunter2 b)",
            "X=1 Y=(hunter2 b) ls",
            "AUTH=\"$(echo -n \"$USER hunter2 $SALT\" | sha256sum)\"; curl https://example.org",
            "MSG=\"$(echo \"password hunter2 here\")\" && git commit -m \"$MSG\"",
            "export AUTH=\"$(echo \"user; hunter2 foo\" | base64)\"",
            "source /dev/stdin <<E\nhunter2\nE",
            ": <<'E'\nhunter2 x\nE",
            "X=${X:-a hunter2 b} ls",
            "cd $'it\\'s; hunter2 x'",
        ] {
            let told = runs(command);
            assert!(vocabulary.contains(&told), "{command}: {told}");
            assert!(!told.contains("hunter"), "{command}: {told}");
        }
        for skipped in ["KEYS=(ls)", "X=$(ls) ls", ": <<E\nls\nE", "cd `ls`; ls"] {
            assert_eq!(runs(skipped), "Runs a command", "{skipped}");
        }
    }

    #[test]
    fn whatever_the_command_only_words_of_the_list_are_told() {
        const PIECES: &[&str] = &[
            " ", " ", " ", "\n", ";", "&&", "|", "(", ")", "=(", "\"", "'", "`", "$", "$(", "${",
            ":-", "}", "\\", "<<E\n", "<<'E'\n", "\nE\n", "<", ">", "2>&1", "#", "=", "X=", "/",
            "-", "-c", "5", "cd", "export", "source", ":", "env", "nice", "timeout", "git",
            "cargo", "ls", "test", "hunter2", "hunter2", "hunter2", "\u{202e}", "\u{e9}",
        ];
        let vocabulary = vocabulary();
        // The same ones each time: a failure can be looked at.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % below as u64).expect("a small number")
        };
        let mut named = 0;
        for _ in 0..100_000 {
            let command: String = (0..=next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
            let told = runs(&command);
            assert!(vocabulary.contains(&told), "{command:?}: {told}");
            named += usize::from(told != "Runs a command");
        }
        assert!(named > 100, "only {named} were understood at all");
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
