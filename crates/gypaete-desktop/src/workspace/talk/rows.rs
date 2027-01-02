//! What the page of a conversation has on it, one row under the other, and
//! the words it says things in. Nothing of the window is here.

use std::collections::HashMap;
use std::rc::Rc;

use gypaete_client::{
    AgentChoice, AgentCommand, AskedStep, Block, ChangedLine, Conversation, ConversationAbilities,
    EntryKind, RequestKind, Step, StepKind, StepState, TurnEnd,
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

/// One line of all that an agent asks to do.
pub(super) enum Asked {
    /// The name of something it gives, whose value comes next.
    Name(String),
    Text(String),
    Change(ChangedLine),
}

/// How much of a line is laid out at once: the rest goes on under it.
const LAID_OUT: usize = 2_000;

/// All that an agent asks to do, line by line. A file that is to change is
/// named above it instead, where it stays.
pub(super) fn asked(asked: &AskedStep) -> Vec<Asked> {
    fn pieces(text: &str) -> impl Iterator<Item = &str> {
        let mut rest = Some(text);
        std::iter::from_fn(move || {
            let text = rest?;
            let (piece, after) = text.split_at(text.floor_char_boundary(LAID_OUT));
            rest = (!after.is_empty()).then_some(after);
            Some(piece)
        })
    }
    let mut rows = Vec::new();
    let mut add = |text: &str| {
        for line in text.lines() {
            rows.extend(pieces(line).map(|piece| Asked::Text(piece.to_owned())));
        }
    };
    if asked.step.change.is_none() {
        add(&main(&asked.step));
    }
    for given in &asked.given {
        rows.push(Asked::Name(given.name.clone()));
        for line in given.value.lines() {
            rows.extend(pieces(line).map(|piece| Asked::Text(piece.to_owned())));
        }
    }
    for line in asked.step.change.iter().flat_map(|change| &change.lines) {
        rows.extend(pieces(&line.text).enumerate().map(|(index, piece)| {
            Asked::Change(ChangedLine {
                text: piece.to_owned(),
                // The number is that of the line, once.
                old: if index == 0 { line.old } else { 0 },
                new: if index == 0 { line.new } else { 0 },
                ..line.clone()
            })
        }));
    }
    rows
}

/// What a step to be allowed is about, whole: a command, a file, an address.
/// What the agent uses for it, by the name it has there, when nothing of ours
/// says it.
pub(super) fn main(step: &Step) -> String {
    let about = if step.detail.is_empty() {
        &step.what
    } else {
        &step.detail
    };
    match step.kind {
        _ if about.is_empty() => step.tool.clone(),
        StepKind::Other => format!("{}  {about}", step.tool),
        _ => about.clone(),
    }
}

/// What is said of a request, or of a change, that is not all there.
pub(super) fn left(lines: u64) -> String {
    match lines {
        1 => "Not all of it is here: 1 line is missing or cut".to_owned(),
        lines => format!("Not all of it is here: {lines} lines are missing or cut"),
    }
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
