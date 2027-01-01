//! What agents write for their user to read (ADR 0043 and 0049), laid out:
//! titles, paragraphs, lists, tables, code and links, as Markdown marks
//! them. It is what a question, a decision record or an explanation needs,
//! and no more: what is not understood is shown as it was written.

use std::ops::Range;

use gpui::{
    AnyElement, Div, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveText,
    SharedString, Stateful, StyledText, UnderlineStyle, div, prelude::*, relative,
};

use crate::theme::{Colors, TITLE_FONT};
use crate::zoom::{Px, px};

mod readme;
mod selection;

pub(crate) use readme::readme;
pub(crate) use selection::Selectable;
use selection::{BETWEEN_BLOCKS, BETWEEN_CELLS, BETWEEN_LINES};

/// A paragraph longer than this is shown as it was written: nobody reads
/// one, and looking for its marks takes as long as it is.
const LONGEST: usize = 20_000;
/// How many marks can be inside one another.
const DEEPEST: usize = 6;
/// What is before an item without a number.
const DOT: &str = "•";
const LIST_INDENT: Px = Px(18.);
const CODE_SIZE: Px = Px(12.5);

/// Text without its marks, and what they said of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) text: String,
    /// The parts that are not as the rest, one after the other.
    parts: Vec<(Range<usize>, Style)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Style {
    bold: bool,
    slanted: bool,
    code: bool,
    /// The address it leads to: only one a browser opens.
    link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    /// With its level, from 1.
    Title(usize, Words),
    Paragraph(Words),
    /// Of a list, with how many others it is inside of, and what is before
    /// it: a number, a dot, or nothing for its next paragraph.
    Item {
        depth: usize,
        sign: String,
        words: Words,
    },
    Quote(Words),
    /// Its first row is that of the titles of its columns, and all have as
    /// many cells.
    Table {
        aligns: Vec<Align>,
        rows: Vec<Vec<Words>>,
    },
    /// Kept as it is, with its lines. So is a table without the line under
    /// its titles.
    Code(String),
    Rule,
}

/// Where the text of a column of a table is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Words as they were typed, where nothing is a mark.
pub(crate) fn plain(text: &str) -> Words {
    Words {
        text: text.to_owned(),
        parts: Vec::new(),
    }
}

/// Cuts a text into its blocks.
pub(crate) fn parse(text: &str) -> Vec<Block> {
    let mut reading = Reading::default();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(fence) = fence(trimmed) {
            reading.end();
            let code: Vec<&str> = lines
                .by_ref()
                .take_while(|line| !line.trim().starts_with(fence))
                .collect();
            reading.blocks.push(Block::Code(code.join("\n")));
            continue;
        }
        reading.line(line);
    }
    reading.end();
    reading.blocks
}

/// Text that is on one line, such as a choice.
pub(crate) fn inline(text: &str) -> Words {
    Words::read(text)
}

fn fence(line: &str) -> Option<&'static str> {
    ["```", "~~~"]
        .into_iter()
        .find(|fence| line.starts_with(fence))
}

/// What the lines that were read are the start of.
#[derive(Default)]
struct Reading {
    blocks: Vec<Block>,
    /// The block that goes on with the next line, and its text so far.
    open: Option<(Open, String)>,
    /// How far the items of the list are from the left, one inside the other.
    /// Empty outside of a list.
    indents: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Paragraph,
    Item,
    Quote,
    Table,
}

impl Reading {
    fn end(&mut self) {
        let Some((open, text)) = self.open.take() else {
            return;
        };
        let depth = self.indents.len().saturating_sub(1);
        self.blocks.push(match open {
            Open::Paragraph => Block::Paragraph(Words::read(&text)),
            Open::Quote => Block::Quote(Words::read(&text)),
            Open::Table => table(&text).unwrap_or(Block::Code(text)),
            Open::Item => {
                let (sign, text) = text.split_once('\n').unwrap_or(("", &text));
                Block::Item {
                    depth,
                    sign: sign.to_owned(),
                    words: Words::read(text),
                }
            }
        });
    }

    fn start(&mut self, open: Open, text: &str) {
        self.end();
        if open != Open::Item {
            self.indents.clear();
        }
        self.open = Some((open, text.to_owned()));
    }

    fn line(&mut self, line: &str) {
        let trimmed = line.trim();
        let indent = line.len() - line.trim_start().len();
        if trimmed.is_empty() {
            self.end();
        } else if let Some((level, title)) = title(trimmed) {
            self.end();
            self.indents.clear();
            self.blocks.push(Block::Title(level, Words::read(title)));
        } else if is_rule(trimmed) {
            self.end();
            self.indents.clear();
            self.blocks.push(Block::Rule);
        } else if let Some((sign, text)) = item(trimmed) {
            self.end();
            while self.indents.last().is_some_and(|last| indent < *last) {
                self.indents.pop();
            }
            if self.indents.last().is_none_or(|last| indent > *last) {
                self.indents.push(indent);
            }
            self.start(Open::Item, &format!("{sign}\n{text}"));
        } else if let Some(quoted) = trimmed.strip_prefix('>') {
            self.go_on(Open::Quote, ' ', quoted.trim());
        } else if trimmed.starts_with('|') {
            self.go_on(Open::Table, '\n', trimmed);
        } else if let Some((Open::Paragraph | Open::Item, text)) = &mut self.open {
            text.push(' ');
            text.push_str(trimmed);
        } else if indent > 0 && !self.indents.is_empty() {
            // The next paragraph of an item.
            self.start(Open::Item, &format!("\n{trimmed}"));
        } else {
            self.start(Open::Paragraph, trimmed);
        }
    }

    fn go_on(&mut self, with: Open, between: char, more: &str) {
        match &mut self.open {
            Some((open, text)) if *open == with => {
                text.push(between);
                text.push_str(more);
            }
            _ => self.start(with, more),
        }
    }
}

fn title(line: &str) -> Option<(usize, &str)> {
    let title = line.trim_start_matches('#');
    let level = line.len() - title.len();
    let is_one = (1..=6).contains(&level) && title.starts_with(' ');
    is_one.then(|| (level, title.trim().trim_end_matches('#').trim_end()))
}

/// The table that these lines are, each of which starts with `|`, if the
/// second one says where the text of each column is.
fn table(text: &str) -> Option<Block> {
    let mut lines = text.lines().map(cells);
    let titles = lines.next()?;
    let aligns: Vec<Align> = lines
        .next()?
        .iter()
        .map(|cell| {
            let dashes = cell.trim_start_matches(':').trim_end_matches(':');
            if dashes.is_empty() || !dashes.bytes().all(|byte| byte == b'-') {
                return None;
            }
            Some(match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            })
        })
        .collect::<Option<_>>()?;
    if aligns.len() != titles.len() {
        return None;
    }
    let columns = aligns.len();
    let rows = std::iter::once(titles)
        .chain(lines)
        .map(|cells| {
            let mut row: Vec<Words> = cells.iter().map(|cell| Words::read(cell)).collect();
            row.resize_with(columns, Words::default);
            row
        })
        .collect();
    Some(Block::Table { aligns, rows })
}

/// The cells of a row of a table, without the bars between them. A bar in
/// code, or after `\`, is one of the text.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line
        .strip_suffix('|')
        .filter(|_| !line.ends_with("\\|"))
        .unwrap_or(line);
    let mut cells = Vec::new();
    let (mut start, mut in_code, mut escaped) = (0, false, false);
    for (at, character) in line.char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '`' => in_code = !in_code,
            '|' if !in_code => {
                cells.push(line[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    cells.push(line[start..].trim());
    cells
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3
        && ["-", "*", "_"]
            .iter()
            .any(|mark| line.replace(mark, "").is_empty())
}

/// What is before an item of a list, and the item.
fn item(line: &str) -> Option<(&str, &str)> {
    let (sign, text) = line.split_once(' ')?;
    if matches!(sign, "-" | "*" | "+" | "•") {
        return Some((DOT, text.trim_start()));
    }
    let number = sign.strip_suffix(['.', ')'])?;
    let is_number = (1..=3).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| (sign, text.trim_start()))
}

impl Words {
    fn read(marked: &str) -> Self {
        let mut words = Self::default();
        if marked.len() > LONGEST {
            marked.clone_into(&mut words.text);
        } else {
            words.take(marked, &Style::default(), 0);
        }
        words
    }

    fn push(&mut self, text: &str, style: &Style) {
        let start = self.text.len();
        self.text.push_str(text);
        if *style != Style::default() && !text.is_empty() {
            self.parts.push((start..self.text.len(), style.clone()));
        }
    }

    /// Takes in a part of the text, all of it in a style, but for what its
    /// marks say.
    fn take(&mut self, text: &str, style: &Style, depth: usize) {
        let mut plain = 0;
        let mut at = 0;
        while let Some(character) = text[at..].chars().next() {
            let before = text[..at].chars().next_back();
            let found = if depth < DEEPEST {
                part(&text[at..], before, style)
            } else {
                None
            };
            let Some(part) = found else {
                at += character.len_utf8();
                continue;
            };
            self.push(&text[plain..at], style);
            if part.is_text {
                self.push(part.text, &part.style);
            } else {
                self.take(part.text, &part.style, depth + 1);
            }
            at += part.length;
            plain = at;
        }
        self.push(&text[plain..], style);
    }
}

/// A part of a text that starts with a mark.
struct Part<'a> {
    text: &'a str,
    style: Style,
    /// There are no marks in it.
    is_text: bool,
    /// How long it is with its marks.
    length: usize,
}

/// The part that starts here, if a mark does: one whose end is there too.
fn part<'a>(text: &'a str, before: Option<char>, around: &Style) -> Option<Part<'a>> {
    let in_a_word = before.is_some_and(char::is_alphanumeric);
    let first = text.chars().next()?;
    match first {
        '\\' => {
            let escaped = text[1..].chars().next()?;
            escaped.is_ascii_punctuation().then(|| Part {
                text: &text[1..2],
                style: around.clone(),
                is_text: true,
                length: 2,
            })
        }
        '`' => {
            // As many at its end as at its start.
            let ticks = text.len() - text.trim_start_matches('`').len();
            let inside = &text[ticks..];
            let end = inside.find(&text[..ticks])?;
            let code = &inside[..end];
            let code = match code
                .strip_prefix(' ')
                .and_then(|code| code.strip_suffix(' '))
            {
                Some(code) if ticks > 1 => code,
                _ => code,
            };
            (!code.is_empty()).then(|| Part {
                text: code,
                style: Style {
                    code: true,
                    ..around.clone()
                },
                is_text: true,
                length: ticks * 2 + end,
            })
        }
        '*' | '_' => {
            if first == '_' && in_a_word {
                return None;
            }
            let double = text[1..].starts_with(first);
            let mark = &text[..if double { 2 } else { 1 }];
            let inside = enclosed(&text[mark.len()..], mark)?;
            let mut style = around.clone();
            if double {
                style.bold = true;
            } else {
                style.slanted = true;
            }
            Some(Part {
                text: inside,
                style,
                is_text: false,
                length: inside.len() + mark.len() * 2,
            })
        }
        '[' if around.link.is_none() => {
            let end = text.find("](")?;
            let after = &text[end + 2..];
            let closed = after.find(')')?;
            let words = &text[1..end];
            if words.is_empty() || words.contains('[') {
                return None;
            }
            Some(Part {
                text: words,
                style: Style {
                    // One to another file leads nowhere from here.
                    link: Some(after[..closed].to_owned()).filter(|link| is_address(link)),
                    ..around.clone()
                },
                is_text: false,
                length: end + 2 + closed + 1,
            })
        }
        'h' if !in_a_word && around.link.is_none() && is_address(text) => {
            let end = text
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|'))
                .unwrap_or(text.len());
            let address = text[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '\'']);
            // The parenthesis it is in is not its own.
            let address = match address.strip_suffix(')') {
                Some(address) if !address.contains('(') => address,
                _ => address,
            };
            Some(Part {
                text: address,
                style: Style {
                    link: Some(address.to_owned()),
                    ..around.clone()
                },
                is_text: true,
                length: address.len(),
            })
        }
        _ => None,
    }
}

/// What is between the start of a text and the mark that closes it.
fn enclosed<'a>(text: &'a str, mark: &str) -> Option<&'a str> {
    if text.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0;
    while let Some(found) = text[from..].find(mark) {
        let at = from + found;
        let after = &text[at + mark.len()..];
        let closes = at > 0
            && !text[..at].ends_with(char::is_whitespace)
            // Of a mark of two, not the first.
            && !after.starts_with(&mark[..1])
            && !(mark.starts_with('_') && after.starts_with(char::is_alphanumeric));
        if closes {
            return Some(&text[..at]);
        }
        from = at + mark.len();
        while text[from..].starts_with(&mark[..1]) {
            from += 1;
        }
    }
    None
}

fn is_address(text: &str) -> bool {
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    rest.is_some_and(|rest| rest.starts_with(char::is_alphanumeric))
}

// ------------------------------------------------------------------ Drawing

/// What prose is drawn with.
#[derive(Clone, Copy)]
pub(crate) struct Inks<'a> {
    pub(crate) colors: Colors,
    /// The font of terminals.
    pub(crate) code: &'a SharedString,
    /// Where what is drawn can be selected, and what is under the selection.
    pub(crate) selectable: Option<(&'a Selectable, Hsla)>,
}

/// Draws words, whose links open. `id` tells them from the others.
pub(crate) fn words(id: impl Into<ElementId>, words: &Words, inks: Inks<'_>) -> AnyElement {
    words_then(id, words, inks, BETWEEN_LINES)
}

/// The same, with what parts them from what comes next once they are
/// copied.
fn words_then(
    id: impl Into<ElementId>,
    words: &Words,
    inks: Inks<'_>,
    after: &'static str,
) -> AnyElement {
    let selected = inks
        .selectable
        .and_then(|(selectable, color)| Some((selectable.next_selected(words.text.len())?, color)));
    let code = words.parts.iter().filter(|(_, style)| style.code);
    let code = code.map(|(range, _)| (range.clone(), inks.code.clone()));
    let text = StyledText::new(words.text.clone())
        .with_highlights(highlights(words, selected, inks.colors))
        .with_font_family_overrides(code);
    if let Some((selectable, _)) = inks.selectable {
        selectable.add(words.text.clone(), text.layout().clone(), after);
    }
    let links: Vec<(Range<usize>, String)> = words
        .parts
        .iter()
        .filter_map(|(range, style)| Some((range.clone(), style.link.clone()?)))
        .collect();
    if links.is_empty() {
        return text.into_any_element();
    }
    let ranges = links.iter().map(|(range, _)| range.clone()).collect();
    InteractiveText::new(id, text)
        .on_click(ranges, move |link, _, cx| {
            if let Some((_, address)) = links.get(link) {
                cx.open_url(address);
            }
        })
        .into_any_element()
}

/// What the parts of words look like, with what is selected of them laid
/// over: one style for each stretch, one after the other.
fn highlights(
    words: &Words,
    selected: Option<(Range<usize>, Hsla)>,
    colors: Colors,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let styled = words.parts.iter().map(|(range, style)| {
        let highlight = HighlightStyle {
            font_weight: style.bold.then_some(FontWeight::BOLD),
            font_style: style.slanted.then_some(FontStyle::Italic),
            background_color: style.code.then(|| colors.line.opacity(0.45)),
            underline: style.link.is_some().then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(colors.dim),
                wavy: false,
            }),
            ..HighlightStyle::default()
        };
        (range.clone(), highlight)
    });
    let Some((selected, color)) = selected else {
        return styled.collect();
    };
    let mut cuts = vec![0, words.text.len(), selected.start, selected.end];
    let parts: Vec<_> = styled.collect();
    cuts.extend(parts.iter().flat_map(|(range, _)| [range.start, range.end]));
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|cut| cut[0]..cut[1])
        .filter_map(|stretch| {
            let part = parts
                .iter()
                .find(|(range, _)| range.contains(&stretch.start));
            let mut highlight = part.map(|(_, highlight)| *highlight).unwrap_or_default();
            if selected.contains(&stretch.start) {
                highlight.background_color = Some(color);
            }
            (highlight != HighlightStyle::default()).then_some((stretch, highlight))
        })
        .collect()
}

/// Draws a block, with the room it has under what comes before it. `index`
/// is its place among the others.
pub(crate) fn block(index: usize, block: &Block, inks: Inks<'_>) -> AnyElement {
    let colors = inks.colors;
    let first = index == 0;
    let above = |room: f32| if first { px(0.) } else { px(room) };
    let row = div().w_full();
    let words = |words: &Words, after| words_then(("prose", index), words, inks, after);
    match block {
        Block::Title(level, title) => {
            let title = words(title, BETWEEN_BLOCKS);
            let row = row.pt(above(14.));
            if *level <= 2 {
                row.font_family(TITLE_FONT)
                    .text_size(px(if *level == 1 { 20. } else { 17. }))
                    .child(title)
            } else {
                row.font_weight(FontWeight::BOLD).child(title)
            }
        }
        Block::Paragraph(paragraph) => row.pt(above(8.)).child(words(paragraph, BETWEEN_BLOCKS)),
        Block::Item {
            depth,
            sign,
            words: item,
        } => row
            .pt(above(3.))
            .pl(LIST_INDENT * *depth as f32)
            .flex()
            .child(
                div()
                    .flex_shrink_0()
                    .min_w(LIST_INDENT)
                    .pr(px(6.))
                    .text_color(colors.dim)
                    .map(|before| match sign.as_str() {
                        // That of the font is hardly seen.
                        DOT => before
                            .pt(px(8.))
                            .child(div().ml(px(4.)).size(px(4.)).rounded_full().bg(colors.dim)),
                        sign => before.child(SharedString::from(sign.to_owned())),
                    }),
            )
            .child(div().flex_1().min_w_0().child(words(item, BETWEEN_LINES))),
        Block::Quote(quote) => row.pt(above(8.)).child(
            div()
                .pl(px(12.))
                .border_l_2()
                .border_color(colors.line)
                .text_color(colors.dim)
                .child(words(quote, BETWEEN_BLOCKS)),
        ),
        Block::Table { aligns, rows } => row
            .pt(above(10.))
            .child(table_of(index, aligns, rows, inks)),
        Block::Code(code) => {
            // An empty line is as high as the others.
            let lines: Vec<&str> = code
                .lines()
                .map(|line| if line.is_empty() { " " } else { line })
                .collect();
            let code = Words {
                text: lines.join("\n"),
                parts: Vec::new(),
            };
            row.pt(above(8.)).child(
                div()
                    .id(("prose-code", index))
                    .w_full()
                    .px(px(10.))
                    .py(px(6.))
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.line)
                    .bg(colors.background)
                    .font_family(inks.code.clone())
                    .text_size(CODE_SIZE)
                    .child(words(&code, BETWEEN_BLOCKS)),
            )
        }
        Block::Rule => row
            .pt(above(12.))
            .pb(px(4.))
            .child(div().h(px(1.)).bg(colors.line)),
    }
    .into_any_element()
}

/// A column of a table is never narrower than this: a table with more
/// columns than fit scrolls.
const NARROWEST_COLUMN: f32 = 80.;
/// How much of the width of a table a column has at most.
const WIDEST_SHARE: f32 = 0.6;

fn table_of(index: usize, aligns: &[Align], rows: &[Vec<Words>], inks: Inks<'_>) -> Stateful<Div> {
    let colors = inks.colors;
    let shares = column_shares(rows);
    let last = rows.len().saturating_sub(1);
    let rows = rows.iter().enumerate().map(|(at, cells)| {
        let cells = cells.iter().zip(&shares).zip(aligns).enumerate();
        let cells = cells.map(|(column, ((cell, share), align))| {
            let after = if column + 1 == aligns.len() {
                BETWEEN_LINES
            } else {
                BETWEEN_CELLS
            };
            div()
                .w(relative(*share))
                .flex_shrink_0()
                .pr(px(12.))
                .py(px(4.))
                // The box of the words is placed, and not the words in it:
                // what is selected is drawn where they are then.
                .flex()
                .map(|cell| match align {
                    Align::Left => cell,
                    Align::Center => cell.justify_center(),
                    Align::Right => cell.justify_end(),
                })
                .child(
                    div()
                        .min_w_0()
                        .child(words_then(("prose", index), cell, inks, after)),
                )
        });
        div()
            .flex()
            .w_full()
            .when(at == 0, |row| row.font_weight(FontWeight::BOLD))
            .when(at < last, |row| row.border_b_1().border_color(colors.line))
            .children(cells)
    });
    div()
        .id(("prose-table", index))
        .w_full()
        .overflow_x_scroll()
        .child(
            div()
                .w_full()
                .min_w(px(NARROWEST_COLUMN * shares.len() as f32))
                .children(rows),
        )
}

/// What each column of a table has of its width: as much as its longest
/// cell asks, but that one column does not take all of it.
fn column_shares(rows: &[Vec<Words>]) -> Vec<f32> {
    let columns = rows.first().map_or(0, Vec::len);
    let longest: Vec<f32> = (0..columns)
        .map(|column| {
            let lengths = rows.iter().filter_map(|row| row.get(column));
            let longest = lengths.map(|cell| cell.text.chars().count()).max();
            longest.unwrap_or(0).clamp(4, 60) as f32
        })
        .collect();
    let all: f32 = longest.iter().sum();
    let shares: Vec<f32> = longest
        .iter()
        .map(|length| (length / all).min(WIDEST_SHARE))
        .collect();
    let all: f32 = shares.iter().sum();
    shares.iter().map(|share| share / all).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Words {
        Words {
            text: text.to_owned(),
            parts: Vec::new(),
        }
    }

    #[test]
    fn a_text_is_cut_into_its_blocks() {
        let text = "\
# ADR-0043: One panel

- Status: Proposed
- Refines:
  another one
  - inside

  its next paragraph
1. first

A paragraph
on two lines.
> Quoted
> twice

```rust
fn main() {}

    // kept
```
| a | b |
|---|---|
---
Not a - list, nor #this.
";
        let item = |depth, sign: &str, words| Block::Item {
            depth,
            sign: sign.to_owned(),
            words: plain(words),
        };
        assert_eq!(
            parse(text),
            [
                Block::Title(1, plain("ADR-0043: One panel")),
                item(0, "•", "Status: Proposed"),
                item(0, "•", "Refines: another one"),
                item(1, "•", "inside"),
                item(1, "", "its next paragraph"),
                item(0, "1.", "first"),
                Block::Paragraph(plain("A paragraph on two lines.")),
                Block::Quote(plain("Quoted twice")),
                Block::Code("fn main() {}\n\n    // kept".to_owned()),
                Block::Table {
                    aligns: vec![Align::Left; 2],
                    rows: vec![vec![plain("a"), plain("b")]],
                },
                Block::Rule,
                Block::Paragraph(plain("Not a - list, nor #this.")),
            ]
        );
        assert_eq!(parse("\n \n"), []);
        // One that is not closed goes to the end.
        assert_eq!(parse("```\na"), [Block::Code("a".to_owned())]);
    }

    #[test]
    fn a_table_has_its_cells_and_where_their_text_is() {
        let text = "\
| Part | First time | `a | b` |
|:-----|-----------:|:---:|
| **Deps** | 6 min |
| Ours | 1 min \\| 40 | x | y |
";
        let [Block::Table { aligns, rows }] = &parse(text)[..] else {
            panic!("not a table: {:?}", parse(text));
        };
        assert_eq!(aligns, &[Align::Left, Align::Right, Align::Center]);
        let texts: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.text.as_str()).collect())
            .collect();
        assert_eq!(
            texts,
            [
                ["Part", "First time", "a | b"],
                ["Deps", "6 min", ""],
                ["Ours", "1 min | 40", "x"],
            ]
        );
        // Without the line under its titles, it is kept as it was written.
        assert_eq!(
            parse("| a | b |\n| c | d |"),
            [Block::Code("| a | b |\n| c | d |".to_owned())]
        );
    }

    #[test]
    fn a_column_has_what_its_longest_cell_asks_and_never_all() {
        let row = |cells: &[&str]| cells.iter().map(|cell| plain(cell)).collect::<Vec<_>>();
        let shares = column_shares(&[row(&["Part", "Time"]), row(&["Dependencies of it", "6"])]);
        assert!((shares.iter().sum::<f32>() - 1.).abs() < 1e-4, "{shares:?}");
        assert!(shares[0] > shares[1], "{shares:?}");
        let shares = column_shares(&[row(&[&"a".repeat(200), "b"])]);
        assert!(shares[1] >= 0.09, "{shares:?}");
    }

    #[test]
    fn what_is_selected_is_laid_over_the_parts_of_words() {
        let words = Words::read("plain **bold** end");
        let colors = crate::theme::Theme::Light.colors();
        let color = colors.accent;
        let stretches: Vec<(Range<usize>, bool, bool)> =
            highlights(&words, Some((3..8, color)), colors)
                .into_iter()
                .map(|(range, style)| {
                    let bold = style.font_weight.is_some();
                    (range, bold, style.background_color == Some(color))
                })
                .collect();
        assert_eq!(
            stretches,
            [
                (3..6, false, true),
                (6..8, true, true),
                (8..10, true, false)
            ]
        );
    }

    /// The text of a paragraph, and its parts with what they are.
    fn read(text: &str) -> (String, Vec<(String, &'static str)>) {
        let words = Words::read(text);
        let parts = words.parts.iter().map(|(range, style)| {
            let kind = match style {
                Style { link: Some(_), .. } => "link",
                Style { code: true, .. } => "code",
                Style {
                    bold: true,
                    slanted: true,
                    ..
                } => "both",
                Style { bold: true, .. } => "bold",
                Style { slanted: true, .. } => "slanted",
                _ => "nothing",
            };
            (words.text[range.clone()].to_owned(), kind)
        });
        let parts = parts.collect();
        (words.text.clone(), parts)
    }

    #[test]
    fn marks_are_taken_out_and_said_of_what_they_were_around() {
        let part = |text: &str, kind| (text.to_owned(), kind);
        let (text, parts) = read("**In short.** An *agent* runs `gypaete ask`, _é_.");
        assert_eq!(text, "In short. An agent runs gypaete ask, é.");
        assert_eq!(
            parts,
            [
                part("In short.", "bold"),
                part("agent", "slanted"),
                part("gypaete ask", "code"),
                part("é", "slanted")
            ]
        );
        let (text, parts) = read("**a *b* `c`** ``d ` e``");
        assert_eq!(text, "a b c d ` e");
        assert_eq!(
            parts,
            [
                part("a ", "bold"),
                part("b", "both"),
                part(" ", "bold"),
                part("c", "code"),
                part("d ` e", "code"),
            ]
        );
    }

    #[test]
    fn links_lead_where_a_browser_goes() {
        let text = "See [ADR-0036](0036-beside.md), [this](https://example.org/a) and \
                    https://example.org/b_c_d. (https://example.org)";
        let (text, parts) = read(text);
        assert_eq!(
            text,
            "See ADR-0036, this and https://example.org/b_c_d. (https://example.org)"
        );
        let links: Vec<&str> = parts.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(
            links,
            ["this", "https://example.org/b_c_d", "https://example.org"]
        );
    }

    #[test]
    fn what_is_no_mark_is_left_alone() {
        for text in [
            "2 * 3 * 4",
            "snake_case_name",
            "a ** b",
            "*open",
            "`open",
            "[x] done",
            "é*",
            "****",
            "https://",
            "\\",
        ] {
            assert_eq!(read(text), (text.to_owned(), Vec::new()), "{text}");
        }
        assert_eq!(read("\\*a\\*").0, "*a*");
        // Nor does it take long, whatever is written.
        let marks = "*a_`[".repeat(3_900);
        assert!(!Words::read(&marks).text.is_empty());
        assert_eq!(Words::read(&"*a* ".repeat(9_000)).parts, []);
    }
}
