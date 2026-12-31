//! What a tag starts once it is online, as the files of the forge say it.
//!
//! They are read as far as is needed for that, and no further. That nothing
//! starts is said only of what was understood to the end: all that is
//! written in a way that is not known here can start, and is said to.

use super::committed::Committed;
use super::look::Found;

/// The most of a workflow that is read, and how many of them.
const WORKFLOW_BYTES: usize = 256 << 10;
const WORKFLOWS: usize = 50;

const FOLDER: &str = ".github/workflows";

/// Where other services are told what to start, which is not read here.
const OTHERS: [&str; 18] = [
    ".gitlab-ci.yml",
    ".forgejo",
    ".gitea",
    ".circleci",
    ".woodpecker",
    ".woodpecker.yml",
    ".woodpecker.yaml",
    ".drone.yml",
    ".travis.yml",
    ".cirrus.yml",
    ".buildkite",
    ".builds",
    ".build.yml",
    ".appveyor.yml",
    "appveyor.yml",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    "Jenkinsfile",
];

/// The events of GitHub that a tag that is sent does not cause.
const NOT_BY_A_TAG: [&str; 24] = [
    "branch_protection_rule",
    "delete",
    "discussion",
    "discussion_comment",
    "fork",
    "gollum",
    "issue_comment",
    "issues",
    "label",
    "merge_group",
    "milestone",
    "page_build",
    "public",
    "pull_request",
    "pull_request_review",
    "pull_request_review_comment",
    "pull_request_target",
    "registry_package",
    "release",
    "repository_dispatch",
    "schedule",
    "watch",
    "workflow_call",
    "workflow_dispatch",
];

/// Whether something starts for a tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Starts {
    No,
    /// It is written in a way that is not read here.
    Maybe,
    Yes,
}

/// The files of a commit that start something for a tag of this name that
/// leads to it, and those that could.
pub(super) fn started(of: Committed<'_>, tag: &str) -> Vec<(String, Starts)> {
    let mut started: Vec<(String, Starts)> = Vec::new();
    let is_workflow = |name: &String| {
        let end = name.rsplit_once('.').map(|(_, end)| end);
        matches!(end, Some("yml" | "yaml"))
    };
    match of.names(FOLDER) {
        Found::There(mut workflows) => {
            workflows.retain(is_workflow);
            let read = &workflows[..workflows.len().min(WORKFLOWS)];
            let read: Vec<&str> = read.iter().map(String::as_str).collect();
            let texts = match of.texts(FOLDER, &read, WORKFLOW_BYTES) {
                Found::There(texts) => texts,
                _ => Vec::new(),
            };
            let mut texts = texts.into_iter();
            for name in workflows {
                // One that was not read, too large, or too many: it could.
                let starts = match texts.next() {
                    Some(Found::There(text)) => starts(&text, tag),
                    _ => Starts::Maybe,
                };
                started.push((name, starts));
            }
        }
        Found::NotThere => {}
        Found::CannotTell(_) => started.push((FOLDER.to_owned(), Starts::Maybe)),
    }
    match of.names("") {
        Found::There(names) => {
            let others = names.into_iter().filter(|it| OTHERS.contains(&it.as_str()));
            started.extend(others.map(|name| (name, Starts::Maybe)));
        }
        _ => started.push(("What is in the project".to_owned(), Starts::Maybe)),
    }
    started.retain(|(_, starts)| *starts != Starts::No);
    started
}

/// A line of a file, without its remark, and how far it is from the edge.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().filter_map(|line| {
        let content = line.trim_start_matches(' ');
        let depth = line.len() - content.len();
        // One within quotes would be cut: what is left has a quote that does
        // not end, and is not read.
        let content = content.split(" #").next().unwrap_or(content).trim_end();
        let is_said = !content.is_empty() && !content.starts_with('#');
        is_said.then_some((depth, content))
    })
}

/// A word that means what it says: within quotes, without any that is
/// written by a sign, or without them, with nothing that has a meaning of its
/// own, as `*name`, `&name` and `!!str` have.
fn word(text: &str) -> Option<&str> {
    let text = text.trim();
    for quote in ['"', '\''] {
        if let Some(rest) = text.strip_prefix(quote) {
            let within = rest.strip_suffix(quote)?;
            return (!within.contains([quote, '\\'])).then_some(within);
        }
    }
    let starts = |first: char| first.is_ascii_alphanumeric() || "_./".contains(first);
    let goes_on = |one: char| one.is_ascii_alphanumeric() || "_./-+*?".contains(one);
    (text.starts_with(starts) && text.chars().all(goes_on)).then_some(text)
}

/// `name: value`, where the value can be nothing.
fn pair(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line
        .split_once(": ")
        .or_else(|| Some((line.strip_suffix(':')?, "")))?;
    Some((word(name)?, value.trim()))
}

/// What is in `[a, b]`, if it is written so on one line, or the one word that
/// is there instead.
fn listed(value: &str) -> Option<Vec<&str>> {
    let Some(within) = value.strip_prefix('[') else {
        return word(value).map(|one| vec![one]);
    };
    let within = within.strip_suffix(']')?.trim();
    if within.is_empty() {
        return Some(Vec::new());
    }
    // The last one can have a comma after it.
    let within = within.strip_suffix(',').unwrap_or(within);
    within.split(',').map(word).collect()
}

/// The words of a list, after what it is of: on the same line, or one on
/// each of the lines under it, which are `block`.
fn words<'a>(value: &'a str, block: &[(usize, &'a str)]) -> Option<Vec<&'a str>> {
    if !value.is_empty() {
        // What is under it would go on with it.
        return block.is_empty().then(|| listed(value)).flatten();
    }
    let depth = block.first()?.0;
    let one = |(other, line): &(usize, &'a str)| match *other == depth {
        true => word(line.strip_prefix("- ")?),
        false => None,
    };
    block.iter().map(one).collect()
}

/// What is under a line: those after it that are further from the edge, and
/// the entries of a list, which can be as far.
fn under<'a, 'b>(lines: &'b [(usize, &'a str)], at: usize) -> &'b [(usize, &'a str)] {
    let depth = lines[at].0;
    let rest = &lines[at + 1..];
    let is_apart = |(other, line): &(usize, &str)| {
        *other < depth || *other == depth && !(line.starts_with("- ") || *line == "-")
    };
    let end = rest.iter().position(is_apart).unwrap_or(rest.len());
    &rest[..end]
}

fn starts(text: &str, tag: &str) -> Starts {
    // A file that is read as YAML has more ends of a line than these.
    let has_others = |one: char| matches!(one, '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\t');
    let text = text.replace("\r\n", "\n");
    if text.contains(has_others) {
        return Starts::Maybe;
    }
    let lines: Vec<(usize, &str)> = lines(&text).collect();
    let is_on = |(depth, line): &(usize, &str)| {
        *depth == 0 && pair(line).is_some_and(|(name, _)| name == "on" || name == "true")
    };
    let mut found = (0..lines.len()).filter(|at| is_on(&lines[*at]));
    let (Some(on), None) = (found.next(), found.next()) else {
        // Not one that the forge would read either, or not as is known here.
        return Starts::Maybe;
    };
    let value = pair(lines[on].1).map_or("", |(_, value)| value);
    let events = under(&lines, on);
    let is_list = events
        .first()
        .is_some_and(|(_, line)| line.starts_with('-'));
    if !value.is_empty() || is_list {
        let by_event = |event: &&str| match *event {
            "push" | "create" => Starts::Yes,
            event if NOT_BY_A_TAG.contains(&event) => Starts::No,
            _ => Starts::Maybe,
        };
        let all = words(value, events);
        return all.map_or(Starts::Maybe, |all| {
            all.iter().map(by_event).max().unwrap_or(Starts::Maybe)
        });
    }
    let Some(depth) = events.first().map(|(depth, _)| *depth) else {
        return Starts::Maybe;
    };
    let mut starts = Starts::No;
    for (at, (other, line)) in events.iter().enumerate() {
        if *other > depth {
            continue;
        }
        let within = under(events, at);
        let here = match pair(line) {
            _ if *other < depth => Starts::Maybe,
            Some(("create", "")) if within.is_empty() => Starts::Yes,
            Some(("push", "")) => by_push(within, tag),
            Some((event, _)) if NOT_BY_A_TAG.contains(&event) => Starts::No,
            _ => Starts::Maybe,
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
    let mut seen: Vec<&str> = Vec::new();
    let mut by_tags = None;
    for (at, (other, line)) in filters.iter().enumerate() {
        if *other > depth || line.starts_with('-') && at > 0 {
            continue;
        }
        let Some((filter, value)) = pair(line).filter(|_| *other == depth) else {
            return Starts::Maybe;
        };
        if seen.contains(&filter) {
            return Starts::Maybe;
        }
        seen.push(filter);
        let Some(patterns) = words(value, under(filters, at)) else {
            return Starts::Maybe;
        };
        match filter {
            "tags" => by_tags = Some(lets_through(&patterns, tag)),
            "branches" | "branches-ignore" | "paths" | "paths-ignore" => {}
            _ => return Starts::Maybe,
        }
    }
    // With branches and no word of tags, those start nothing. The paths are
    // not looked at for a tag.
    let is_about_branches = || seen.iter().any(|filter| filter.starts_with("branches"));
    match by_tags {
        Some(starts) => starts,
        None if is_about_branches() => Starts::No,
        None => Starts::Yes,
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
        let cases: [(&str, Starts); 32] = [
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
            ("on: [push, pull_request,]\r\njobs:\r\n", Starts::Yes),
            ("on:\n- release\n- push\njobs:\n", Starts::Yes),
            ("on:\n  push:\n    paths: ['src/**']\n", Starts::Yes),
            // Another way to write it is not one that starts nothing.
            ("on: [\n  push,\n  pull_request\n]\n", Starts::Maybe),
            ("on: [pull_request,\n     push]\n", Starts::Maybe),
            ("on: &events [push]\n", Starts::Maybe),
            ("on: !!str push\n", Starts::Maybe),
            ("on: \"pu\\x73h\"\n", Starts::Maybe),
            ("on:\n  [push, pull_request]\n", Starts::Maybe),
            ("on:\n  &e push:\n", Starts::Maybe),
            ("on:\n  push: &p\n    tags: ['x']\n", Starts::Maybe),
            ("on:\n  <<: *x\n", Starts::Maybe),
            ("on:\n  ? push\n", Starts::Maybe),
            ("on:\n  release:\non: push\n", Starts::Maybe),
            ("# a\ron: push\non: release\n", Starts::Maybe),
            ("on:\n  workflow_run:\n    workflows: [a]\n", Starts::Maybe),
            ("on:\n  pull_request:\n push:\n", Starts::Maybe),
            (
                "on:\n  push:\n    branches: [main]\n    tags: [\n      'v*' ]\n",
                Starts::Maybe,
            ),
            (
                "on:\n  push:\n    tags: ['x']\n    tags: ['v*']\n",
                Starts::Maybe,
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(starts(text, "v0.3.0"), expected, "{text}");
        }
    }
}
