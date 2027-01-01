//! What the page of a conversation has on it, one row under the other, and
//! the words it says things in. Nothing of the window is here.

use std::collections::HashMap;
use std::rc::Rc;

use gypaete_client::{
    AgentChoice, AgentCommand, Block, Conversation, ConversationAbilities, EntryKind, RequestKind,
    Step, StepKind, StepState, TurnEnd,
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

/// Which rows are not as they were, and how many take their place.
pub(super) fn replaced(before: &[Row], after: &[Row]) -> Option<(std::ops::Range<usize>, usize)> {
    let same = before
        .iter()
        .zip(after)
        .take_while(|(one, other)| one == other);
    let start = same.count();
    if start == before.len() && start == after.len() {
        return None;
    }
    let left = before.len().min(after.len()) - start;
    let same = before.iter().rev().zip(after.iter().rev()).take(left);
    let end = same.take_while(|(one, other)| one == other).count();
    Some((start..before.len() - end, after.len() - end - start))
}

/// A time, as it is read: "8 s", "1 min 12 s", "2 h 5 min".
pub(super) fn time(ms: u64) -> String {
    let seconds = ms / 1000;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds} s"),
        (0, minutes, 0) => format!("{minutes} min"),
        (0, minutes, seconds) => format!("{minutes} min {seconds} s"),
        (hours, 0, _) => format!("{hours} h"),
        (hours, minutes, _) => format!("{hours} h {minutes} min"),
    }
}

/// How many lines of tokens there are to read, for a step: "118 lines".
pub(super) fn lines(text: &str) -> String {
    match text.lines().count() {
        1 => "1 line".to_owned(),
        lines => format!("{lines} lines"),
    }
}

/// What a step does, before what it does it to. What this version does not
/// know is called as the agent calls it.
pub(super) fn verb(step: &Step) -> String {
    match step.kind {
        StepKind::Read => "Read".to_owned(),
        StepKind::Search => "Search".to_owned(),
        StepKind::Change => match &step.change {
            Some(change) if change.created => "Write".to_owned(),
            _ => "Edit".to_owned(),
        },
        StepKind::Command => "Run".to_owned(),
        StepKind::Web => "Look up".to_owned(),
        StepKind::Agent => "Agent".to_owned(),
        StepKind::Ask => "Question".to_owned(),
        StepKind::Other => step.tool.clone(),
    }
}

/// What is said of a step that did not simply end.
pub(super) fn state(step: &Step) -> &'static str {
    match step.state {
        StepState::Failed => "Failed",
        StepState::Refused => "Not done",
        StepState::Left => "In the background",
        StepState::None | StepState::Running | StepState::Done => "",
    }
}

/// How a turn ended.
pub(super) fn ended(how: TurnEnd, took_ms: u64) -> String {
    let how = match how {
        TurnEnd::Done => "Done",
        TurnEnd::Interrupted => "Stopped",
        TurnEnd::Failed => "Failed",
    };
    if took_ms < 1000 {
        how.to_owned()
    } else {
        format!("{how} · {}", time(took_ms))
    }
}

/// What the agent asks, as a question.
pub(super) fn question(what: &RequestKind) -> &'static str {
    match what {
        RequestKind::Step(asked) => match asked.step.kind {
            StepKind::Command => "Run this command?",
            StepKind::Change => "Change this file?",
            StepKind::Read => "Read this?",
            StepKind::Search => "Search there?",
            StepKind::Web => "Look this up?",
            StepKind::Agent => "Start this agent?",
            StepKind::Ask | StepKind::Other => "Do this?",
        },
        RequestKind::Plan(_) => "Go on with this plan?",
        RequestKind::Questions(_) => "It asks you",
        RequestKind::Unknown => "It asks something this version does not know",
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
    fn a_time_is_read_at_a_glance() {
        let read = [400, 8_200, 72_000, 120_000, 3_600_000, 7_500_000].map(time);
        assert_eq!(
            read,
            ["0 s", "8 s", "1 min 12 s", "2 min", "1 h", "2 h 5 min"]
        );
    }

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
