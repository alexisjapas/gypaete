//! What the page of a conversation has on it, one row under the other. The
//! words it says things in are those of every client. Nothing of the window is
//! here.

use std::collections::HashMap;
use std::rc::Rc;

pub(super) use gypaete_client::replaced;
pub(super) use gypaete_client::words::{
    Asked, asked, beside_step, beside_steps, ended, left, main, notice, question, time, verb,
};
use gypaete_client::{
    AgentChoice, AgentCommand, Block, Conversation, ConversationAbilities, EntryKind, Step,
    StepKind, StepState,
};

use crate::prose::{self, Selectable};

/// A row of the page.
#[derive(Clone)]
pub(super) enum Row {
    /// There is more before, which is asked for with a click.
    Older,
    Block(Shown),
    /// The agent is at its turn, or why nothing more can be said: it
    /// changes without the rest.
    Now,
}

/// A piece of the conversation, with what it takes to draw it.
#[derive(Clone)]
pub(super) struct Shown {
    pub(super) block: Block,
    /// What the agent said, cut into its blocks once.
    pub(super) prose: Rc<Vec<prose::Block>>,
    pub(super) selectable: Selectable,
    /// Steps of which each has its line.
    pub(super) unfolded: bool,
}

impl PartialEq for Row {
    /// Whether it is drawn the same, as high as it was.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Older, Self::Older) | (Self::Now, Self::Now) => true,
            (Self::Block(one), Self::Block(other)) => {
                one.unfolded == other.unfolded && one.block == other.block
            }
            _ => false,
        }
    }
}

/// The last step that is done and that did something to the topics of the
/// project, by its number and when it ended: their files were written, or a
/// command was given that names them.
pub(super) fn last_on_topics(rows: &[Row]) -> Option<(u64, u64)> {
    let steps = |row: &Row| match row {
        Row::Block(Shown {
            block: Block::Steps(steps),
            ..
        }) => steps.0.iter().rev().find_map(|one| {
            let step = one.step().filter(|step| is_on_topics(step))?;
            Some((one.entry.id, step.ended_unix_ms))
        }),
        _ => None,
    };
    rows.iter().rev().find_map(steps)
}

fn is_on_topics(step: &Step) -> bool {
    let over = matches!(step.state, StepState::Done | StepState::Failed);
    over && match step.kind {
        StepKind::Change => {
            let change = step.change.as_ref();
            change.is_some_and(|change| change.path.contains(".gypaete/topics/"))
        }
        StepKind::Command => [&step.what, &step.detail]
            .iter()
            .any(|words| words.contains(".gypaete/topics") || words.contains("gypaete topic")),
        _ => false,
    }
}

/// The last line of what the agent last said.
pub(super) fn last_words(rows: &[Row]) -> Option<String> {
    rows.iter().rev().find_map(|row| {
        let Row::Block(Shown {
            block: Block::Entry(entry),
            ..
        }) = row
        else {
            return None;
        };
        let EntryKind::Words { text, .. } = &entry.what else {
            return None;
        };
        let lines = text.lines().rev().map(str::trim);
        let mut said = lines.filter(|line| line.chars().any(char::is_alphanumeric));
        let signs = ['#', '-', '*', '>', ' '];
        Some(
            said.next()?
                .trim_start_matches(signs)
                .replace(['*', '`'], ""),
        )
    })
}

/// What is on the page, given what was. `folds` is what the user folded or
/// unfolded by hand, by the first step: what they did not, is unfolded while
/// it is what goes on.
pub(super) fn rows(
    conversation: &Conversation,
    folds: &HashMap<u64, bool>,
    before: &[Row],
) -> Vec<Row> {
    let blocks = conversation.blocks();
    let goes_on = conversation.state().turn_unix_ms != 0;
    let last = blocks.len().saturating_sub(1);
    let mut known: HashMap<u64, &Shown> = HashMap::new();
    for row in before {
        if let Row::Block(shown) = row {
            known.insert(shown.block.id(), shown);
        }
    }
    let mut rows = Vec::with_capacity(blocks.len() + 2);
    if conversation.has_older() {
        rows.push(Row::Older);
    }
    for (index, block) in blocks.into_iter().enumerate() {
        let id = block.id();
        let unfolded = match &block {
            Block::Steps(steps) => folds
                .get(&id)
                .copied()
                .unwrap_or_else(|| goes_on && (index == last || steps.is_under_way())),
            Block::Entry(_) => false,
        };
        let known = known.get(&id);
        let prose = match known.filter(|known| known.block == block) {
            Some(known) => Rc::clone(&known.prose),
            None => Rc::new(prose_of(&block)),
        };
        rows.push(Row::Block(Shown {
            prose,
            selectable: known
                .map(|known| known.selectable.clone())
                .unwrap_or_default(),
            block,
            unfolded,
        }));
    }
    rows.push(Row::Now);
    rows
}

fn prose_of(block: &Block) -> Vec<prose::Block> {
    match block {
        Block::Entry(entry) => match &entry.what {
            EntryKind::Words { text, .. } => prose::parse(text),
            _ => Vec::new(),
        },
        Block::Steps(_) => Vec::new(),
    }
}

/// The model and the effort, as the agent names them: "Opus · high".
pub(super) fn choice(choice: &AgentChoice, abilities: &ConversationAbilities) -> String {
    let listed = abilities
        .models
        .iter()
        .find(|model| model.name == choice.model);
    let model = listed.map_or(&choice.model, |model| &model.label);
    let said = [model.as_str(), &choice.effort];
    let said: Vec<&str> = said.into_iter().filter(|word| !word.is_empty()).collect();
    if said.is_empty() {
        "Model".to_owned()
    } else {
        said.join(" · ")
    }
}

/// The commands that what is written can be the start of, those that start
/// so before those that only have it. None once something follows the name.
pub(super) fn commands<'a>(
    written: &str,
    abilities: &'a ConversationAbilities,
) -> Vec<&'a AgentCommand> {
    let Some(name) = written.strip_prefix('/') else {
        return Vec::new();
    };
    if name.contains(char::is_whitespace) {
        return Vec::new();
    }
    let name = name.to_lowercase();
    let is_start = |command: &&AgentCommand| command.name.to_lowercase().starts_with(&name);
    let has = |command: &&AgentCommand| command.name.to_lowercase().contains(&name);
    let (first, others): (Vec<_>, Vec<_>) =
        abilities.commands.iter().filter(has).partition(is_start);
    first.into_iter().chain(others).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_found_by_a_part_of_its_name() {
        let command = |name: &str| AgentCommand {
            name: name.to_owned(),
            ..AgentCommand::default()
        };
        let abilities = ConversationAbilities {
            commands: ["compact", "review-code", "code"].map(command).to_vec(),
            ..ConversationAbilities::default()
        };
        let found = |written: &str| -> Vec<String> {
            let found = commands(written, &abilities);
            found.iter().map(|command| command.name.clone()).collect()
        };
        assert_eq!(found("/co"), ["compact", "code", "review-code"]);
        assert_eq!(found("/"), ["compact", "review-code", "code"]);
        assert!(found("/code now").is_empty());
        assert!(found("code").is_empty());
    }

    #[test]
    fn only_what_changed_is_laid_out_again() {
        let block = |id: u64, text: &str| {
            let entry = gypaete_client::Entry {
                id,
                unix_ms: 0,
                within: 0,
                what: EntryKind::Words {
                    text: text.to_owned(),
                    open: true,
                },
            };
            Row::Block(Shown {
                block: Block::Entry(entry.into()),
                prose: Rc::default(),
                selectable: Selectable::default(),
                unfolded: false,
            })
        };
        let before = [block(1, "a"), block(2, "b"), Row::Now];
        assert_eq!(replaced(&before, &before), None);
        let after = [block(1, "a"), block(2, "b c"), Row::Now];
        assert_eq!(replaced(&before, &after), Some((1..2, 1)));
        let after = [block(1, "a"), block(2, "b"), block(3, "c"), Row::Now];
        assert_eq!(replaced(&before, &after), Some((2..2, 1)));
        let after = [Row::Older, block(1, "a"), block(2, "b"), Row::Now];
        assert_eq!(replaced(&before, &after), Some((0..0, 1)));
        assert_eq!(replaced(&[], &after), Some((0..0, 4)));
    }
}
