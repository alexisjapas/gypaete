//! The card an agent gives with `gypaete ready`, besides its line, for the
//! review in words that the user reads before a merge (ADR 0059).

use gypaete_client::Card;

/// What `gypaete ready --help` says.
pub(crate) const HELP: &str = "\
Usage: gypaete ready [options] \"<what was done, in one line>\" [<<'EOF'
<card>
EOF]

Says that the work of the worktree the current directory is in is ready to be
merged: for its agent to type, once it has taken in the branch of the main
working tree, run the tests and committed. Refused when it could not be merged
as it is, with what to do.

Options:
  -C, --cwd <directory>     The worktree this directory is in instead
  --undo                    It is not ready any more
  --answer <number> <why>   Why a blocking point of its reviewer was not
                            corrected; once for each such point

The card

Besides its line, give on the standard input a short card for the user, who
does not read code and reads it before merging. It is Markdown, under these
headings, each optional and each once:

  ## For you
  What changes for the user, in three sentences at most, in their words:
  what they will see or do differently. \"Nothing changes for you\" when so.

  ## How to see it
  Where to look, or what to do, to see it.

  ## What could go wrong
  What could go wrong, for whom, and how the user would notice it, in a
  sentence each. Without jargon and without alarming for nothing.

  ## Not done
  What was asked and is not done, or was left for later.

Nothing but these headings and what is under them is taken. The page shows it
in italics, as the word of its author, beside what Gypaete checked and what a
second agent found. When the card is left out, the one given before for this
worktree is kept.

For example:

  gypaete ready \"the wheel scrolls the page\" <<'EOF'
  ## For you
  The wheel scrolls the page instead of going through what you typed before.

  ## What could go wrong
  A touchpad may scroll faster than before.
  EOF
";

/// Where what is under a heading goes.
type Part = fn(&mut Card) -> &mut String;

/// The headings of a card, with where each goes.
const HEADINGS: [(&str, Part); 4] = [
    ("For you", |card| &mut card.for_you),
    ("How to see it", |card| &mut card.how_to_see),
    ("What could go wrong", |card| &mut card.could_go_wrong),
    ("Not done", |card| &mut card.not_done),
];

/// The card written in `text`, or why it is not one, in words that follow
/// "the card is not taken:".
pub(crate) fn parse(text: &str) -> Result<Card, String> {
    let mut card = Card::default();
    let mut part: Option<usize> = None;
    let mut seen = Vec::new();
    for line in text.lines() {
        let heading = line.trim_start();
        if heading.starts_with('#') {
            let name = heading.trim_start_matches('#').trim();
            let name = name.trim_end_matches(':').trim();
            let found = HEADINGS
                .iter()
                .position(|(known, _)| known.eq_ignore_ascii_case(name));
            let Some(found) = found else {
                return Err(format!(
                    "\"{name}\" is not one of its headings, which are {}",
                    named_headings()
                ));
            };
            if seen.contains(&found) {
                return Err(format!("\"{}\" is there twice", HEADINGS[found].0));
            }
            seen.push(found);
            part = Some(found);
            continue;
        }
        match part {
            Some(part) => {
                let part = (HEADINGS[part].1)(&mut card);
                part.push_str(line);
                part.push('\n');
            }
            None if line.trim().is_empty() => {}
            None => {
                return Err(format!(
                    "it starts with words under no heading; its headings are {}",
                    named_headings()
                ));
            }
        }
    }
    for (_, part) in HEADINGS {
        let part = part(&mut card);
        *part = part.trim().to_owned();
    }
    Ok(card)
}

fn named_headings() -> String {
    let names: Vec<String> = HEADINGS
        .iter()
        .map(|(name, _)| format!("\"## {name}\""))
        .collect();
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_read_under_its_headings() {
        let card = parse(
            "\n## For you\nThe wheel scrolls.\n\nNot the history.\n\n### what could go wrong:\n\
             A touchpad scrolls fast.\n",
        );
        assert_eq!(
            card,
            Ok(Card {
                for_you: "The wheel scrolls.\n\nNot the history.".to_owned(),
                could_go_wrong: "A touchpad scrolls fast.".to_owned(),
                ..Card::default()
            })
        );
        assert_eq!(parse(""), Ok(Card::default()));
        assert_eq!(parse("## Not done\n"), Ok(Card::default()));
    }

    #[test]
    fn what_is_not_a_card_says_why() {
        let headings = "\"## For you\", \"## How to see it\", \"## What could go wrong\", \
                        \"## Not done\"";
        assert_eq!(
            parse("It scrolls.\n## For you\nIt does."),
            Err(format!(
                "it starts with words under no heading; its headings are {headings}"
            ))
        );
        assert_eq!(
            parse("## Risks\nNone."),
            Err(format!(
                "\"Risks\" is not one of its headings, which are {headings}"
            ))
        );
        assert_eq!(
            parse("## For you\nA.\n## for you\nB."),
            Err("\"For you\" is there twice".to_owned())
        );
    }
}
