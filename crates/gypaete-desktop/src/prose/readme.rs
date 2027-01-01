//! The README of a repository, whose Markdown was written for a web page:
//! it has HTML around its titles, pictures and badges. Those are left out
//! before it is cut into blocks, as nothing here draws them.

use std::collections::HashMap;

use super::{Block, fence, is_address, parse};

/// The endings of the names of what is Markdown.
const MARKDOWN: [&str; 2] = [".md", ".markdown"];

/// Cuts a README into its blocks. One that is not Markdown is shown as it
/// was written.
pub(crate) fn readme(name: &str, text: &str) -> Vec<Block> {
    let name = name.to_ascii_lowercase();
    if MARKDOWN.iter().any(|ending| name.ends_with(ending)) {
        parse(&without_html(text))
    } else if text.trim().is_empty() {
        Vec::new()
    } else {
        vec![Block::Code(text.trim_end().to_owned())]
    }
}

/// What a line starts in the middle of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    Text,
    Tag,
    Comment,
}

/// The text without its HTML, its pictures and the addresses it has aside,
/// each of which is put where it is used. What is in code stays.
fn without_html(text: &str) -> String {
    let addresses = addresses(text);
    let mut out: Vec<String> = Vec::new();
    let mut inside = Inside::Text;
    let mut code: Option<&'static str> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(mark) = code {
            if trimmed.starts_with(mark) {
                code = None;
            }
            out.push(line.to_owned());
            continue;
        }
        if inside == Inside::Text {
            if let Some(mark) = fence(trimmed) {
                code = Some(mark);
                out.push(line.to_owned());
                continue;
            }
            if address_aside(trimmed).is_some() {
                continue;
            }
            // A title can be underlined rather than marked.
            let under = trimmed.len() >= 3 && trimmed.bytes().all(|byte| byte == b'=');
            if under
                && let Some(title) = out.last_mut()
                && !title.trim().is_empty()
            {
                title.insert_str(0, "# ");
                continue;
            }
        }
        let cleaned = clean(line, &mut inside, &addresses);
        // What was left out leaves one empty line, which ends a paragraph.
        if !cleaned.trim().is_empty() {
            out.push(cleaned);
        } else if out.last().is_some_and(|last| !last.is_empty()) {
            out.push(String::new());
        }
    }
    out.join("\n")
}

/// The addresses that are given aside, as `[name]: address`, by their name.
fn addresses(text: &str) -> HashMap<String, &str> {
    text.lines()
        .filter_map(|line| address_aside(line.trim()))
        .collect()
}

fn address_aside(line: &str) -> Option<(String, &str)> {
    let (name, address) = line.strip_prefix('[')?.split_once("]:")?;
    let address = address.split_whitespace().next()?;
    (!name.is_empty() && !name.contains(['[', ']'])).then(|| (name.to_lowercase(), address))
}

fn clean(line: &str, inside: &mut Inside, addresses: &HashMap<String, &str>) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        match *inside {
            Inside::Comment => match rest.find("-->") {
                Some(end) => {
                    rest = &rest[end + 3..];
                    *inside = Inside::Text;
                }
                None => return out,
            },
            Inside::Tag => match rest.find('>') {
                Some(end) => {
                    rest = &rest[end + 1..];
                    *inside = Inside::Text;
                }
                None => return out,
            },
            Inside::Text => {
                let taken = match first {
                    '\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
                    // Code, up to as many marks as it starts with.
                    '`' => {
                        let ticks = rest.len() - rest.trim_start_matches('`').len();
                        let end = rest[ticks..].find(&rest[..ticks]);
                        end.map_or(ticks, |end| ticks * 2 + end)
                    }
                    '<' if rest.starts_with("<!--") => {
                        *inside = Inside::Comment;
                        rest = &rest[4..];
                        continue;
                    }
                    '<' => {
                        if let Some(address) = rest[1..].split('>').next()
                            && is_address(address)
                            && rest.len() > address.len() + 1
                        {
                            out.push_str(address);
                            rest = &rest[address.len() + 2..];
                            continue;
                        }
                        if let Some(tag) = tag(rest) {
                            // What it says of the text that Markdown has a
                            // mark for.
                            if out.trim().is_empty() {
                                out.push_str(&mark_of(tag));
                            }
                            *inside = Inside::Tag;
                            continue;
                        }
                        1
                    }
                    '!' | '[' => {
                        if let Some(length) = picture(rest) {
                            rest = &rest[length..];
                            continue;
                        }
                        if let Some((words, address, length)) = link_aside(rest, addresses) {
                            out.push_str(&format!("[{words}]({address})"));
                            rest = &rest[length..];
                            continue;
                        }
                        1
                    }
                    '&' => {
                        let known = [
                            ("&nbsp;", " "),
                            ("&amp;", "&"),
                            ("&lt;", "<"),
                            ("&gt;", ">"),
                            ("&quot;", "\""),
                        ];
                        let found = known.iter().find(|(name, _)| rest.starts_with(name));
                        if let Some((name, character)) = found {
                            out.push_str(character);
                            rest = &rest[name.len()..];
                            continue;
                        }
                        1
                    }
                    other => other.len_utf8(),
                };
                out.push_str(&rest[..taken]);
                rest = &rest[taken..];
            }
        }
    }
    out
}

/// The name of the tag a text starts with, with its `/` if it closes one.
fn tag(text: &str) -> Option<&str> {
    let after = text.strip_prefix('<')?;
    let name = after.strip_prefix('/').unwrap_or(after);
    let length = name
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    let ends = name[length..].chars().next();
    let is_one = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && ends.is_none_or(|end| end.is_whitespace() || matches!(end, '>' | '/'));
    is_one.then(|| &after[..after.len() - name.len() + length])
}

fn mark_of(tag: &str) -> String {
    match tag.to_ascii_lowercase().as_str() {
        "li" => "- ".to_owned(),
        title => match title.strip_prefix('h').and_then(|level| level.parse().ok()) {
            Some(level @ 1..=6) => format!("{} ", "#".repeat(level)),
            _ => String::new(),
        },
    }
}

/// How long the picture is that a text starts with, or the link that has
/// nothing but pictures in it.
fn picture(text: &str) -> Option<usize> {
    if let Some(after) = text.strip_prefix("![") {
        let words = after.find(']')?;
        return Some(2 + words + 1 + target(&after[words + 1..])?);
    }
    let mut at = 1;
    if !text.starts_with("[![") {
        return None;
    }
    while text[at..].starts_with("![") {
        at += picture(&text[at..])?;
        at += text[at..].len() - text[at..].trim_start().len();
    }
    let after = text[at..].strip_prefix(']')?;
    Some(at + 1 + target(after).unwrap_or(0))
}

/// How long what follows the words of a link is: its address, or the name
/// of one that is given aside.
fn target(text: &str) -> Option<usize> {
    let end = match text.chars().next()? {
        '(' => ')',
        '[' => ']',
        _ => return None,
    };
    Some(text.find(end)? + 1)
}

/// The link a text starts with whose address is given aside: its words, its
/// address and how long it is.
fn link_aside<'a>(
    text: &'a str,
    addresses: &HashMap<String, &'a str>,
) -> Option<(&'a str, &'a str, usize)> {
    let end = text.strip_prefix('[')?.find(']')? + 1;
    let words = &text[1..end];
    let after = &text[end + 1..];
    if after.starts_with('(') {
        return None;
    }
    let (name, length) = match after
        .strip_prefix('[')
        .and_then(|name| name.split_once(']'))
    {
        Some(("", _)) => (words, end + 3),
        Some((name, _)) => (name, end + 3 + name.len()),
        None => (words, end + 1),
    };
    let address = addresses.get(&name.to_lowercase())?;
    Some((words, address, length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_written_for_a_web_page_is_left_out() {
        let text = "\
<!-- a comment
on two lines -->
<h1 align=\"center\">Gypaete</h1>
<p align=\"center\">
  <img
    src=\"docs/window.png\"
    alt=\"The window\">
</p>

[![CI](https://ci.example/badge.svg)](https://ci.example) ![Rust][rust]
A cockpit, by `<b>` and Vec<T>,&nbsp;see [the guide][guide] and [Rust].
1 < 2 <https://example.org/a>

Install
=======

```html
<p>kept</p> ![kept](as.it.is)
```

[guide]: https://example.org/guide \"Title\"
[rust]: https://rust.example
";
        assert_eq!(
            without_html(text).trim(),
            "\
# Gypaete

A cockpit, by `<b>` and Vec, see [the guide](https://example.org/guide) and \
[Rust](https://rust.example).
1 < 2 https://example.org/a

# Install

```html
<p>kept</p> ![kept](as.it.is)
```"
        );
    }

    #[test]
    fn what_ends_nowhere_does_no_harm() {
        for text in [
            "<",
            "a <b",
            "![",
            "![a",
            "![a](b",
            "[![a](b)",
            "[![a](b)](c",
            "[a][",
            "[a",
            "`a",
            "\\",
            "&",
            "<!--",
            "[]: x",
            "é<é",
            "!é",
            "[é][é]",
        ] {
            // Whatever is made of it.
            let _ = readme("README.md", text);
        }
        assert_eq!(without_html("[a] and [b](c)"), "[a] and [b](c)");
    }

    #[test]
    fn one_that_is_not_markdown_is_shown_as_it_was_written() {
        let text = "Title\n=====\n  one <two>\n";
        let expected = Block::Code("Title\n=====\n  one <two>".to_owned());
        assert_eq!(readme("README.rst", text), [expected]);
        assert_eq!(readme("README", "\n"), []);
    }
}
