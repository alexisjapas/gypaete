//! What the owner of a project has to try of a topic that is in trial, as its
//! file says it: under `## To try`, a heading for each, then what to open,
//! what to do and what is to be seen.

use std::ops::Range;

/// The heading that what there is to try is under.
const HEADING: &str = "To try";

/// What the lines of one start with, in the order they are written.
const DETAILS: [&str; 3] = ["Open", "Do", "Expect"];

/// One thing to try.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Try {
    /// In a few words.
    pub title: String,
    /// What to open, or to have, before. Can be empty.
    pub open: String,
    /// What to do.
    pub act: String,
    /// What happens when it works.
    pub expect: String,
}

/// Where what there is to try is in a file. The lines are counted from 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tries {
    pub(crate) list: Vec<Try>,
    /// The lines of each, with the empty ones that follow.
    pub(crate) lines: Vec<Range<usize>>,
    /// The lines under which they are, with their heading.
    pub(crate) section: Option<Range<usize>>,
}

impl Try {
    fn detail(&mut self, nth: usize) -> &mut String {
        match nth {
            0 => &mut self.open,
            1 => &mut self.act,
            _ => &mut self.expect,
        }
    }

    /// Takes in a line that is under its title. What has no name is what to
    /// do, until a name was read.
    fn take(&mut self, line: &str, on: &mut usize) {
        let line = line.trim();
        let item = ["- ", "* ", "+ "]
            .iter()
            .find_map(|mark| line.strip_prefix(mark));
        let named = item.unwrap_or(line).split_once(':');
        let named = named.and_then(|(name, value)| {
            let name = name.trim().trim_matches('*').trim();
            let nth = DETAILS
                .iter()
                .position(|it| it.eq_ignore_ascii_case(name))?;
            Some((nth, value.trim_start_matches('*').trim()))
        });
        let words = match named {
            Some((nth, value)) => {
                *on = nth;
                value
            }
            None => line,
        };
        let to = self.detail(*on);
        if !to.is_empty() && !words.is_empty() {
            to.push(' ');
        }
        to.push_str(words);
    }

    /// What is missing for somebody else to try it.
    pub(crate) fn lacks(&self) -> Option<&'static str> {
        if self.title.is_empty() {
            Some("this has no title: a few words that say what is tried")
        } else if self.act.is_empty() {
            Some("this does not say what to do: a line `- Do: ...` is expected under its title")
        } else if self.expect.is_empty() {
            Some(
                "this does not say what happens when it works: a line `- Expect: ...` is \
                 expected under its title",
            )
        } else {
            None
        }
    }

    /// The lines it is written as.
    pub(crate) fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!("### {}", in_one_line(&self.title)), String::new()];
        for (name, detail) in DETAILS.iter().zip([&self.open, &self.act, &self.expect]) {
            let detail = in_one_line(detail);
            if !detail.is_empty() {
                lines.push(format!("- {name}: {detail}"));
            }
        }
        lines
    }
}

/// Reads what there is to try from the lines of a file, given its headings:
/// the line of each, how deep it is and its words.
pub(crate) fn read(lines: &[&str], headings: &[(usize, usize, &str)]) -> Tries {
    let mut tries = Tries::default();
    let is_it = |(_, depth, words): &&(usize, usize, &str)| {
        *depth == 2 && words.eq_ignore_ascii_case(HEADING)
    };
    let Some((start, ..)) = headings.iter().find(is_it).copied() else {
        return tries;
    };
    let after = || headings.iter().filter(|(at, ..)| *at > start);
    let end = after().find(|(_, depth, _)| *depth <= 2);
    let end = end.map_or(lines.len(), |(at, ..)| *at);
    let titles: Vec<_> = after()
        .filter(|(at, depth, _)| *at < end && *depth == 3)
        .collect();
    for (nth, (at, _, title)) in titles.iter().enumerate() {
        let until = titles.get(nth + 1).map_or(end, |(next, ..)| *next);
        let mut one = Try {
            title: (*title).to_owned(),
            ..Try::default()
        };
        let mut on = 1;
        for line in &lines[at + 1..until] {
            one.take(line, &mut on);
        }
        tries.list.push(one);
        tries.lines.push(*at..until);
    }
    tries.section = Some(start..end);
    tries
}

/// The heading they are written under, where there is none yet.
pub(crate) fn heading() -> String {
    format!("## {HEADING}")
}

pub(crate) fn in_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
