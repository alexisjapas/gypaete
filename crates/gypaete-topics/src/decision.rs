//! What waits for the owner of a project to decide, as its files say it: a
//! line `- Decide: ...` of a topic, and a decision record that is still
//! proposed.

use crate::folder::DIRECTORY;

/// Where the decision records of a project are, from the top of a working
/// tree. Not every project has some.
pub const RECORDS: &str = "docs/adr";

/// A decision that a topic waits for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// In one line, a link being the words it is under.
    pub question: String,
    /// The document to read first, from the top of the working tree.
    pub document: Option<String>,
    /// What it changes for the owner. Empty when nobody said, as the two
    /// others.
    pub changes: String,
    /// What is recommended.
    pub recommended: String,
    /// What happens if it is refused.
    pub refused: String,
}

/// What a line of a decision says besides its question.
const DETAILS: [&str; 3] = ["Changes", "Recommended", "If refused"];

impl Decision {
    /// The details in the order they are written.
    fn details(&self) -> [&str; 3] {
        [&self.changes, &self.recommended, &self.refused]
    }

    fn detail(&mut self, nth: usize) -> &mut String {
        match nth {
            0 => &mut self.changes,
            1 => &mut self.recommended,
            _ => &mut self.refused,
        }
    }

    /// Reads the value of a line and the lines that go on with it. The error
    /// is what to correct; what could be read is there all the same.
    pub(crate) fn read(value: &str, more: &[&str]) -> (Self, Option<String>) {
        let mut decision = Self::default();
        let mut question = value.trim().to_owned();
        let mut on: Option<usize> = None;
        for line in more {
            let line = line.trim();
            let line = line.strip_prefix("- ").unwrap_or(line);
            let named = line.split_once(':').and_then(|(name, value)| {
                let name = name.trim().trim_matches('*').trim();
                let nth = DETAILS.iter().position(|d| d.eq_ignore_ascii_case(name))?;
                Some((nth, value.trim_start_matches('*').trim()))
            });
            let words = match named {
                Some((nth, value)) => {
                    on = Some(nth);
                    value
                }
                None => line,
            };
            let to = match on {
                Some(nth) => decision.detail(nth),
                None => &mut question,
            };
            if !to.is_empty() && !words.is_empty() {
                to.push(' ');
            }
            to.push_str(words);
        }
        let (question, target) = without_links(&question);
        decision.question = question;
        let mut wrong = None;
        if let Some(target) = target {
            decision.document = document_of(&target);
            if decision.document.is_none() {
                wrong = Some(format!(
                    "{target} is not a document of the repository: a decision can link to one, \
                     such as `[the study](../../docs/study.md)`"
                ));
            }
        }
        if decision.question.is_empty() {
            wrong = Some("Decide is there without what is to be decided".to_owned());
        }
        (decision, wrong)
    }

    /// The lines it is written as.
    pub(crate) fn lines(&self) -> Vec<String> {
        let question = in_one_line(&self.question);
        let asked = match &self.document {
            // The link works where the file is read as Markdown too.
            Some(document) => {
                let up = DIRECTORY.split('/').map(|_| "../").collect::<String>();
                let document = document.replace(' ', "%20");
                let question = question.replace('[', "(").replace(']', ")");
                format!("[{question}]({up}{document})")
            }
            None => question,
        };
        let mut lines = vec![format!("- Decide: {asked}")];
        for (name, detail) in DETAILS.iter().zip(self.details()) {
            let detail = in_one_line(detail);
            if !detail.is_empty() {
                lines.push(format!("  {name}: {detail}"));
            }
        }
        lines
    }
}

fn in_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A text with the words of its links instead of them, and where the first
/// one leads.
fn without_links(text: &str) -> (String, Option<String>) {
    let mut plain = String::new();
    let mut target = None;
    let mut rest = text;
    while let Some((before, words, to, after)) = first_link(rest) {
        plain.push_str(before);
        plain.push_str(words);
        target.get_or_insert_with(|| to.to_owned());
        rest = after;
    }
    plain.push_str(rest);
    (in_one_line(&plain), target)
}

/// The first `[words](target)` of a text, with what is around it.
///
/// Each part of the text is looked at once, however many marks are in it.
fn first_link(text: &str) -> Option<(&str, &str, &str, &str)> {
    let mut from = 0;
    let mut end = 0;
    loop {
        let middle = from + text[from..].find("](")?;
        if end < middle {
            // Without one from here on, nothing after it is a link either.
            end = middle + text[middle..].find(')')?;
        }
        if let Some(open) = text[from..middle].rfind('[') {
            let open = from + open;
            let target = text[middle + 2..end].trim();
            return Some((
                &text[..open],
                &text[open + 1..middle],
                target,
                &text[end + 1..],
            ));
        }
        from = middle + 2;
    }
}

/// Where a link of a topic leads, from the top of the working tree, or
/// nothing when it leads out of it. As in any Markdown file it is from the
/// folder of the topics, but for a path such as `docs/study.md`, which is
/// from the top: it is what one writes without thinking of it.
fn document_of(target: &str) -> Option<String> {
    let target = target.trim_start_matches('<').trim_end_matches('>');
    let target = target.split('#').next().unwrap_or_default();
    let target = target.replace("%20", " ");
    if target.is_empty() || target.contains([':', '\\', '\0']) {
        return None;
    }
    let from_the_top = !target.starts_with('.') && target.contains('/');
    let mut path: Vec<&str> = if from_the_top {
        Vec::new()
    } else {
        DIRECTORY.split('/').collect()
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop()?;
            }
            part => path.push(part),
        }
    }
    // What git keeps for itself is nothing to read.
    let is_ours = !path.iter().any(|part| part.eq_ignore_ascii_case(".git"));
    (is_ours && !path.is_empty()).then(|| path.join("/"))
}

/// A decision record, from what the beginning of its file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub title: String,
    /// It waits for the owner to accept it.
    pub is_proposed: bool,
    /// What it says in short, or how its decision starts when it has no such
    /// words. Empty when there is neither.
    pub short: String,
}

impl Record {
    #[must_use]
    pub fn read(text: &str) -> Self {
        let lines: Vec<&str> = text.lines().collect();
        let mut record = Self::default();
        let title = lines.iter().find_map(|line| line.strip_prefix("# "));
        record.title = title.unwrap_or_default().trim().to_owned();
        // The header ends with the first heading under the title.
        let header = lines.iter().take_while(|line| !line.starts_with("## "));
        let status = header.clone().find_map(|line| {
            let (name, value) = line.trim_start_matches(['-', '*', ' ']).split_once(':')?;
            let name = name.trim_matches(['*', ' ']);
            name.eq_ignore_ascii_case("status")
                .then(|| value.trim_matches(['*', ' ', '.']))
        });
        let status = status.map(str::to_owned);
        let marked = lines.iter().position(|line| line.starts_with("**In short"));
        let under = |heading: &str| {
            let is_it = |line: &&str| {
                let words = line.strip_prefix("## ").map(str::trim);
                words.is_some_and(|words| words.eq_ignore_ascii_case(heading))
            };
            lines.iter().position(is_it).map(|at| at + 1)
        };
        // Or it has a heading of its own, as in the records of many projects.
        let status = status.or_else(|| Some(paragraph(&lines[under("Status")?..])));
        record.is_proposed = status.is_some_and(|status| is_proposed(&status));
        let from = marked
            .or_else(|| under("In short"))
            .or_else(|| under("Decision"));
        if let Some(from) = from {
            let words = paragraph(&lines[from..]);
            let words = words
                .strip_prefix("**In short")
                .map_or(words.as_str(), |rest| {
                    rest.trim_start_matches(['.', ':', '*', ' '])
                });
            record.short = without_links(words).0.replace("**", "").replace('`', "");
        }
        record
    }
}

/// Whether what a record says of its status is that it is proposed, and not
/// that it was: `Proposed, would replace ADR-0003` is, and `Proposed in May,
/// accepted in June` is not.
fn is_proposed(status: &str) -> bool {
    let status = status.to_lowercase();
    let mut words = status
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty());
    words.next() == Some("proposed") && !words.any(|word| matches!(word, "accepted" | "rejected"))
}

/// The first paragraph of some lines, as one line.
fn paragraph(lines: &[&str]) -> String {
    let lines = lines.iter().skip_while(|line| line.trim().is_empty());
    let lines = lines.take_while(|line| !line.trim().is_empty() && !line.starts_with('#'));
    in_one_line(&lines.copied().collect::<Vec<_>>().join(" "))
}

/// The most decisions of one topic that its owner is shown: nobody has more
/// to decide at a time.
pub const LINES_TOLD: usize = 20;

/// The number of a decision record, from the name of its file, such as
/// `0067-an-agent-tells.md`. The template and the index have none.
#[must_use]
pub fn record_number(file: &str) -> Option<u32> {
    let (number, rest) = file.strip_suffix(".md")?.split_once('-')?;
    let is_one = number.len() == 4 && number.bytes().all(|b| b.is_ascii_digit());
    (is_one && !rest.is_empty()).then(|| number.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(value: &str) -> (Decision, Option<String>) {
        Decision::read(value, &[])
    }

    #[test]
    fn a_link_is_a_document_of_the_repository() {
        for (target, expected) in [
            ("../../docs/study.md", Some("docs/study.md")),
            ("docs/study.md", Some("docs/study.md")),
            ("/docs/study.md", Some("docs/study.md")),
            ("../../docs/a%20b.md#part", Some("docs/a b.md")),
            ("page.md", Some(".gypaete/topics/page.md")),
            ("../../../secret.md", None),
            ("docs/../../secret.md", None),
            ("https://example.org/a.md", None),
            ("../../.git/config", None),
            ("../../.GIT/config", None),
            ("vendor/one/.git/config", None),
            ("#part", None),
        ] {
            let (decision, wrong) = read(&format!("Accept [the study]({target})?"));
            assert_eq!(decision.question, "Accept the study?", "{target}");
            assert_eq!(decision.document.as_deref(), expected, "{target}");
            assert_eq!(wrong.is_some(), expected.is_none(), "{target}");
        }
        assert_eq!(
            read("Keep [it] (or not)?").0.question,
            "Keep [it] (or not)?"
        );
        assert!(read(" ").1.is_some());
        let two = read("](x) [one](docs/a.md) and [two](docs/b.md)").0;
        assert_eq!(two.question, "](x) one and two");
        assert_eq!(two.document.as_deref(), Some("docs/a.md"));
    }

    #[test]
    fn many_marks_are_read_in_no_time() {
        let began = std::time::Instant::now();
        for (piece, end) in [("](", ""), ("](", ")"), ("[](", ""), ("[", "](a)")] {
            let text = format!("{}{end}", piece.repeat(300_000));
            read(&text);
        }
        // Looking through what is left for each mark takes minutes.
        assert!(began.elapsed().as_secs() < 10, "{:?}", began.elapsed());
    }

    #[test]
    fn a_decision_is_read_as_it_is_written() {
        let decision = Decision {
            question: "Which bridge comes first?".to_owned(),
            document: Some("docs/a b.md".to_owned()),
            changes: "The phone can answer.".to_owned(),
            recommended: String::new(),
            refused: "Nothing is lost.".to_owned(),
        };
        let lines = decision.lines();
        assert_eq!(
            lines,
            [
                "- Decide: [Which bridge comes first?](../../docs/a%20b.md)",
                "  Changes: The phone can answer.",
                "  If refused: Nothing is lost.",
            ]
        );
        let more: Vec<&str> = lines[1..].iter().map(String::as_str).collect();
        let value = lines[0].strip_prefix("- Decide: ").expect("it is one");
        assert_eq!(Decision::read(value, &more), (decision, None));

        // Lines of any length, by hand.
        let more = ["  comes first?", "  - **Changes:** All", "    of it."];
        let (decision, _) = Decision::read("Which", &more);
        assert_eq!(decision.question, "Which comes first?");
        assert_eq!(decision.changes, "All of it.");
    }

    #[test]
    fn a_record_says_whether_it_waits() {
        let proposed = "# ADR-0067: Words\n\n- Status: Proposed\n- Date: 2026-12-31\n\n\
                        ## Context\n\n**In short.** A few [words](a.md)\nof `it`.\n\nMore.\n";
        let record = Record::read(proposed);
        assert_eq!(record.title, "ADR-0067: Words");
        assert!(record.is_proposed);
        assert_eq!(record.short, "A few words of it.");

        // What a record says of another one is not its own status.
        let accepted = "# T\n\n- Status: Accepted\n\n## Decision\n\nWe do **this**.\n\n\
                        - Status: Proposed\n";
        let record = Record::read(accepted);
        assert!(!record.is_proposed);
        assert_eq!(record.short, "We do this.");
        assert_eq!(Record::read(""), Record::default());
    }

    #[test]
    fn a_record_says_it_waits_in_several_ways() {
        for (status, expected) in [
            ("- Status: Proposed\n", true),
            ("Status: Proposed, would replace ADR-0003\n", true),
            ("**Status:** Proposed.\n", true),
            ("Date: 2026-12-31\n\n## Status\n\nProposed\n", true),
            ("## Status\n\nProposed (2026-12-31)\n\n## Context\n", true),
            ("## Status\n\nAccepted\n\n## Context\n\nProposed\n", false),
            ("- Status: Proposed in May, accepted in June\n", false),
            ("- Status: Accepted\n\n## Status\n\nProposed\n", false),
            ("- Status: Not proposed yet\n", false),
            ("## Status\n", false),
        ] {
            let record = Record::read(&format!("# T\n\n{status}"));
            assert_eq!(record.is_proposed, expected, "{status}");
        }
        let front = "---\nstatus: proposed\n---\n\n# T\n\n## Context\n";
        assert!(Record::read(front).is_proposed);
    }

    #[test]
    fn a_record_has_a_number() {
        assert_eq!(record_number("0067-words.md"), Some(67));
        for other in [
            "template.md",
            "README.md",
            "0067.md",
            "67-words.md",
            "0067-words.txt",
        ] {
            assert_eq!(record_number(other), None, "{other}");
        }
    }
}
