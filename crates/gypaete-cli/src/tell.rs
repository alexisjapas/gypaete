//! What an agent explains to its user with `gypaete tell` (ADR 0049): how
//! it is written, and what the command answers. An agent reads both.

/// What `gypaete tell --help` prints. Only the agents that tell read it.
pub(crate) const HELP: &str = "\
Usage: gypaete tell \"<what it explains, in one line>\" <<'END'
The explanation, in Markdown, in the language you speak with the user.
# Titles, paragraphs, - and 1. lists, | tables |, ``` blocks of code,
**bold**, *italics*, `code` and links are laid out for them.
END

It is shown beside your terminal, where they read it at their pace, select
and copy it, and find it again later. Tell what the user asked you to
explain, compare or sum up, when it needs more than a few paragraphs, or a
table or a list to be read. Not a report of your work, not a short answer,
and not a question: that is ask. Told again under the same title, it
replaces the sheet. They answer in the terminal.
";

/// What the agent is told once its sheet is taken in.
pub(crate) fn taken(number: u64) -> String {
    format!(
        "Sheet {number} is shown to the user beside your terminal. End your answer with one \
         line, in their language, that says it is there, and do not write its text again."
    )
}
