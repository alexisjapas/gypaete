//! What a tag starts once it is online, as the files of the forge say it.
//!
//! They are read as far as is needed for that, and no further: what is
//! written in a way that is not known here can start, and is said to.

use super::look::{Found, Root};

/// The most of a workflow that is read, and how many of them.
const WORKFLOW_BYTES: usize = 256 << 10;
const WORKFLOWS: usize = 50;

pub(super) const FOLDER: &str = ".github/workflows";
const GITLAB: &str = ".gitlab-ci.yml";

/// Whether something starts for a tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Starts {
    No,
    /// It is written in a way that is not read here.
    Maybe,
    Yes,
}

/// The files that start something for a tag of this name, among
/// `workflows`, and those that could.
pub(super) fn started(root: &Root, workflows: &[String], tag: &str) -> Vec<(String, Starts)> {
    let mut started: Vec<(String, Starts)> = Vec::new();
    for name in workflows.iter().take(WORKFLOWS) {
        let starts = match root.text(&format!("{FOLDER}/{name}"), WORKFLOW_BYTES) {
            Found::There(text) => starts(&text, tag),
            Found::NotThere => Starts::No,
            Found::CannotTell(_) => Starts::Maybe,
        };
        started.push((name.clone(), starts));
    }
    if root.file(GITLAB).is_there() {
        started.push((GITLAB.to_owned(), Starts::Maybe));
    }
    started.retain(|(_, starts)| *starts != Starts::No);
    started
}

/// A line of a file, without its remark, and how far it is from the edge.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().filter_map(|line| {
        let content = line.trim_start();
        let depth = line.len() - content.len();
        // One within quotes is not a remark, and has no blank before it in
        // what is read here.
        let content = content.split(" #").next().unwrap_or(content).trim_end();
        let is_said = !content.is_empty() && !content.starts_with('#');
        is_said.then_some((depth, content))
    })
}

fn unquoted(text: &str) -> &str {
    let text = text.trim();
    for quote in ['"', '\''] {
        let within = text
            .strip_prefix(quote)
            .and_then(|it| it.strip_suffix(quote));
        if let Some(within) = within {
            return within;
        }
    }
    text
}

/// `name: value`, where the value can be nothing.
fn pair(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line
        .split_once(": ")
        .or_else(|| Some((line.strip_suffix(':')?, "")))?;
    Some((unquoted(name), value.trim()))
}

/// What is in `[a, b]`, if it is written so on one line.
fn listed(value: &str) -> Option<Vec<&str>> {
    let within = value.strip_prefix('[')?.strip_suffix(']')?;
    // With braces it is something else than a list of words.
    (!within.contains('{')).then(|| {
        within
            .split(',')
            .map(unquoted)
            .filter(|one| !one.is_empty())
            .collect()
    })
}

fn starts(text: &str, tag: &str) -> Starts {
    let lines: Vec<(usize, &str)> = lines(text).collect();
    let block = |at: usize| -> &[(usize, &str)] {
        let depth = lines[at].0;
        let rest = &lines[at + 1..];
        // A list can be as far from the edge as what it is of.
        let end = rest
            .iter()
            .position(|(other, line)| *other < depth || *other == depth && !line.starts_with('-'));
        &rest[..end.unwrap_or(rest.len())]
    };
    let on = lines.iter().position(|(depth, line)| {
        *depth == 0 && pair(line).is_some_and(|(name, _)| name == "on" || name == "true")
    });
    let Some(on) = on else {
        // Not one that the forge would read either, or not as is known here.
        return Starts::Maybe;
    };
    let is_for_any = |event: &str| event == "push" || event == "create";
    let value = pair(lines[on].1).map_or("", |(_, value)| value);
    if !value.is_empty() {
        let events = listed(value).unwrap_or_else(|| vec![unquoted(value)]);
        return match events.iter().any(|event| is_for_any(event)) {
            true => Starts::Yes,
            false if value.contains('{') => Starts::Maybe,
            false => Starts::No,
        };
    }
    let events = block(on);
    let Some(depth) = events.first().map(|(depth, _)| *depth) else {
        return Starts::Maybe;
    };
    let mut starts = Starts::No;
    for (at, (_, line)) in events.iter().enumerate().filter(|(_, it)| it.0 == depth) {
        if let Some(event) = line.strip_prefix("- ") {
            if is_for_any(unquoted(event)) {
                return Starts::Yes;
            }
            continue;
        }
        let Some((event, value)) = pair(line) else {
            starts = starts.max(Starts::Maybe);
            continue;
        };
        let here = match event {
            "create" => Starts::Yes,
            "push" if !value.is_empty() => Starts::Maybe,
            "push" => by_push(block(on + 1 + at), tag),
            _ => Starts::No,
        };
        starts = starts.max(here);
    }
    starts
}

/// Whether what is under `push:` lets a tag through.
fn by_push(filters: &[(usize, &str)], tag: &str) -> Starts {
    let Some(depth) = filters.first().map(|(depth, _)| *depth) else {
        // Every push, those of tags with them.
        return Starts::Yes;
    };
    let mut is_about_branches = false;
    for (at, (_, line)) in filters.iter().enumerate().filter(|(_, it)| it.0 == depth) {
        match pair(line) {
            Some(("tags", "")) => {
                let within = filters[at + 1..].iter();
                let patterns: Option<Vec<&str>> = within
                    .take_while(|(other, line)| *other > depth || line.starts_with('-'))
                    .map(|(_, line)| line.strip_prefix("- ").map(unquoted))
                    .collect();
                return patterns.map_or(Starts::Maybe, |patterns| lets_through(&patterns, tag));
            }
            Some(("tags", value)) => {
                return listed(value).map_or(Starts::Maybe, |all| lets_through(&all, tag));
            }
            Some(("tags-ignore", _)) => return Starts::Maybe,
            Some(("branches" | "branches-ignore", _)) => is_about_branches = true,
            _ => {}
        }
    }
    // With branches and no word of tags, those start nothing.
    if is_about_branches {
        Starts::No
    } else {
        Starts::Yes
    }
}

/// Whether a list of patterns has a name: the last one that it goes with is
/// the one that counts, and `!` takes out.
fn lets_through(patterns: &[&str], tag: &str) -> Starts {
    let mut lets = Starts::No;
    for pattern in patterns {
        let (takes_out, pattern) = match pattern.strip_prefix('!') {
            Some(pattern) => (true, pattern),
            None => (false, *pattern),
        };
        match goes_with(pattern, tag) {
            None => return Starts::Maybe,
            Some(true) if takes_out => lets = Starts::No,
            Some(true) => lets = Starts::Yes,
            Some(false) => {}
        }
    }
    lets
}

/// One part of a pattern, and how many times it can be there.
#[derive(Clone, Debug)]
enum One {
    This(char),
    /// `[0-9a]`
    Among(Vec<(char, char)>),
    /// `*`: any but `/`, any number of times.
    Many,
    /// `**`
    Any,
}

/// Whether a name goes with a pattern of GitHub: `*`, `**`, `[0-9]`, and `?`
/// and `+` after what they are about. `None` for one that is not known.
fn goes_with(pattern: &str, name: &str) -> Option<bool> {
    let mut parts: Vec<(One, bool, bool)> = Vec::new();
    let mut rest = pattern.chars().peekable();
    while let Some(next) = rest.next() {
        let one = match next {
            '*' if rest.peek() == Some(&'*') => {
                rest.next();
                One::Any
            }
            '*' => One::Many,
            '?' | '+' => {
                let (_, optional, repeated) = parts.last_mut()?;
                if next == '?' {
                    *optional = true;
                } else {
                    *repeated = true;
                }
                continue;
            }
            '[' => {
                let mut ranges = Vec::new();
                loop {
                    let from = rest.next()?;
                    if from == ']' {
                        break;
                    }
                    let to = if rest.peek() == Some(&'-') {
                        rest.next();
                        rest.next()?
                    } else {
                        from
                    };
                    ranges.push((from, to));
                }
                One::Among(ranges)
            }
            '\\' => One::This(rest.next()?),
            other => One::This(other),
        };
        parts.push((one, false, false));
    }
    let name: Vec<char> = name.chars().collect();
    // Where in the name one can be, from what was read of the pattern.
    let mut places = vec![false; name.len() + 1];
    places[0] = true;
    for (one, optional, repeated) in parts {
        let takes = |character: char| match &one {
            One::This(this) => character == *this,
            One::Among(ranges) => {
                let mut ranges = ranges.iter();
                ranges.any(|(from, to)| (*from..=*to).contains(&character))
            }
            One::Many => character != '/',
            One::Any => true,
        };
        let is_many = matches!(one, One::Many | One::Any);
        let stays = is_many || optional;
        let goes_on = is_many || repeated;
        let mut next = vec![false; name.len() + 1];
        for at in 0..=name.len() {
            let from_before = at > 0 && takes(name[at - 1]);
            next[at] =
                stays && places[at] || from_before && (places[at - 1] || goes_on && next[at - 1]);
        }
        places = next;
    }
    Some(places[name.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_goes_with_the_names_the_forge_says() {
        for (pattern, name, expected) in [
            ("v*", "v0.3.0", true),
            ("v*", "app/v0.3.0", false),
            ("**", "app/v0.3.0", true),
            ("v[0-9]+.[0-9]+.[0-9]+", "v10.2.33", true),
            ("v[0-9]+.[0-9]+.[0-9]+", "v1.2.3-rc.1", false),
            ("v1.?2", "v12", true),
            ("v1.2.3", "v1.2.3", true),
            ("v1.2.3", "v1x2.3", false),
        ] {
            assert_eq!(goes_with(pattern, name), Some(expected), "{pattern} {name}");
        }
        assert_eq!(goes_with("v[0-9", "v1"), None);
        assert_eq!(goes_with("+", "v1"), None);
        assert_eq!(lets_through(&["v*", "!v*-rc*"], "v1.0-rc1"), Starts::No);
        assert_eq!(lets_through(&["v*", "!v*-rc*"], "v1.0"), Starts::Yes);
    }

    #[test]
    fn what_a_workflow_starts_for_is_read() {
        let cases: [(&str, Starts); 13] = [
            ("on: push\njobs:\n", Starts::Yes),
            ("on: [pull_request, workflow_dispatch]\n", Starts::No),
            ("on:\n  - push\n", Starts::Yes),
            ("on:\n  push:\n  pull_request:\n", Starts::Yes),
            (
                "# on: push\non:\n  push:\n    branches: [main]\n    paths:\n      - \"docs/**\"\n  \
                 workflow_dispatch:\njobs:\n  push:\n    tags: [\"**\"]\n",
                Starts::No,
            ),
            ("on:\n  push:\n    tags: [\"v*\"] # by hand\n", Starts::Yes),
            ("on:\n  push:\n    tags: ['app-*']\n", Starts::No),
            (
                "on:\n  push:\n    tags:\n      - \"v[0-9]+.[0-9]+.[0-9]+\"\n\ndefaults:\n",
                Starts::Yes,
            ),
            (
                "on:\n  push:\n    tags:\n    - 'x*'\n    branches:\n    - main\n",
                Starts::No,
            ),
            ("on:\n  push:\n    tags-ignore: ['x']\n", Starts::Maybe),
            ("on: {push: {tags: ['x']}}\n", Starts::Maybe),
            ("on:\n  workflow_call:\n", Starts::No),
            ("name: what\n", Starts::Maybe),
        ];
        for (text, expected) in cases {
            assert_eq!(starts(text, "v0.3.0"), expected, "{text}");
        }
    }
}
