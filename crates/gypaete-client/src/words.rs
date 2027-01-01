//! The words a conversation is told in, the same in the window and on the
//! phone, and all that an agent asks to do, line by line.

use crate::conversation::{OneStep, Steps};
use gypaete_proto::{
    AskedStep, ChangedLine, NoticeKind, RequestKind, Step, StepKind, StepState, TurnEnd,
};

/// One line of all that an agent asks to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The name of something it gives, whose value comes next.
    Name(String),
    Text(String),
    Change(ChangedLine),
}

/// How much of a line is laid out at once: the rest goes on under it.
const LAID_OUT: usize = 2_000;

/// All that an agent asks to do, line by line. A file that is to change is
/// named above it instead, where it stays.
pub fn asked(asked: &AskedStep) -> Vec<Asked> {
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
pub fn main(step: &Step) -> String {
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
pub fn left(lines: u64) -> String {
    match lines {
        1 => "Not all of it is here: 1 line is missing or cut".to_owned(),
        lines => format!("Not all of it is here: {lines} lines are missing or cut"),
    }
}

/// A time, as it is read: "8 s", "1 min 12 s", "2 h 5 min".
pub fn time(ms: u64) -> String {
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
pub fn verb(step: &Step) -> String {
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
fn state(step: &Step) -> &'static str {
    match step.state {
        StepState::Failed => "Failed",
        StepState::Refused => "Not done",
        StepState::Left => "In the background",
        StepState::None | StepState::Running | StepState::Done => "",
    }
}

/// What is said after the words for steps that follow one another: how many
/// failed, and how long they took.
pub fn beside_steps(steps: &Steps) -> String {
    let mut words = match steps.failed() {
        0 => String::new(),
        failed => format!(" · {failed} failed"),
    };
    let took = steps.took_ms().filter(|took| *took >= 1000);
    if let Some(took) = took.filter(|_| !steps.is_under_way()) {
        words.push_str(&format!(" · {}", time(took)));
    }
    words
}

/// What is said of a step at the end of its line. `now`, in milliseconds
/// since the Unix epoch, is for one that goes on.
pub fn beside_step(one: &OneStep, now: u64) -> String {
    let Some(step) = one.step() else {
        return String::new();
    };
    let mut words: Vec<String> = Vec::new();
    let state = state(step);
    if !state.is_empty() {
        words.push(state.to_owned());
    }
    let is_read = step.kind == StepKind::Read && step.state == StepState::Done;
    if is_read && !step.output.is_empty() {
        words.push(step.output.clone());
    }
    match one.inside {
        0 => {}
        1 => words.push("1 step".to_owned()),
        inside => words.push(format!("{inside} steps")),
    }
    let ended = match step.state {
        StepState::Running => now,
        _ => step.ended_unix_ms,
    };
    let took = ended.saturating_sub(one.entry.unix_ms);
    if took >= 1000 && step.state != StepState::Left {
        words.push(time(took));
    }
    words.join(" · ")
}

/// How a turn ended.
pub fn ended(how: TurnEnd, took_ms: u64) -> String {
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
pub fn question(what: &RequestKind) -> &'static str {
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

/// What happened to the conversation. Empty when the words that came with it
/// are all there is to say.
pub fn notice(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::SummedUp => "What was before is summed up for the agent",
        NoticeKind::Cleared => "The agent has forgotten what was before",
        NoticeKind::InTerminal => {
            "It went on in its terminal: what was said there is not shown here"
        }
        NoticeKind::StartedAgain => "Started again",
        NoticeKind::Other => "",
    }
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
}
