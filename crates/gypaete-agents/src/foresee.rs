//! Which files each topic of a batch would change, foreseen by an agent that
//! can write nothing (ADR 0070): what it is started with, what it is told,
//! and how its answer is written and read.
//!
//! It is Claude Code, whatever works on the topics.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::{Agent, review, shell_word};

/// The model and the effort it runs with.
pub const MODEL: &str = "opus";
pub const EFFORT: &str = "medium";

/// What its tab is called.
pub const TAB_NAME: &str = "Foresees";

/// The most files that are taken for one topic.
const MOST_FILES: usize = 200;

/// What `gypaete foreseen --help` prints, and what the agent is told of how
/// to write what it foresees.
pub const HELP: &str = "\
Usage: gypaete foreseen <<'END'
<topic>: <file>, <file>
<topic>: none
<topic>: unknown
END

One line for each topic, by its name. The files are those the work would
change by more than a few lines, from the top of the repository, as git names
them. `none` is for a topic that changes only documentation in Markdown, and
`unknown` for one whose files cannot be told before the work begins.";

/// A topic to foresee the files of.
#[derive(Clone, Copy, Debug)]
pub struct ToForesee<'a> {
    pub name: &'a str,
    pub title: &'a str,
    /// The branch that has begun it; empty for none.
    pub branch: &'a str,
}

/// What was foreseen of each topic, by its name: its files, or `None` when
/// they cannot be told.
pub type Foreseen = BTreeMap<String, Option<Vec<String>>>;

/// The arguments that start Claude Code on `message`, with nothing that
/// writes. `program` is how `gypaete` is run.
pub fn args(program: &str, message: &str) -> Vec<String> {
    let mut args = review::reading_args(program, "foreseen");
    args.extend(Agent::Claude.first_request(MODEL, EFFORT, message));
    args
}

/// What it is asked.
pub fn asked(topics: &[ToForesee<'_>], program: &str) -> String {
    let mut text = String::from(
        "Foresee which files the work on each of these topics would change. Gypaete starts \
         together those that share no file, so that their branches merge without a conflict. \
         Nobody reads what you say: only the command at the end counts.\n\n",
    );
    for topic in topics {
        let _ = write!(
            text,
            "- {}: \u{201c}{}\u{201d}, in .gypaete/topics/{}.md",
            topic.name, topic.title, topic.name
        );
        if !topic.branch.is_empty() {
            let _ = write!(
                text,
                ", begun on the branch {}: `git log -p HEAD..{}`",
                topic.branch,
                shell_word(topic.branch)
            );
        }
        text.push('\n');
    }
    let _ = write!(
        text,
        "\nRead the file of each topic, then as much of the code as it takes to tell where the \
         work would go. Name the files that would change by more than a few lines, tests \
         included, that exist today. Leave out those in Markdown, and those that would get a \
         line or two, such as a list of modules. When you hesitate about a file, name it: two \
         topics apart cost less than a conflict. Say `unknown` only when nothing can be told. \
         Write nothing: your tools that write are refused.\n\n\
         End with `{program} foreseen`, what you foresee on its standard input, then end your \
         turn.\n\n{HELP}",
        program = shell_word(program),
    );
    text
}

/// Reads what was foreseen, as [`HELP`] says it is written. The error says
/// what is wrong with it.
pub fn parse(text: &str) -> Result<Foreseen, String> {
    let mut foreseen = Foreseen::new();
    for (line, number) in text.lines().zip(1..) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((topic, files)) = line.split_once(':') else {
            return Err(format!("line {number}: it is to be `<topic>: <files>`"));
        };
        let (topic, files) = (topic.trim(), files.trim());
        if topic.is_empty() || topic.contains(char::is_whitespace) {
            return Err(format!(
                "line {number}: {topic:?} is not the name of a topic"
            ));
        }
        let files = match files {
            "" => {
                return Err(format!(
                    "line {number}: it names no file: say none or unknown"
                ));
            }
            "none" => Some(Vec::new()),
            "unknown" => None,
            files => {
                let mut named: Vec<String> = (files.split(','))
                    .map(|file| file.trim().trim_matches('`').trim_start_matches("./"))
                    .filter(|file| !file.is_empty())
                    .map(str::to_owned)
                    .collect();
                if named.iter().any(|file| file.starts_with('/')) {
                    return Err(format!(
                        "line {number}: files are named from the top of the repository"
                    ));
                }
                named.sort();
                named.dedup();
                // So many is as good as not known.
                (named.len() <= MOST_FILES).then_some(named)
            }
        };
        if foreseen.insert(topic.to_owned(), files).is_some() {
            return Err(format!("line {number}: {topic} is there twice"));
        }
    }
    if foreseen.is_empty() {
        return Err("no topic is named".to_owned());
    }
    Ok(foreseen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_foreseen_is_read_as_it_is_told_to_be_written() {
        let text = "one: b.rs, ./a.rs, `a.rs`\n\ntwo: none\nthree: unknown\n";
        let foreseen = parse(text).expect("it is read");
        assert_eq!(
            foreseen["one"],
            Some(vec!["a.rs".to_owned(), "b.rs".to_owned()])
        );
        assert_eq!(foreseen["two"], Some(Vec::new()));
        assert_eq!(foreseen["three"], None);
    }

    #[test]
    fn what_is_wrong_is_said_with_its_line() {
        for (text, wrong) in [
            ("", "no topic"),
            ("one a.rs", "line 1"),
            ("one: a.rs\none: b.rs", "twice"),
            ("one:", "none or unknown"),
            ("one: /etc/passwd", "from the top"),
            ("some words: a.rs", "not the name"),
        ] {
            let error = parse(text).expect_err(text);
            assert!(error.contains(wrong), "{text:?}: {error}");
        }
    }

    #[test]
    fn it_can_read_and_answer_and_nothing_else() {
        let topic = ToForesee {
            name: "one",
            title: "One",
            branch: "feat/one",
        };
        let message = asked(&[topic], "/bin/gypaete");
        assert!(message.contains(".gypaete/topics/one.md"));
        assert!(message.contains("git log -p HEAD..feat/one"));
        let args = args("/bin/gypaete", &message);
        assert!(args.contains(&"Bash(/bin/gypaete foreseen)".to_owned()));
        assert!(!args.iter().any(|arg| arg.contains("gypaete reviewed")));
        let refused = args.iter().position(|arg| arg == "--disallowedTools");
        let allowed = args.iter().position(|arg| arg == "--allowedTools");
        assert!(refused < allowed);
        assert!(args.contains(&"Write".to_owned()));
    }
}
