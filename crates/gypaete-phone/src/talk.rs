//! The conversation of an agent that runs without its terminal (ADR 0072), on
//! the screen of the phone: what changed of it since it was last drawn, what
//! the agent asks, and what the user says.
//!
//! What lays it out and the words it is told in are those of the window, in
//! the library the clients share.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use gypaete_client::words::{self, Asked};
use gypaete_client::{
    AgentRequest, AskedStep, Block, ChangedLine, ChosenAnswer, ClientError, EntryKind, LineChange,
    OneStep, RequestAnswer, RequestKind, Say, StepState, Steps, Talker, TurnEnd, replaced,
};
use parking_lot::Mutex;

use crate::follow::Hub;
use crate::phone::Trouble;
use crate::screen::{Attached, ScreenWatcher};

/// What changed of a conversation since it was last drawn.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Talked {
    /// The rows from this one on, so many of them, are no longer so: `rows`
    /// take their place.
    pub from: u32,
    pub replaced: u32,
    pub rows: Vec<TalkRow>,
    /// There is more before the first row: [`Talk::read_older`].
    pub has_older: bool,
    /// Its program answered.
    pub ready: bool,
    /// Why nothing more can be said; empty while its program runs.
    pub over: String,
    /// Since when the agent is at its turn, in milliseconds since the Unix
    /// epoch. 0 when it is not.
    pub since: u64,
    /// What it cannot go on without, the first of `asks`.
    pub asked: Option<AskedView>,
    pub asks: u32,
    pub unread: Vec<Unread>,
    pub background: Vec<Background>,
}

/// A piece of the conversation. `id` stays the same while it changes.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TalkRow {
    Said {
        id: u64,
        text: String,
        pictures: u32,
    },
    /// What the agent said, in Markdown.
    Words { id: u64, text: String },
    /// What it did, in one line: `words` are empty while the first of the
    /// steps goes on.
    Steps {
        id: u64,
        words: String,
        under_way: bool,
        steps: Vec<StepView>,
    },
    Ended {
        id: u64,
        how: Ending,
        words: String,
        why: String,
    },
    /// Something that happened to the conversation; `ours` when it is the
    /// application that says it.
    Notice { id: u64, words: String, ours: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Ending {
    Done,
    Interrupted,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StepView {
    pub id: u64,
    /// What it does, and what to.
    pub verb: String,
    pub what: String,
    pub state: StepMark,
    pub besides: String,
    /// All of what it is about, when that is more than `what`.
    pub detail: String,
    /// What it gave, or why it failed; the rest is [`Talk::read_output`].
    pub output: String,
    pub more_output: bool,
    pub added: u64,
    pub removed: u64,
    /// What it changed.
    pub lines: Vec<TalkLine>,
    /// Not all of the change is in `lines`.
    pub more_lines: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StepMark {
    Running,
    Done,
    Failed,
    Refused,
    /// It goes on in the background.
    Left,
}

/// A line of a change, or of what an agent asks to do.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TalkLine {
    pub kind: LineKind,
    /// Its number in the file; 0 for none.
    pub number: u32,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum LineKind {
    /// The name of something that is given, whose value comes next.
    Name,
    Text,
    /// A line of a file that stays.
    Same,
    Added,
    Removed,
    /// Not a line of the file: what is said between two of them.
    Apart,
}

/// What the agent asks.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskedView {
    /// What it is answered by.
    pub id: String,
    /// As a question: "Run this command?".
    pub question: String,
    /// Why it is asked; can be empty.
    pub why: String,
    pub what: AskedWhat,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AskedWhat {
    Step {
        step: AskedStepView,
    },
    /// A plan to approve, in Markdown.
    Plan {
        text: String,
    },
    Questions {
        questions: Vec<AskedQuestionView>,
    },
    /// Something this version cannot show, nor allow.
    Unknown,
}

/// Something to be allowed, with all that is given to what does it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskedStepView {
    /// The file it changes; empty for anything else, which is in `lines`.
    pub file: String,
    pub added: u64,
    pub removed: u64,
    pub lines: Vec<TalkLine>,
    /// What is said when this is not all of it, and then it cannot be
    /// allowed: [`Talk::read_asked`] has the rest.
    pub left: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskedQuestionView {
    pub question: String,
    pub choices: Vec<AskedChoiceView>,
    pub several: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AskedChoiceView {
    pub label: String,
    pub about: String,
}

/// The answer to one of the questions.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Chosen {
    pub labels: Vec<String>,
    pub words: String,
}

/// What was said and the agent has not read yet.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Unread {
    /// What it is taken back by; empty when it cannot be.
    pub key: String,
    pub text: String,
}

/// Something that goes on in the background.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Background {
    pub id: String,
    pub what: String,
    pub since: u64,
}

/// What a step gave, as much of it as is kept.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StepOutput {
    pub text: String,
    pub cut: bool,
}

/// A conversation that is open on the phone. Closing it leaves the agent as
/// it is.
#[derive(uniffi::Object)]
pub struct Talk {
    attached: Arc<Attached>,
    /// What was last drawn.
    drawn: Mutex<Vec<Block>>,
    /// The request of which all was read, when it came with a part only.
    whole: Mutex<Option<String>>,
    /// What was said and not answered for, with its key: said again, it is
    /// the same message.
    unsure: Mutex<Option<(String, String)>>,
}

impl std::fmt::Debug for Talk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Talk").finish_non_exhaustive()
    }
}

impl Talk {
    pub(crate) fn open(hub: &Hub, session: &str, watcher: Arc<dyn ScreenWatcher>) -> Arc<Self> {
        Arc::new(Self {
            attached: Attached::open(hub, session, watcher),
            drawn: Mutex::new(Vec::new()),
            whole: Mutex::new(None),
            unsure: Mutex::new(None),
        })
    }

    fn talker(&self) -> Result<Talker, Trouble> {
        let talker = self.attached.with(gypaete_client::RemoteTerminal::talker);
        let computer = self.attached.computer();
        talker.ok_or_else(|| ClientError::Away(computer.to_owned()).into())
    }

    /// What the agent asks by this name, if it still does.
    fn request(&self, id: &str) -> Result<AgentRequest, Trouble> {
        let found = self.attached.with(|terminal| {
            terminal.conversation(|conversation| {
                let mut requests = conversation.state().requests.iter();
                requests.find(|request| request.id == id).cloned()
            })
        });
        let gone = || Trouble::new("It was answered already, or is no longer asked.");
        found.flatten().ok_or_else(gone)
    }
}

#[uniffi::export]
impl Talk {
    /// What changed since the last time, and what is so now; `None` before
    /// anything is known. What comes next is only asked for here: who shows
    /// nothing asks for nothing.
    pub fn draw(&self) -> Option<Talked> {
        let mut drawn = self.drawn.lock();
        let (blocks, state, has_older) = self.attached.with(|terminal| {
            terminal.conversation(|conversation| {
                // Over another connection, it is there again in a moment.
                conversation.is_known().then(|| {
                    let state = conversation.state().clone();
                    (conversation.blocks(), state, conversation.has_older())
                })
            })
        })??;
        let (at, by) = replaced(&drawn, &blocks).unwrap_or((0..0, 0));
        let rows = blocks[at.start..at.start + by].iter().map(row).collect();
        *drawn = blocks;
        Some(Talked {
            from: count(at.start),
            replaced: count(at.len()),
            rows,
            has_older,
            ready: state.ready,
            over: state.over,
            since: state.turn_unix_ms,
            asked: state.requests.first().map(asked),
            asks: count(state.requests.len()),
            unread: state
                .unread
                .into_iter()
                .map(|said| Unread {
                    key: said.key,
                    text: said.text,
                })
                .collect(),
            background: state
                .background
                .into_iter()
                .map(|task| Background {
                    id: task.id,
                    what: task.what,
                    since: task.started_unix_ms,
                })
                .collect(),
        })
    }

    /// Says something to the agent, which reads it at once, or after the
    /// step it is at.
    pub fn say(&self, words: String) -> Result<(), Trouble> {
        let text = words.trim().to_owned();
        if text.is_empty() {
            return Ok(());
        }
        let talker = self.talker()?;
        let before = self.unsure.lock().take();
        let key = match before {
            Some((said, key)) if said == text => key,
            _ => new_key(),
        };
        let said = talker.say(Say {
            key: key.clone(),
            text: text.clone(),
            pictures: Vec::new(),
        });
        if let Err(ClientError::Disconnected) = said {
            *self.unsure.lock() = Some((text, key));
        }
        Ok(said?)
    }

    /// Takes back what was said and is not read yet.
    pub fn take_back(&self, key: String) -> Result<(), Trouble> {
        Ok(self.talker()?.take_back(&key)?)
    }

    /// Stops what the agent does.
    pub fn interrupt(&self) -> Result<(), Trouble> {
        Ok(self.talker()?.interrupt()?)
    }

    /// Stops something that goes on in the background.
    pub fn stop_task(&self, id: String) -> Result<(), Trouble> {
        Ok(self.talker()?.stop_task(&id)?)
    }

    /// Lets the agent do what it asks, this once. Refused while a part of it
    /// was not read here: what is allowed is what was shown.
    pub fn allow(&self, request: String) -> Result<(), Trouble> {
        match self.request(&request)?.what {
            RequestKind::Plan(_) => {}
            RequestKind::Step(asked)
                if asked.left == 0 || self.whole.lock().as_ref() == Some(&request) => {}
            RequestKind::Step(_) => {
                return Err(Trouble::new("Not all of it was shown here: read it first."));
            }
            RequestKind::Questions(_) | RequestKind::Unknown => {
                return Err(Trouble::new("It cannot be allowed from here."));
            }
        }
        let allowed = RequestAnswer::Allowed { always: false };
        Ok(self.talker()?.answer(&request, allowed)?)
    }

    /// Refuses what the agent asks. `words` are what to do instead; without
    /// any, it stops there.
    pub fn refuse(&self, request: String, words: String) -> Result<(), Trouble> {
        let refused = RequestAnswer::Refused(words.trim().to_owned());
        Ok(self.talker()?.answer(&request, refused)?)
    }

    /// Answers the questions of a request, one answer for each.
    pub fn answer(&self, request: String, answers: Vec<Chosen>) -> Result<(), Trouble> {
        let answers = answers.into_iter().map(|answer| ChosenAnswer {
            chosen: answer.labels,
            words: answer.words.trim().to_owned(),
        });
        let answers = RequestAnswer::Questions(answers.collect());
        Ok(self.talker()?.answer(&request, answers)?)
    }

    /// All of a step to be allowed that came with a part of it only.
    pub fn read_asked(&self, request: String) -> Result<AskedStepView, Trouble> {
        let asked = self.talker()?.read_asked(&request)?;
        if asked.left == 0 {
            *self.whole.lock() = Some(request);
        }
        Ok(asked_step(&asked))
    }

    /// All that is kept of what a step gave.
    pub fn read_output(&self, step: u64) -> Result<StepOutput, Trouble> {
        let (text, cut) = self.talker()?.read_output(step)?;
        Ok(StepOutput { text, cut })
    }

    /// Has the conversation go further back.
    pub fn read_older(&self) -> Result<(), Trouble> {
        Ok(self.talker()?.read_older()?)
    }
}

/// What tells a message from every other one, those of the other clients
/// too.
fn new_key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.unwrap_or_default().as_nanos();
    format!("phone-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn count(many: usize) -> u32 {
    u32::try_from(many).unwrap_or(u32::MAX)
}

fn row(block: &Block) -> TalkRow {
    let id = block.id();
    let entry = match block {
        Block::Steps(steps) => return steps_row(id, steps),
        Block::Entry(entry) => entry,
    };
    match &entry.what {
        EntryKind::Said(said) => TalkRow::Said {
            id,
            text: said.text.clone(),
            pictures: said.pictures,
        },
        EntryKind::Words { text, .. } => TalkRow::Words {
            id,
            text: text.clone(),
        },
        EntryKind::Ended {
            how,
            words,
            took_ms,
        } => TalkRow::Ended {
            id,
            how: match how {
                TurnEnd::Done => Ending::Done,
                TurnEnd::Interrupted => Ending::Interrupted,
                TurnEnd::Failed => Ending::Failed,
            },
            words: words::ended(*how, *took_ms),
            why: words.clone(),
        },
        EntryKind::Notice { kind, words } => {
            let ours = words::notice(*kind);
            TalkRow::Notice {
                id,
                words: if ours.is_empty() { words } else { ours }.to_owned(),
                ours: !ours.is_empty(),
            }
        }
        // Neither is a block of its own.
        EntryKind::Step(_) | EntryKind::Unknown => TalkRow::Notice {
            id,
            words: String::new(),
            ours: true,
        },
    }
}

fn steps_row(id: u64, steps: &Steps) -> TalkRow {
    let mut words = steps.in_words();
    if !words.is_empty() {
        words.push_str(&words::beside_steps(steps));
    }
    TalkRow::Steps {
        id,
        words,
        under_way: steps.is_under_way(),
        steps: steps.0.iter().filter_map(step).collect(),
    }
}

fn step(one: &OneStep) -> Option<StepView> {
    let step = one.step()?;
    let change = step.change.as_ref();
    let lines = change.map(|change| change.lines.as_slice());
    let lines = lines.unwrap_or_default();
    Some(StepView {
        id: one.entry.id,
        verb: words::verb(step),
        what: step.what.clone(),
        state: match step.state {
            StepState::Running => StepMark::Running,
            StepState::None | StepState::Done => StepMark::Done,
            StepState::Failed => StepMark::Failed,
            StepState::Refused => StepMark::Refused,
            StepState::Left => StepMark::Left,
        },
        // How long one that goes on took so far is not in what changed.
        besides: words::beside_step(one, 0),
        detail: step.detail.clone(),
        output: step.output.clone(),
        more_output: step.more_output,
        added: change.map_or(0, |change| change.added),
        removed: change.map_or(0, |change| change.removed),
        lines: lines.iter().map(changed_line).collect(),
        more_lines: change.is_some_and(|change| change.more) || lines.iter().any(|line| line.cut),
    })
}

fn changed_line(line: &ChangedLine) -> TalkLine {
    let text = line.text.replace('\t', "    ");
    TalkLine {
        kind: match line.kind {
            LineChange::Context => LineKind::Same,
            LineChange::Added => LineKind::Added,
            LineChange::Removed => LineKind::Removed,
            LineChange::Hunk | LineChange::Note => LineKind::Apart,
        },
        number: match line.kind {
            LineChange::Removed => line.old,
            LineChange::Context | LineChange::Added => line.new,
            LineChange::Hunk | LineChange::Note => 0,
        },
        text: match line.kind {
            LineChange::Hunk => format!("⋯ {text}"),
            // What is left out of a line is not to pass for its end.
            _ if line.cut => format!("{text} […]"),
            _ => text,
        },
    }
}

fn asked(request: &AgentRequest) -> AskedView {
    let (why, what) = match &request.what {
        RequestKind::Step(asked) => (
            asked.why.clone(),
            AskedWhat::Step {
                step: asked_step(asked),
            },
        ),
        RequestKind::Plan(text) => (String::new(), AskedWhat::Plan { text: text.clone() }),
        RequestKind::Questions(questions) => {
            let questions = questions.iter().map(|asked| AskedQuestionView {
                question: asked.question.clone(),
                choices: asked
                    .choices
                    .iter()
                    .map(|choice| AskedChoiceView {
                        label: choice.label.clone(),
                        about: choice.about.clone(),
                    })
                    .collect(),
                several: asked.several,
            });
            let questions = questions.collect();
            (String::new(), AskedWhat::Questions { questions })
        }
        RequestKind::Unknown => (String::new(), AskedWhat::Unknown),
    };
    AskedView {
        id: request.id.clone(),
        question: words::question(&request.what).to_owned(),
        why,
        what,
    }
}

fn asked_step(asked: &AskedStep) -> AskedStepView {
    let change = asked.step.change.as_ref();
    let text = |kind, text: String| TalkLine {
        kind,
        number: 0,
        text: text.replace('\t', "    "),
    };
    let lines = words::asked(asked).into_iter().map(|line| match line {
        Asked::Name(name) => text(LineKind::Name, name),
        Asked::Text(words) => text(LineKind::Text, words),
        Asked::Change(line) => changed_line(&line),
    });
    AskedStepView {
        file: change.map_or_else(String::new, |_| words::main(&asked.step)),
        added: change.map_or(0, |change| change.added),
        removed: change.map_or(0, |change| change.removed),
        lines: lines.collect(),
        left: match asked.left {
            0 => String::new(),
            left => words::left(left),
        },
    }
}

/// A time, in milliseconds, as it is read: "1 min 12 s".
#[uniffi::export]
pub fn time_in_words(ms: u64) -> String {
    words::time(ms)
}
