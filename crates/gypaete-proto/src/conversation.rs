//! A conversation with an agent that runs without its terminal (ADR 0072):
//! the thread of what was said and done, and what is so at the moment.
//! Nothing here is of one agent.

use crate::changes::{line_from_wire, line_to_wire};
use crate::message::{
    choice_from_wire, choice_to_wire, error_from_wire, error_to_wire, model_from_wire,
    model_to_wire,
};
use crate::{AgentChoice, AgentModel, ChangedLine, ErrorReply, wire};

/// What a client asks of the conversation of a session it is attached to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConversationRequest {
    /// Answered with [`ConversationReply::Update`] once there is something
    /// the client, which has `seen` of this `run`, does not have.
    Next {
        run: u64,
        seen: u64,
    },
    /// The entries before one. Answered with [`ConversationReply::Update`].
    ReadEntries {
        before: u64,
    },
    /// All a step gave. Answered with [`ConversationReply::Output`].
    ReadOutput {
        entry: u64,
    },
    /// All of the step a request is about ([`AgentRequest::id`]). Answered
    /// with [`ConversationReply::Asked`].
    ReadAsked(String),
    /// What follows is answered with [`ConversationReply::Ok`].
    Say(Say),
    /// What was said with this key and is not read yet.
    TakeBack(String),
    Interrupt,
    Answer {
        id: String,
        answer: RequestAnswer,
    },
    /// Empty fields are left as they are.
    SetChoice(AgentChoice),
    /// [`Mode::name`].
    SetMode(String),
    /// [`BackgroundTask::id`].
    StopTask(String),
    /// A request this version does not know.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConversationReply {
    Ok,
    Error(ErrorReply),
    Update(Box<ConversationUpdate>),
    Output {
        text: String,
        cut: bool,
    },
    Asked(Box<AskedStep>),
    /// A reply this version does not know.
    Unknown,
}

/// What a message of the user is sent with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Say {
    /// Chosen by the client, and like no other: what was received already is
    /// not said again.
    pub key: String,
    pub text: String,
    pub pictures: Vec<SaidPicture>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaidPicture {
    /// As `image/png`.
    pub media_type: String,
    pub data: Vec<u8>,
}

/// What the user answers to an [`AgentRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestAnswer {
    /// `always`: and what [`AskedStep::always`] says, from then on.
    Allowed { always: bool },
    /// What to do instead. Empty: the agent stops there.
    Refused(String),
    /// One for each question, in their order.
    Questions(Vec<ChosenAnswer>),
    /// An answer this version does not know.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChosenAnswer {
    /// The labels that were chosen.
    pub chosen: Vec<String>,
    /// What the user wrote instead, or besides.
    pub words: String,
}

/// What changed since the state a client has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationUpdate {
    /// Which run of the host it is from.
    pub run: u64,
    /// Goes up with each change. 0 for entries that were read apart.
    pub number: u64,
    /// Forget what was received before.
    pub whole: bool,
    /// There are entries before the first of `entries`.
    pub older: bool,
    /// Those that are new or changed: they take the place of those the
    /// client has under their identifiers.
    pub entries: Vec<Entry>,
    /// What was added to texts the client has.
    pub added: Vec<TextAdded>,
    pub removed: Vec<u64>,
    /// `None` when it did not change. So are the abilities.
    pub state: Option<ConversationState>,
    pub abilities: Option<ConversationAbilities>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextAdded {
    pub entry: u64,
    /// How many bytes of it the client has, if it missed nothing.
    pub at: u64,
    pub text: String,
}

/// One thing of the thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Goes up from one to the next, and is never used again.
    pub id: u64,
    /// When it began, in milliseconds since the Unix epoch.
    pub unix_ms: u64,
    /// The step it was done for, by the agent that step started. 0 for what
    /// is between the user and the agent itself.
    pub within: u64,
    pub what: EntryKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Said(SaidByUser),
    Words {
        /// In Markdown.
        text: String,
        /// It is still being written.
        open: bool,
    },
    Step(Step),
    Ended {
        how: TurnEnd,
        /// Why, when it failed.
        words: String,
        took_ms: u64,
    },
    Notice {
        kind: NoticeKind,
        /// What is said of it; can be empty.
        words: String,
    },
    /// Something this version does not know.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaidByUser {
    /// [`Say::key`]; empty when it was not said with one.
    pub key: String,
    pub text: String,
    /// How many pictures went with it.
    pub pictures: u32,
}

/// Something the agent did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub state: StepState,
    /// What it is about, in a few words.
    pub what: String,
    /// All of it, when that is more.
    pub detail: String,
    /// The start of what it gave, or why it failed. For one that read a file,
    /// how much of it in a few words, such as "118 lines".
    pub output: String,
    pub more_output: bool,
    pub change: Option<StepChange>,
    /// 0 until it ended.
    pub ended_unix_ms: u64,
    /// What the agent calls what it used.
    pub tool: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StepKind {
    #[default]
    Other,
    Read,
    Search,
    Change,
    Command,
    Web,
    /// It started another agent.
    Agent,
    /// It asked the user something.
    Ask,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepState {
    /// Not known.
    #[default]
    None,
    Running,
    Done,
    Failed,
    /// It was not done: the user refused, or stopped the turn.
    Refused,
    /// It goes on in the background.
    Left,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepChange {
    /// From the top of where the session runs when it is in there.
    pub path: String,
    pub added: u64,
    pub removed: u64,
    pub lines: Vec<ChangedLine>,
    /// There were more lines.
    pub more: bool,
    /// The file was not there.
    pub created: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnEnd {
    #[default]
    Done,
    Interrupted,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeKind {
    /// Its words are all there is.
    #[default]
    Other,
    /// What came before was summed up for the agent.
    SummedUp,
    /// The agent has forgotten what came before.
    Cleared,
    /// It went on in the terminal of the agent, where what was said is.
    InTerminal,
    /// The program of the agent was started again.
    StartedAgain,
}

/// What is so at the moment, besides the thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationState {
    /// Since when the agent is at its turn. 0 when it is not.
    pub turn_unix_ms: u64,
    /// What it cannot go on without, the oldest first.
    pub requests: Vec<AgentRequest>,
    pub background: Vec<BackgroundTask>,
    /// What was said and the agent has not read.
    pub unread: Vec<SaidByUser>,
    pub choice: AgentChoice,
    /// [`Mode::name`].
    pub mode: String,
    /// How much of what it can hold is taken, in hundredths. 0 when it is
    /// not known.
    pub filled: u32,
    /// Why nothing more can be said. Empty while its program runs.
    pub over: String,
    /// The program has answered.
    pub ready: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackgroundTask {
    pub id: String,
    pub what: String,
    pub started_unix_ms: u64,
    /// It is another agent.
    pub agent: bool,
    /// The step that started it. 0 when it is not known.
    pub entry: u64,
}

/// What the agent asks of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRequest {
    pub id: String,
    /// As [`Entry::within`].
    pub within: u64,
    /// The entry of the step it is about, which is not under way until it is
    /// answered; 0 when there is none.
    pub entry: u64,
    pub what: RequestKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Step(Box<AskedStep>),
    Questions(Vec<AskedQuestion>),
    /// A plan to approve, in Markdown.
    Plan(String),
    /// Something this version does not know.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AskedStep {
    pub step: Step,
    /// Why it is asked; can be empty.
    pub why: String,
    /// What can be allowed from then on. Empty when it is not proposed.
    pub always: String,
    /// What else the agent gives it, which is not in `step`. All of it is
    /// what is allowed: all of it is to be shown.
    pub given: Vec<Given>,
    /// How many lines of all this are not here, or not whole:
    /// [`ConversationRequest::ReadAsked`] has them.
    pub left: u64,
}

/// Something that is given to what an agent uses, by the name it has there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AskedQuestion {
    pub title: String,
    pub question: String,
    pub choices: Vec<AskedChoice>,
    /// Several can be chosen.
    pub several: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AskedChoice {
    pub label: String,
    pub about: String,
}

/// What the agent can be asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationAbilities {
    pub models: Vec<AgentModel>,
    pub modes: Vec<Mode>,
    pub commands: Vec<AgentCommand>,
}

/// How far an agent goes without asking.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub name: String,
    pub label: String,
    pub about: String,
}

/// What the agent does when a message starts with `/` and this name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentCommand {
    pub name: String,
    pub about: String,
    /// What is written after it, as a hint.
    pub takes: String,
}

// -------------------------------------------------------------- Conversions

pub(crate) fn request_to_wire(request: &ConversationRequest) -> wire::ConversationRequest {
    use wire::conversation_request::Body;
    let body = match request {
        ConversationRequest::Next { run, seen } => Body::Next(wire::NextConversation {
            run: *run,
            seen: *seen,
        }),
        ConversationRequest::ReadEntries { before } => {
            Body::ReadEntries(wire::ReadEntries { before: *before })
        }
        ConversationRequest::ReadOutput { entry } => {
            Body::ReadOutput(wire::ReadOutput { entry: *entry })
        }
        ConversationRequest::ReadAsked(id) => Body::ReadAsked(id.clone()),
        ConversationRequest::Say(say) => Body::Say(wire::Say {
            key: say.key.clone(),
            text: say.text.clone(),
            pictures: say
                .pictures
                .iter()
                .map(|picture| wire::SaidPicture {
                    media_type: picture.media_type.clone(),
                    data: picture.data.clone(),
                })
                .collect(),
        }),
        ConversationRequest::TakeBack(key) => Body::TakeBack(key.clone()),
        ConversationRequest::Interrupt => Body::Interrupt(wire::Interrupt {}),
        ConversationRequest::Answer { id, answer } => Body::Answer(wire::AnswerRequest {
            id: id.clone(),
            answer: answer_to_wire(answer),
        }),
        ConversationRequest::SetChoice(choice) => Body::SetChoice(choice_to_wire(choice)),
        ConversationRequest::SetMode(mode) => Body::SetMode(mode.clone()),
        ConversationRequest::StopTask(id) => Body::StopTask(id.clone()),
        ConversationRequest::Unknown => return wire::ConversationRequest::default(),
    };
    wire::ConversationRequest { body: Some(body) }
}

pub(crate) fn request_from_wire(request: wire::ConversationRequest) -> ConversationRequest {
    use wire::conversation_request::Body;
    match request.body {
        Some(Body::Next(next)) => ConversationRequest::Next {
            run: next.run,
            seen: next.seen,
        },
        Some(Body::ReadEntries(read)) => ConversationRequest::ReadEntries {
            before: read.before,
        },
        Some(Body::ReadOutput(read)) => ConversationRequest::ReadOutput { entry: read.entry },
        Some(Body::ReadAsked(id)) => ConversationRequest::ReadAsked(id),
        Some(Body::Say(say)) => ConversationRequest::Say(Say {
            key: say.key,
            text: say.text,
            pictures: say
                .pictures
                .into_iter()
                .map(|picture| SaidPicture {
                    media_type: picture.media_type,
                    data: picture.data,
                })
                .collect(),
        }),
        Some(Body::TakeBack(key)) => ConversationRequest::TakeBack(key),
        Some(Body::Interrupt(_)) => ConversationRequest::Interrupt,
        Some(Body::Answer(answer)) => ConversationRequest::Answer {
            id: answer.id,
            answer: answer_from_wire(answer.answer),
        },
        Some(Body::SetChoice(choice)) => ConversationRequest::SetChoice(choice_from_wire(choice)),
        Some(Body::SetMode(mode)) => ConversationRequest::SetMode(mode),
        Some(Body::StopTask(id)) => ConversationRequest::StopTask(id),
        None => ConversationRequest::Unknown,
    }
}

fn answer_to_wire(answer: &RequestAnswer) -> Option<wire::answer_request::Answer> {
    use wire::answer_request::Answer;
    Some(match answer {
        RequestAnswer::Allowed { always } => Answer::Allowed(wire::Allowed { always: *always }),
        RequestAnswer::Refused(words) => Answer::Refused(wire::Refused {
            words: words.clone(),
        }),
        RequestAnswer::Questions(answers) => Answer::Answers(wire::QuestionAnswers {
            answers: answers
                .iter()
                .map(|answer| wire::QuestionAnswer {
                    chosen: answer.chosen.clone(),
                    words: answer.words.clone(),
                })
                .collect(),
        }),
        RequestAnswer::Unknown => return None,
    })
}

fn answer_from_wire(answer: Option<wire::answer_request::Answer>) -> RequestAnswer {
    use wire::answer_request::Answer;
    match answer {
        Some(Answer::Allowed(allowed)) => RequestAnswer::Allowed {
            always: allowed.always,
        },
        Some(Answer::Refused(refused)) => RequestAnswer::Refused(refused.words),
        Some(Answer::Answers(answers)) => RequestAnswer::Questions(
            answers
                .answers
                .into_iter()
                .map(|answer| ChosenAnswer {
                    chosen: answer.chosen,
                    words: answer.words,
                })
                .collect(),
        ),
        None => RequestAnswer::Unknown,
    }
}

pub(crate) fn reply_to_wire(reply: &ConversationReply) -> wire::ConversationReply {
    use wire::conversation_reply::Body;
    let body = match reply {
        ConversationReply::Ok => Body::Ok(wire::Ok {}),
        ConversationReply::Error(error) => Body::Error(error_to_wire(error)),
        ConversationReply::Update(update) => Body::Update(update_to_wire(update)),
        ConversationReply::Output { text, cut } => Body::Output(wire::StepOutput {
            text: text.clone(),
            cut: *cut,
        }),
        ConversationReply::Asked(asked) => Body::Asked(asked_step_to_wire(asked)),
        ConversationReply::Unknown => return wire::ConversationReply::default(),
    };
    wire::ConversationReply { body: Some(body) }
}

pub(crate) fn reply_from_wire(reply: wire::ConversationReply) -> ConversationReply {
    use wire::conversation_reply::Body;
    match reply.body {
        Some(Body::Ok(_)) => ConversationReply::Ok,
        Some(Body::Error(error)) => ConversationReply::Error(error_from_wire(error)),
        Some(Body::Update(update)) => ConversationReply::Update(Box::new(update_from_wire(update))),
        Some(Body::Output(output)) => ConversationReply::Output {
            text: output.text,
            cut: output.cut,
        },
        Some(Body::Asked(asked)) => ConversationReply::Asked(Box::new(asked_step_from_wire(asked))),
        None => ConversationReply::Unknown,
    }
}

fn update_to_wire(update: &ConversationUpdate) -> wire::ConversationUpdate {
    wire::ConversationUpdate {
        run: update.run,
        number: update.number,
        whole: update.whole,
        older: update.older,
        entries: update.entries.iter().map(entry_to_wire).collect(),
        added: update
            .added
            .iter()
            .map(|added| wire::TextAdded {
                entry: added.entry,
                at: added.at,
                text: added.text.clone(),
            })
            .collect(),
        removed: update.removed.clone(),
        state: update.state.as_ref().map(state_to_wire),
        abilities: update.abilities.as_ref().map(abilities_to_wire),
    }
}

fn update_from_wire(update: wire::ConversationUpdate) -> ConversationUpdate {
    ConversationUpdate {
        run: update.run,
        number: update.number,
        whole: update.whole,
        older: update.older,
        entries: update.entries.into_iter().map(entry_from_wire).collect(),
        added: update
            .added
            .into_iter()
            .map(|added| TextAdded {
                entry: added.entry,
                at: added.at,
                text: added.text,
            })
            .collect(),
        removed: update.removed,
        state: update.state.map(state_from_wire),
        abilities: update.abilities.map(abilities_from_wire),
    }
}

fn entry_to_wire(entry: &Entry) -> wire::Entry {
    use wire::entry::What;
    let what = match &entry.what {
        EntryKind::Said(said) => Some(What::User(said_to_wire(said))),
        EntryKind::Words { text, open } => Some(What::Words(wire::AgentWords {
            text: text.clone(),
            open: *open,
        })),
        EntryKind::Step(step) => Some(What::Step(step_to_wire(step))),
        EntryKind::Ended {
            how,
            words,
            took_ms,
        } => Some(What::Ended(wire::TurnEnded {
            how: match how {
                TurnEnd::Done => wire::TurnEnd::Done,
                TurnEnd::Interrupted => wire::TurnEnd::Interrupted,
                TurnEnd::Failed => wire::TurnEnd::Failed,
            } as i32,
            words: words.clone(),
            took_ms: *took_ms,
        })),
        EntryKind::Notice { kind, words } => Some(What::Notice(wire::Notice {
            kind: match kind {
                NoticeKind::Other => wire::NoticeKind::Unspecified,
                NoticeKind::SummedUp => wire::NoticeKind::SummedUp,
                NoticeKind::Cleared => wire::NoticeKind::Cleared,
                NoticeKind::InTerminal => wire::NoticeKind::InTerminal,
                NoticeKind::StartedAgain => wire::NoticeKind::StartedAgain,
            } as i32,
            words: words.clone(),
        })),
        EntryKind::Unknown => None,
    };
    wire::Entry {
        id: entry.id,
        unix_ms: entry.unix_ms,
        within: entry.within,
        what,
    }
}

fn entry_from_wire(entry: wire::Entry) -> Entry {
    use wire::entry::What;
    let what = match entry.what {
        Some(What::User(said)) => EntryKind::Said(said_from_wire(said)),
        Some(What::Words(words)) => EntryKind::Words {
            text: words.text,
            open: words.open,
        },
        Some(What::Step(step)) => EntryKind::Step(step_from_wire(step)),
        Some(What::Ended(ended)) => EntryKind::Ended {
            how: match ended.how() {
                wire::TurnEnd::Unspecified | wire::TurnEnd::Done => TurnEnd::Done,
                wire::TurnEnd::Interrupted => TurnEnd::Interrupted,
                wire::TurnEnd::Failed => TurnEnd::Failed,
            },
            words: ended.words,
            took_ms: ended.took_ms,
        },
        Some(What::Notice(notice)) => EntryKind::Notice {
            kind: match notice.kind() {
                wire::NoticeKind::Unspecified => NoticeKind::Other,
                wire::NoticeKind::SummedUp => NoticeKind::SummedUp,
                wire::NoticeKind::Cleared => NoticeKind::Cleared,
                wire::NoticeKind::InTerminal => NoticeKind::InTerminal,
                wire::NoticeKind::StartedAgain => NoticeKind::StartedAgain,
            },
            words: notice.words,
        },
        None => EntryKind::Unknown,
    };
    Entry {
        id: entry.id,
        unix_ms: entry.unix_ms,
        within: entry.within,
        what,
    }
}

fn said_to_wire(said: &SaidByUser) -> wire::SaidByUser {
    wire::SaidByUser {
        key: said.key.clone(),
        text: said.text.clone(),
        pictures: said.pictures,
    }
}

fn said_from_wire(said: wire::SaidByUser) -> SaidByUser {
    SaidByUser {
        key: said.key,
        text: said.text,
        pictures: said.pictures,
    }
}

fn step_to_wire(step: &Step) -> wire::Step {
    wire::Step {
        kind: match step.kind {
            StepKind::Other => wire::StepKind::Unspecified,
            StepKind::Read => wire::StepKind::Read,
            StepKind::Search => wire::StepKind::Search,
            StepKind::Change => wire::StepKind::Change,
            StepKind::Command => wire::StepKind::Command,
            StepKind::Web => wire::StepKind::Web,
            StepKind::Agent => wire::StepKind::Agent,
            StepKind::Ask => wire::StepKind::Ask,
        } as i32,
        state: match step.state {
            StepState::None => wire::StepState::Unspecified,
            StepState::Running => wire::StepState::Running,
            StepState::Done => wire::StepState::Done,
            StepState::Failed => wire::StepState::Failed,
            StepState::Refused => wire::StepState::Refused,
            StepState::Left => wire::StepState::Left,
        } as i32,
        what: step.what.clone(),
        detail: step.detail.clone(),
        output: step.output.clone(),
        more_output: step.more_output,
        change: step.change.as_ref().map(|change| wire::StepChange {
            path: change.path.clone(),
            added: change.added,
            removed: change.removed,
            lines: change.lines.iter().map(line_to_wire).collect(),
            more: change.more,
            created: change.created,
        }),
        ended_unix_ms: step.ended_unix_ms,
        tool: step.tool.clone(),
    }
}

fn step_from_wire(step: wire::Step) -> Step {
    Step {
        kind: match step.kind() {
            wire::StepKind::Unspecified => StepKind::Other,
            wire::StepKind::Read => StepKind::Read,
            wire::StepKind::Search => StepKind::Search,
            wire::StepKind::Change => StepKind::Change,
            wire::StepKind::Command => StepKind::Command,
            wire::StepKind::Web => StepKind::Web,
            wire::StepKind::Agent => StepKind::Agent,
            wire::StepKind::Ask => StepKind::Ask,
        },
        state: match step.state() {
            wire::StepState::Unspecified => StepState::None,
            wire::StepState::Running => StepState::Running,
            wire::StepState::Done => StepState::Done,
            wire::StepState::Failed => StepState::Failed,
            wire::StepState::Refused => StepState::Refused,
            wire::StepState::Left => StepState::Left,
        },
        what: step.what,
        detail: step.detail,
        output: step.output,
        more_output: step.more_output,
        change: step.change.map(|change| StepChange {
            path: change.path,
            added: change.added,
            removed: change.removed,
            lines: change.lines.into_iter().map(line_from_wire).collect(),
            more: change.more,
            created: change.created,
        }),
        ended_unix_ms: step.ended_unix_ms,
        tool: step.tool,
    }
}

fn state_to_wire(state: &ConversationState) -> wire::ConversationState {
    wire::ConversationState {
        turn_unix_ms: state.turn_unix_ms,
        requests: state.requests.iter().map(asked_to_wire).collect(),
        background: state
            .background
            .iter()
            .map(|task| wire::BackgroundTask {
                id: task.id.clone(),
                what: task.what.clone(),
                started_unix_ms: task.started_unix_ms,
                agent: task.agent,
                entry: task.entry,
            })
            .collect(),
        unread: state.unread.iter().map(said_to_wire).collect(),
        choice: Some(choice_to_wire(&state.choice)),
        mode: state.mode.clone(),
        filled: state.filled,
        over: state.over.clone(),
        ready: state.ready,
    }
}

fn state_from_wire(state: wire::ConversationState) -> ConversationState {
    ConversationState {
        turn_unix_ms: state.turn_unix_ms,
        requests: state.requests.into_iter().map(asked_from_wire).collect(),
        background: state
            .background
            .into_iter()
            .map(|task| BackgroundTask {
                id: task.id,
                what: task.what,
                started_unix_ms: task.started_unix_ms,
                agent: task.agent,
                entry: task.entry,
            })
            .collect(),
        unread: state.unread.into_iter().map(said_from_wire).collect(),
        choice: state.choice.map(choice_from_wire).unwrap_or_default(),
        mode: state.mode,
        filled: state.filled,
        over: state.over,
        ready: state.ready,
    }
}

fn asked_step_to_wire(asked: &AskedStep) -> wire::AskedStep {
    let given = asked.given.iter().map(|given| wire::Given {
        name: given.name.clone(),
        value: given.value.clone(),
    });
    wire::AskedStep {
        step: Some(step_to_wire(&asked.step)),
        why: asked.why.clone(),
        always: asked.always.clone(),
        given: given.collect(),
        left: asked.left,
    }
}

fn asked_step_from_wire(asked: wire::AskedStep) -> AskedStep {
    let given = asked.given.into_iter().map(|given| Given {
        name: given.name,
        value: given.value,
    });
    AskedStep {
        step: asked.step.map(step_from_wire).unwrap_or_default(),
        why: asked.why,
        always: asked.always,
        given: given.collect(),
        left: asked.left,
    }
}

fn asked_to_wire(request: &AgentRequest) -> wire::AgentRequest {
    use wire::agent_request::What;
    let what = match &request.what {
        RequestKind::Step(asked) => Some(What::Step(asked_step_to_wire(asked))),
        RequestKind::Questions(questions) => Some(What::Questions(wire::AskedQuestions {
            questions: questions
                .iter()
                .map(|question| wire::AskedQuestion {
                    title: question.title.clone(),
                    question: question.question.clone(),
                    choices: question
                        .choices
                        .iter()
                        .map(|choice| wire::AskedChoice {
                            label: choice.label.clone(),
                            about: choice.about.clone(),
                        })
                        .collect(),
                    several: question.several,
                })
                .collect(),
        })),
        RequestKind::Plan(plan) => Some(What::Plan(plan.clone())),
        RequestKind::Unknown => None,
    };
    wire::AgentRequest {
        id: request.id.clone(),
        within: request.within,
        entry: request.entry,
        what,
    }
}

fn asked_from_wire(request: wire::AgentRequest) -> AgentRequest {
    use wire::agent_request::What;
    let what = match request.what {
        Some(What::Step(asked)) => RequestKind::Step(Box::new(asked_step_from_wire(asked))),
        Some(What::Questions(asked)) => RequestKind::Questions(
            asked
                .questions
                .into_iter()
                .map(|question| AskedQuestion {
                    title: question.title,
                    question: question.question,
                    choices: question
                        .choices
                        .into_iter()
                        .map(|choice| AskedChoice {
                            label: choice.label,
                            about: choice.about,
                        })
                        .collect(),
                    several: question.several,
                })
                .collect(),
        ),
        Some(What::Plan(plan)) => RequestKind::Plan(plan),
        None => RequestKind::Unknown,
    };
    AgentRequest {
        id: request.id,
        within: request.within,
        entry: request.entry,
        what,
    }
}

fn abilities_to_wire(abilities: &ConversationAbilities) -> wire::ConversationAbilities {
    wire::ConversationAbilities {
        models: abilities.models.iter().map(model_to_wire).collect(),
        modes: abilities
            .modes
            .iter()
            .map(|mode| wire::Mode {
                name: mode.name.clone(),
                label: mode.label.clone(),
                about: mode.about.clone(),
            })
            .collect(),
        commands: abilities
            .commands
            .iter()
            .map(|command| wire::AgentCommand {
                name: command.name.clone(),
                about: command.about.clone(),
                takes: command.takes.clone(),
            })
            .collect(),
    }
}

fn abilities_from_wire(abilities: wire::ConversationAbilities) -> ConversationAbilities {
    ConversationAbilities {
        models: abilities.models.into_iter().map(model_from_wire).collect(),
        modes: abilities
            .modes
            .into_iter()
            .map(|mode| Mode {
                name: mode.name,
                label: mode.label,
                about: mode.about,
            })
            .collect(),
        commands: abilities
            .commands
            .into_iter()
            .map(|command| AgentCommand {
                name: command.name,
                about: command.about,
                takes: command.takes,
            })
            .collect(),
    }
}

/// How a host keeps entries on the disk: as they are sent, one after the
/// other, each with its length before it.
pub fn entry_to_bytes(entry: &Entry) -> Vec<u8> {
    use prost::Message as _;
    entry_to_wire(entry).encode_length_delimited_to_vec()
}

/// Reads entries back, up to what is not one: the end of a file that was
/// being written when the machine stopped.
pub fn entries_from_bytes(mut bytes: &[u8]) -> Vec<Entry> {
    use prost::Message as _;
    let mut entries = Vec::new();
    while !bytes.is_empty() {
        match wire::Entry::decode_length_delimited(&mut bytes) {
            Ok(entry) => entries.push(entry_from_wire(entry)),
            Err(_) => break,
        }
    }
    entries
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{ErrorCode, LineChange};

    fn step() -> Step {
        Step {
            kind: StepKind::Change,
            state: StepState::Done,
            what: "src/lib.rs".to_owned(),
            detail: "all of it".to_owned(),
            output: "done".to_owned(),
            more_output: true,
            change: Some(StepChange {
                path: "src/lib.rs".to_owned(),
                added: 1,
                removed: 2,
                lines: vec![ChangedLine {
                    kind: LineChange::Added,
                    old: 0,
                    new: 3,
                    text: "let one = 1;".to_owned(),
                    cut: false,
                }],
                more: true,
                created: true,
            }),
            ended_unix_ms: 12,
            tool: "Edit".to_owned(),
        }
    }

    fn asked_step() -> AskedStep {
        AskedStep {
            step: step(),
            why: "to build".to_owned(),
            always: "cargo build".to_owned(),
            given: vec![Given {
                name: "timeout".to_owned(),
                value: "60".to_owned(),
            }],
            left: 7,
        }
    }

    pub(crate) fn requests() -> Vec<ConversationRequest> {
        let answer = |answer| ConversationRequest::Answer {
            id: "r1".to_owned(),
            answer,
        };
        vec![
            ConversationRequest::Next { run: 4, seen: 9 },
            ConversationRequest::ReadEntries { before: 12 },
            ConversationRequest::ReadOutput { entry: 3 },
            ConversationRequest::ReadAsked("r1".to_owned()),
            ConversationRequest::Say(Say {
                key: "k".to_owned(),
                text: "Hello\nthere".to_owned(),
                pictures: vec![SaidPicture {
                    media_type: "image/png".to_owned(),
                    data: vec![1, 2, 3],
                }],
            }),
            ConversationRequest::TakeBack("k".to_owned()),
            ConversationRequest::Interrupt,
            answer(RequestAnswer::Allowed { always: true }),
            answer(RequestAnswer::Refused("not that".to_owned())),
            answer(RequestAnswer::Questions(vec![ChosenAnswer {
                chosen: vec!["A".to_owned()],
                words: "and more".to_owned(),
            }])),
            answer(RequestAnswer::Unknown),
            ConversationRequest::SetChoice(AgentChoice {
                agent: String::new(),
                model: "opus".to_owned(),
                effort: "high".to_owned(),
            }),
            ConversationRequest::SetMode("plan".to_owned()),
            ConversationRequest::StopTask("b1".to_owned()),
            ConversationRequest::Unknown,
        ]
    }

    fn entries() -> Vec<Entry> {
        let kinds = [
            EntryKind::Said(SaidByUser {
                key: "k".to_owned(),
                text: "Hello".to_owned(),
                pictures: 1,
            }),
            EntryKind::Words {
                text: "**Hi**".to_owned(),
                open: true,
            },
            EntryKind::Step(step()),
            EntryKind::Ended {
                how: TurnEnd::Failed,
                words: "no network".to_owned(),
                took_ms: 1200,
            },
            EntryKind::Notice {
                kind: NoticeKind::SummedUp,
                words: String::new(),
            },
            EntryKind::Unknown,
        ];
        (1..)
            .zip(kinds)
            .map(|(id, what)| Entry {
                id,
                unix_ms: 1000 + id,
                within: id / 3,
                what,
            })
            .collect()
    }

    pub(crate) fn replies() -> Vec<ConversationReply> {
        let request = |what| AgentRequest {
            id: "r".to_owned(),
            within: 2,
            entry: 4,
            what,
        };
        vec![
            ConversationReply::Ok,
            ConversationReply::Error(ErrorReply::new(ErrorCode::Failed, "no")),
            ConversationReply::Asked(Box::new(asked_step())),
            ConversationReply::Output {
                text: "a long one".to_owned(),
                cut: true,
            },
            ConversationReply::Unknown,
            ConversationReply::Update(Box::default()),
            ConversationReply::Update(Box::new(ConversationUpdate {
                run: 1,
                number: 2,
                whole: true,
                older: true,
                entries: entries(),
                added: vec![TextAdded {
                    entry: 2,
                    at: 6,
                    text: " you".to_owned(),
                }],
                removed: vec![4],
                state: Some(ConversationState {
                    turn_unix_ms: 5,
                    requests: vec![
                        request(RequestKind::Step(Box::new(asked_step()))),
                        request(RequestKind::Questions(vec![AskedQuestion {
                            title: "Color".to_owned(),
                            question: "Which one?".to_owned(),
                            choices: vec![AskedChoice {
                                label: "Blue".to_owned(),
                                about: "as the sky".to_owned(),
                            }],
                            several: true,
                        }])),
                        request(RequestKind::Plan("# A plan".to_owned())),
                        request(RequestKind::Unknown),
                    ],
                    background: vec![BackgroundTask {
                        id: "b1".to_owned(),
                        what: "the tests".to_owned(),
                        started_unix_ms: 3,
                        agent: true,
                        entry: 3,
                    }],
                    unread: vec![SaidByUser::default()],
                    choice: AgentChoice::default(),
                    mode: "auto".to_owned(),
                    filled: 12,
                    over: "it ended".to_owned(),
                    ready: true,
                }),
                abilities: Some(ConversationAbilities {
                    models: vec![AgentModel {
                        name: "opus".to_owned(),
                        ..AgentModel::default()
                    }],
                    modes: vec![Mode {
                        name: "plan".to_owned(),
                        label: "Plan".to_owned(),
                        about: "writes nothing".to_owned(),
                    }],
                    commands: vec![AgentCommand {
                        name: "compact".to_owned(),
                        about: "sums up".to_owned(),
                        takes: "[what]".to_owned(),
                    }],
                }),
            })),
        ]
    }

    #[test]
    fn requests_and_replies_come_back_as_they_were_sent() {
        for request in requests() {
            assert_eq!(request_from_wire(request_to_wire(&request)), request);
        }
        for reply in replies() {
            assert_eq!(reply_from_wire(reply_to_wire(&reply)), reply);
        }
    }

    #[test]
    fn entries_are_read_back_up_to_what_was_cut() {
        let entries = entries();
        let bytes: Vec<u8> = entries.iter().flat_map(entry_to_bytes).collect();
        assert_eq!(entries_from_bytes(&bytes), entries);
        let kept = entries_from_bytes(&bytes[..bytes.len() - 1]);
        assert_eq!(kept, entries[..entries.len() - 1]);
        assert!(entries_from_bytes(&[]).is_empty());
    }
}
