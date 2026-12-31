//! What agents ask the user, what they tell them, and what the user follows
//! (ADR 0043 and 0049).

use crate::decisions::{self, AnswerDecision, DecisionAnswer};
use crate::framing::ProtocolError;
use crate::message::{SessionId, name_of_session, session_id_from_wire, session_named};
use crate::wire;

/// A request about what waits for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestionRequest {
    /// Answered with [`crate::ServerReply::Questions`].
    List,
    /// The agent of a session asks its user something. It replaces what the
    /// same session asked under the same title and that is not answered.
    /// Answered with [`crate::ServerReply::Number`] once it is on disk.
    Ask {
        session: SessionId,
        ask: Ask,
    },
    /// The user answers a question. Answered with [`crate::ServerReply::Ok`]
    /// once it is on disk.
    Answer {
        id: u64,
        /// One for each query, in their order.
        answers: Vec<QueryAnswer>,
        /// The session whose agent is given it; `None` when the user passes
        /// it on by themselves.
        to: Option<SessionId>,
    },
    /// The user answered in the terminal, and the agent of the session says
    /// what.
    AnsweredInTerminal {
        session: SessionId,
        id: u64,
        answer: String,
    },
    Change {
        id: u64,
        change: QuestionChange,
    },
    /// The text of what goes with a question, or of a sheet. Answered with
    /// [`crate::ServerReply::Document`].
    ReadDocument(u64),
    /// Writes down something to come back to: the user, about a repository,
    /// or the agent of a session, about its own.
    Follow {
        session: Option<SessionId>,
        repository: String,
        text: String,
    },
    TickFollowUp {
        id: u64,
        done: bool,
    },
    /// The agent of a session explains something to its user, on a sheet.
    /// It replaces what the same session told under the same title.
    /// Answered with [`crate::ServerReply::Number`] once it is on disk.
    Tell {
        session: SessionId,
        tell: Tell,
    },
    /// The user had these sheets on the screen. Answered with
    /// [`crate::ServerReply::Ok`].
    Seen(Vec<u64>),
    /// The agent of a session takes back a question it asked, which is still
    /// open: it is not the user's decision. Answered with
    /// [`crate::ServerReply::Ok`] once it is on disk.
    Withdraw {
        session: SessionId,
        id: u64,
        /// Why, in one line.
        reason: String,
    },
    /// The user decided something that is written in the files of a
    /// repository. Answered with [`crate::ServerReply::Number`] once it is on
    /// disk.
    Decide(Box<AnswerDecision>),
    /// The answer of this number is not to be given after all. Answered with
    /// [`crate::ServerReply::Ok`], or refused once it is given.
    TakeBackDecision(u64),
}

/// What the user does with a question besides answering it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionChange {
    /// The answer is not to be written after all. Refused once it is.
    TakeBack,
    /// They do not answer it.
    PutAway,
    /// They do after all.
    BringBack,
}

/// What an agent asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    /// In one line.
    pub title: String,
    /// What the user has to know to answer.
    pub context: String,
    /// Answered together.
    pub queries: Vec<Query>,
    /// What there is to read before answering.
    pub document: Option<Document>,
    /// A question the same session asked, still open, that this one takes
    /// the place of.
    pub replaces: Option<u64>,
}

/// One question of an [`Ask`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// May be empty when it is the only one: the title says it.
    pub text: String,
    /// Why it is asked; may be empty.
    pub why: String,
    pub choices: Vec<String>,
    /// Which of the choices is recommended.
    pub recommended: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    /// The name of its file.
    pub name: String,
    pub text: String,
    /// Where it was read, as an absolute path, when an agent asks: the
    /// daemon tells it when the file is no longer what was asked. Empty
    /// otherwise.
    pub path: String,
}

/// What the user answers to a [`Query`]: a choice, words of their own, or
/// both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryAnswer {
    /// Which of the choices.
    pub choice: Option<usize>,
    pub note: String,
}

impl QueryAnswer {
    pub fn is_empty(&self) -> bool {
        self.choice.is_none() && self.note.trim().is_empty()
    }
}

/// What was asked of the user, until long after they answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Question {
    /// Given by the daemon: no two have the same.
    pub id: u64,
    /// The session that asks. It may be closed since.
    pub session: Option<SessionId>,
    /// The one whose agent is given the answer, once there is one.
    pub to: Option<SessionId>,
    /// Where the session that asks was, and its agent, as they were then.
    pub repository: String,
    pub worktree: String,
    pub agent: String,
    pub title: String,
    pub context: String,
    pub queries: Vec<Query>,
    /// The name of the document that goes with it; empty for none.
    pub document: String,
    pub answers: Vec<QueryAnswer>,
    pub step: QuestionStep,
    pub asked_unix_ms: u64,
    /// When it came to this step.
    pub step_unix_ms: u64,
    /// The question this one took the place of.
    pub replaces: Option<u64>,
    /// The file of its document was no longer what was asked, the last time
    /// the turn of its agent ended: what is kept is the text that was asked.
    pub document_changed: bool,
    /// The agent that has the answer is no longer at work since: what it is
    /// about was written down by now, or is not going to be.
    pub let_go: bool,
}

/// How far a [`Question`] is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum QuestionStep {
    /// From a newer daemon: this version cannot tell.
    #[default]
    Unknown,
    /// The user has not answered.
    Open,
    /// They did, and their answer is not written yet, for this reason.
    Held(String),
    /// It was written to the agent, which has not started on it.
    Written,
    /// The agent started on it.
    Taken,
    /// The user answered in the terminal, in these words.
    InTerminal(String),
    /// The user passed the answer on by themselves.
    ByHand,
    /// The user put it away without an answer.
    PutAway,
    /// The agent that asked took it back, for this reason.
    Withdrawn(String),
    /// The agent that asked put this question in its place.
    Replaced(u64),
}

impl QuestionStep {
    /// Whether there is nothing left to do about it.
    pub fn is_over(&self) -> bool {
        match self {
            Self::Taken
            | Self::InTerminal(_)
            | Self::ByHand
            | Self::PutAway
            | Self::Withdrawn(_)
            | Self::Replaced(_) => true,
            Self::Unknown | Self::Open | Self::Held(_) | Self::Written => false,
        }
    }
}

impl Question {
    /// Whether it waits for the user to answer.
    pub fn is_open(&self) -> bool {
        self.step == QuestionStep::Open
    }

    /// Each question with its answer, in words: what an agent is given, and
    /// what is copied.
    pub fn answers_in_words(&self) -> String {
        let one = |(index, (query, answer)): (usize, (&Query, &QueryAnswer))| {
            let mut words = String::new();
            if !query.text.is_empty() {
                if self.queries.len() > 1 {
                    words = format!("{}. ", index + 1);
                }
                words.push_str(&query.text);
                words.push('\n');
            }
            let choice = answer.choice.and_then(|choice| query.choices.get(choice));
            let note = answer.note.trim();
            match choice {
                Some(choice) if note.is_empty() => words + "Answer: " + choice,
                Some(choice) => words + "Answer: " + choice + "\nNote: " + note,
                None => words + "Answer: " + note,
            }
        };
        let answers: Vec<String> = self
            .queries
            .iter()
            .zip(&self.answers)
            .enumerate()
            .map(one)
            .collect();
        answers.join("\n\n")
    }
}

/// What an agent explains to its user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tell {
    /// In one line.
    pub title: String,
    /// Markdown.
    pub text: String,
}

/// What an agent told, without its text. Nothing waits for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sheet {
    /// Given by the daemon, among the numbers of the questions.
    pub id: u64,
    /// The session that told it. It may be closed since.
    pub session: Option<SessionId>,
    /// Where the session was, and its agent, as they were then.
    pub repository: String,
    pub worktree: String,
    pub agent: String,
    pub title: String,
    pub told_unix_ms: u64,
    /// When it was first on the screen.
    pub seen_unix_ms: Option<u64>,
}

/// Something the user wants to come back to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FollowUp {
    /// Given by the daemon: no two have the same.
    pub id: u64,
    pub repository: String,
    /// The worktree it was said in; empty for the main one, and when the
    /// user wrote it down themselves.
    pub worktree: String,
    /// The session it was said in; `None` when the user wrote it.
    pub session: Option<SessionId>,
    pub text: String,
    pub created_unix_ms: u64,
    /// `None` when it is not done.
    pub done_unix_ms: Option<u64>,
}

/// All that waits for the user, and what is kept of what did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionList {
    /// In the order they were asked.
    pub questions: Vec<Question>,
    /// In the order they were written down.
    pub follow_ups: Vec<FollowUp>,
    /// In the order they were told.
    pub sheets: Vec<Sheet>,
    /// What the user answered to what is written, in the order they did.
    pub decided: Vec<DecisionAnswer>,
}

// ------------------------------------------------------------- Conversions

/// The session a request is about, when it is about one, and the request.
pub(crate) fn request_to_wire(
    request: &QuestionRequest,
) -> (Option<&SessionId>, wire::QuestionRequest) {
    use wire::change_question::Change;
    use wire::question_request::Request;
    let (session, request) = match request {
        QuestionRequest::List => (None, Request::List(wire::ListQuestions {})),
        QuestionRequest::Ask { session, ask } => (Some(session), Request::Ask(ask_to_wire(ask))),
        QuestionRequest::Answer { id, answers, to } => (
            None,
            Request::Answer(wire::AnswerQuestion {
                id: *id,
                answers: answers.iter().map(answer_to_wire).collect(),
                to: name_of_session(to.as_ref()),
            }),
        ),
        QuestionRequest::AnsweredInTerminal {
            session,
            id,
            answer,
        } => (
            Some(session),
            Request::Answered(wire::AnsweredInTerminal {
                id: *id,
                answer: answer.clone(),
            }),
        ),
        QuestionRequest::Change { id, change } => (
            None,
            Request::Change(wire::ChangeQuestion {
                id: *id,
                change: match change {
                    QuestionChange::TakeBack => Change::TakeBack,
                    QuestionChange::PutAway => Change::PutAway,
                    QuestionChange::BringBack => Change::BringBack,
                } as i32,
            }),
        ),
        QuestionRequest::ReadDocument(id) => (None, Request::ReadDocument(*id)),
        QuestionRequest::Follow {
            session,
            repository,
            text,
        } => (
            session.as_ref(),
            Request::Follow(wire::Follow {
                repository: repository.clone(),
                text: text.clone(),
            }),
        ),
        QuestionRequest::TickFollowUp { id, done } => (
            None,
            Request::Tick(wire::TickFollowUp {
                id: *id,
                done: *done,
            }),
        ),
        QuestionRequest::Tell { session, tell } => (
            Some(session),
            Request::Tell(wire::Tell {
                title: tell.title.clone(),
                text: tell.text.clone(),
            }),
        ),
        QuestionRequest::Seen(ids) => (None, Request::Seen(wire::SeenSheets { ids: ids.clone() })),
        QuestionRequest::Withdraw {
            session,
            id,
            reason,
        } => (
            Some(session),
            Request::Withdraw(wire::Withdraw {
                id: *id,
                reason: reason.clone(),
            }),
        ),
        QuestionRequest::Decide(answer) => {
            (None, Request::Decide(decisions::answer_to_wire(answer)))
        }
        QuestionRequest::TakeBackDecision(id) => (None, Request::TakeBackDecision(*id)),
    };
    let request = wire::QuestionRequest {
        request: Some(request),
    };
    (session, request)
}

/// `None` for a request this version does not know. `session` gives the
/// session it is about, or says that there is none.
pub(crate) fn request_from_wire(
    request: wire::QuestionRequest,
    session: impl FnOnce() -> Result<SessionId, ProtocolError>,
) -> Result<Option<QuestionRequest>, ProtocolError> {
    use wire::change_question::Change;
    use wire::question_request::Request;
    let Some(request) = request.request else {
        return Ok(None);
    };
    Ok(Some(match request {
        Request::List(_) => QuestionRequest::List,
        Request::Ask(ask) => QuestionRequest::Ask {
            session: session()?,
            ask: ask_from_wire(ask),
        },
        Request::Answer(answer) => QuestionRequest::Answer {
            id: answer.id,
            answers: answer.answers.into_iter().map(answer_from_wire).collect(),
            to: session_named(answer.to),
        },
        Request::Answered(answered) => QuestionRequest::AnsweredInTerminal {
            session: session()?,
            id: answered.id,
            answer: answered.answer,
        },
        Request::Change(change) => QuestionRequest::Change {
            id: change.id,
            change: match change.change() {
                Change::TakeBack => QuestionChange::TakeBack,
                Change::PutAway => QuestionChange::PutAway,
                Change::BringBack => QuestionChange::BringBack,
                Change::Unspecified => return Ok(None),
            },
        },
        Request::ReadDocument(id) => QuestionRequest::ReadDocument(id),
        Request::Follow(follow) => QuestionRequest::Follow {
            session: session().ok(),
            repository: follow.repository,
            text: follow.text,
        },
        Request::Tick(tick) => QuestionRequest::TickFollowUp {
            id: tick.id,
            done: tick.done,
        },
        Request::Tell(tell) => QuestionRequest::Tell {
            session: session()?,
            tell: Tell {
                title: tell.title,
                text: tell.text,
            },
        },
        Request::Seen(seen) => QuestionRequest::Seen(seen.ids),
        Request::Withdraw(withdraw) => QuestionRequest::Withdraw {
            session: session()?,
            id: withdraw.id,
            reason: withdraw.reason,
        },
        Request::Decide(answer) => match decisions::answer_from_wire(answer) {
            Some(answer) => QuestionRequest::Decide(Box::new(answer)),
            None => return Ok(None),
        },
        Request::TakeBackDecision(id) => QuestionRequest::TakeBackDecision(id),
    }))
}

/// Counted from 1 on the wire, where 0 is for none.
fn index_to_wire(index: Option<usize>) -> u32 {
    index.map_or(0, |index| {
        u32::try_from(index).map_or(0, |index| index.saturating_add(1))
    })
}

fn index_from_wire(number: u32) -> Option<usize> {
    usize::try_from(number.checked_sub(1)?).ok()
}

fn ask_to_wire(ask: &Ask) -> wire::Ask {
    wire::Ask {
        title: ask.title.clone(),
        context: ask.context.clone(),
        queries: ask.queries.iter().map(query_to_wire).collect(),
        document: ask.document.as_ref().map(document_to_wire),
        replaces: ask.replaces.unwrap_or(0),
    }
}

fn ask_from_wire(ask: wire::Ask) -> Ask {
    Ask {
        title: ask.title,
        context: ask.context,
        queries: ask.queries.into_iter().map(query_from_wire).collect(),
        document: ask.document.map(document_from_wire),
        replaces: (ask.replaces != 0).then_some(ask.replaces),
    }
}

fn query_to_wire(query: &Query) -> wire::Query {
    wire::Query {
        text: query.text.clone(),
        why: query.why.clone(),
        choices: query.choices.clone(),
        recommended: index_to_wire(query.recommended),
    }
}

/// A recommendation that is none of the choices is none.
fn query_from_wire(query: wire::Query) -> Query {
    Query {
        recommended: index_from_wire(query.recommended)
            .filter(|index| *index < query.choices.len()),
        text: query.text,
        why: query.why,
        choices: query.choices,
    }
}

pub(crate) fn document_to_wire(document: &Document) -> wire::Document {
    wire::Document {
        name: document.name.clone(),
        text: document.text.clone(),
        path: document.path.clone(),
    }
}

pub(crate) fn document_from_wire(document: wire::Document) -> Document {
    Document {
        name: document.name,
        text: document.text,
        path: document.path,
    }
}

fn answer_to_wire(answer: &QueryAnswer) -> wire::QueryAnswer {
    wire::QueryAnswer {
        choice: index_to_wire(answer.choice),
        note: answer.note.clone(),
    }
}

fn answer_from_wire(answer: wire::QueryAnswer) -> QueryAnswer {
    QueryAnswer {
        choice: index_from_wire(answer.choice),
        note: answer.note,
    }
}

pub(crate) fn to_wire(list: &QuestionList) -> wire::QuestionList {
    wire::QuestionList {
        questions: list.questions.iter().map(question_to_wire).collect(),
        follow_ups: list
            .follow_ups
            .iter()
            .map(|one| wire::FollowUp {
                id: one.id,
                repository: one.repository.clone(),
                worktree: one.worktree.clone(),
                session: name_of_session(one.session.as_ref()),
                text: one.text.clone(),
                created_unix_ms: one.created_unix_ms,
                done_unix_ms: one.done_unix_ms.unwrap_or(0),
            })
            .collect(),
        sheets: list
            .sheets
            .iter()
            .map(|sheet| wire::Sheet {
                id: sheet.id,
                session: name_of_session(sheet.session.as_ref()),
                repository: sheet.repository.clone(),
                worktree: sheet.worktree.clone(),
                agent: sheet.agent.clone(),
                title: sheet.title.clone(),
                told_unix_ms: sheet.told_unix_ms,
                seen_unix_ms: sheet.seen_unix_ms.unwrap_or(0),
            })
            .collect(),
        decided: list
            .decided
            .iter()
            .map(decisions::decided_to_wire)
            .collect(),
    }
}

pub(crate) fn from_wire(list: wire::QuestionList) -> Result<QuestionList, ProtocolError> {
    Ok(QuestionList {
        questions: list
            .questions
            .into_iter()
            .map(question_from_wire)
            .collect::<Result<_, _>>()?,
        follow_ups: list
            .follow_ups
            .into_iter()
            .map(|one| FollowUp {
                id: one.id,
                repository: one.repository,
                worktree: one.worktree,
                session: session_named(one.session),
                text: one.text,
                created_unix_ms: one.created_unix_ms,
                done_unix_ms: (one.done_unix_ms != 0).then_some(one.done_unix_ms),
            })
            .collect(),
        sheets: list
            .sheets
            .into_iter()
            .map(|sheet| {
                Ok(Sheet {
                    id: sheet.id,
                    session: Some(session_id_from_wire(sheet.session)?),
                    repository: sheet.repository,
                    worktree: sheet.worktree,
                    agent: sheet.agent,
                    title: sheet.title,
                    told_unix_ms: sheet.told_unix_ms,
                    seen_unix_ms: (sheet.seen_unix_ms != 0).then_some(sheet.seen_unix_ms),
                })
            })
            .collect::<Result<_, ProtocolError>>()?,
        decided: list
            .decided
            .into_iter()
            .filter_map(decisions::decided_from_wire)
            .collect(),
    })
}

fn question_to_wire(question: &Question) -> wire::Question {
    use wire::question::Step;
    let (step, words) = match &question.step {
        QuestionStep::Unknown => (Step::Unspecified, ""),
        QuestionStep::Open => (Step::Open, ""),
        QuestionStep::Held(why) => (Step::Held, why.as_str()),
        QuestionStep::Written => (Step::Written, ""),
        QuestionStep::Taken => (Step::Taken, ""),
        QuestionStep::InTerminal(answer) => (Step::InTerminal, answer.as_str()),
        QuestionStep::ByHand => (Step::ByHand, ""),
        QuestionStep::PutAway => (Step::PutAway, ""),
        QuestionStep::Withdrawn(why) => (Step::Withdrawn, why.as_str()),
        QuestionStep::Replaced(_) => (Step::Replaced, ""),
    };
    wire::Question {
        id: question.id,
        session: name_of_session(question.session.as_ref()),
        to: name_of_session(question.to.as_ref()),
        repository: question.repository.clone(),
        worktree: question.worktree.clone(),
        agent: question.agent.clone(),
        title: question.title.clone(),
        context: question.context.clone(),
        queries: question.queries.iter().map(query_to_wire).collect(),
        document: question.document.clone(),
        answers: question.answers.iter().map(answer_to_wire).collect(),
        step: step as i32,
        words: words.to_owned(),
        asked_unix_ms: question.asked_unix_ms,
        replaced_by: match question.step {
            QuestionStep::Replaced(by) => by,
            _ => 0,
        },
        replaces: question.replaces.unwrap_or(0),
        document_changed: question.document_changed,
        step_unix_ms: question.step_unix_ms,
        let_go: question.let_go,
    }
}

fn question_from_wire(question: wire::Question) -> Result<Question, ProtocolError> {
    use wire::question::Step;
    let step = match question.step() {
        Step::Unspecified => QuestionStep::Unknown,
        Step::Open => QuestionStep::Open,
        Step::Held => QuestionStep::Held(question.words),
        Step::Written => QuestionStep::Written,
        Step::Taken => QuestionStep::Taken,
        Step::InTerminal => QuestionStep::InTerminal(question.words),
        Step::ByHand => QuestionStep::ByHand,
        Step::PutAway => QuestionStep::PutAway,
        Step::Withdrawn => QuestionStep::Withdrawn(question.words),
        Step::Replaced => QuestionStep::Replaced(question.replaced_by),
    };
    Ok(Question {
        id: question.id,
        session: Some(session_id_from_wire(question.session)?),
        to: session_named(question.to),
        repository: question.repository,
        worktree: question.worktree,
        agent: question.agent,
        title: question.title,
        context: question.context,
        queries: question.queries.into_iter().map(query_from_wire).collect(),
        document: question.document,
        answers: question.answers.into_iter().map(answer_from_wire).collect(),
        step,
        asked_unix_ms: question.asked_unix_ms,
        step_unix_ms: question.step_unix_ms,
        replaces: (question.replaces != 0).then_some(question.replaces),
        document_changed: question.document_changed,
        let_go: question.let_go,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn query(text: &str) -> Query {
        Query {
            text: text.to_owned(),
            why: "The history keeps a line for each.".to_owned(),
            choices: vec!["Yes".to_owned(), "No".to_owned()],
            recommended: Some(1),
        }
    }

    pub(crate) fn requests() -> Vec<QuestionRequest> {
        let session = SessionId::new("3");
        let ask = Ask {
            title: "Merge together".to_owned(),
            context: "Main moves without merge commits.\n\n- today".to_owned(),
            queries: vec![query("One commit each?"), Query::default()],
            document: Some(Document {
                name: "0043.md".to_owned(),
                text: "# ADR\n".to_owned(),
                path: "/src/docs/adr/0043.md".to_owned(),
            }),
            replaces: Some(5),
        };
        vec![
            QuestionRequest::List,
            QuestionRequest::Ask {
                session: session.clone(),
                ask,
            },
            QuestionRequest::Answer {
                id: 7,
                answers: vec![
                    QueryAnswer {
                        choice: Some(0),
                        note: String::new(),
                    },
                    QueryAnswer {
                        choice: None,
                        note: "Later.".to_owned(),
                    },
                ],
                to: Some(session.clone()),
            },
            QuestionRequest::Answer {
                id: 7,
                answers: Vec::new(),
                to: None,
            },
            QuestionRequest::AnsweredInTerminal {
                session: session.clone(),
                id: 7,
                answer: "Yes, for two of them.".to_owned(),
            },
            QuestionRequest::Change {
                id: 7,
                change: QuestionChange::TakeBack,
            },
            QuestionRequest::Change {
                id: 7,
                change: QuestionChange::PutAway,
            },
            QuestionRequest::Change {
                id: 7,
                change: QuestionChange::BringBack,
            },
            QuestionRequest::ReadDocument(7),
            QuestionRequest::Follow {
                session: Some(session),
                repository: String::new(),
                text: "Try the icon".to_owned(),
            },
            QuestionRequest::Follow {
                session: None,
                repository: "gypaete".to_owned(),
                text: "Push main".to_owned(),
            },
            QuestionRequest::TickFollowUp { id: 2, done: true },
            QuestionRequest::Tell {
                session: SessionId::new("3"),
                tell: Tell {
                    title: "Why each worktree compiles".to_owned(),
                    text: "| a | b |\n|---|---|\n".to_owned(),
                },
            },
            QuestionRequest::Seen(vec![4, 7]),
            QuestionRequest::Withdraw {
                session: SessionId::new("3"),
                id: 7,
                reason: "The user said more since.".to_owned(),
            },
            QuestionRequest::Decide(Box::new(AnswerDecision {
                decision: decisions::tests::decision(),
                elsewhere: true,
                choice: crate::DecisionChoice::Refuse,
                words: "Not in winter.".to_owned(),
                to: SessionId::new("3"),
                told: "I refuse.\n\nNot in winter.".to_owned(),
                given: true,
            })),
            QuestionRequest::TakeBackDecision(20),
        ]
    }

    pub(crate) fn list() -> QuestionList {
        let steps = [
            QuestionStep::Unknown,
            QuestionStep::Open,
            QuestionStep::Held("its agent is at work".to_owned()),
            QuestionStep::Written,
            QuestionStep::Taken,
            QuestionStep::InTerminal("Yes.".to_owned()),
            QuestionStep::ByHand,
            QuestionStep::PutAway,
            QuestionStep::Withdrawn("The user said more since.".to_owned()),
            QuestionStep::Replaced(11),
        ];
        let question = |(step, id): (QuestionStep, u64)| Question {
            id,
            session: Some(SessionId::new("3")),
            to: (id % 2 == 0).then(|| SessionId::new("4")),
            repository: "gypaete".to_owned(),
            worktree: "bones".to_owned(),
            agent: "claude".to_owned(),
            title: "Merge together".to_owned(),
            context: "# Title".to_owned(),
            queries: vec![query("One commit each?")],
            document: "0043.md".to_owned(),
            answers: vec![QueryAnswer {
                choice: Some(1),
                note: "And soon.".to_owned(),
            }],
            step,
            asked_unix_ms: 1_798_000_000_000,
            step_unix_ms: 1_798_000_000_001,
            replaces: (id % 3 == 0).then_some(id - 1),
            document_changed: id % 4 == 0,
            let_go: id % 5 == 0,
        };
        QuestionList {
            questions: steps.into_iter().zip(1..).map(question).collect(),
            follow_ups: vec![
                FollowUp {
                    id: 9,
                    repository: "gypaete".to_owned(),
                    worktree: "bones".to_owned(),
                    session: Some(SessionId::new("3")),
                    text: "Try the icon".to_owned(),
                    created_unix_ms: 1_798_000_000_000,
                    done_unix_ms: None,
                },
                FollowUp {
                    done_unix_ms: Some(1_798_000_000_001),
                    ..FollowUp::default()
                },
            ],
            sheets: vec![
                Sheet {
                    id: 10,
                    session: Some(SessionId::new("3")),
                    repository: "gypaete".to_owned(),
                    worktree: "bones".to_owned(),
                    agent: "claude".to_owned(),
                    title: "Why each worktree compiles".to_owned(),
                    told_unix_ms: 1_798_000_000_000,
                    seen_unix_ms: None,
                },
                Sheet {
                    id: 11,
                    session: Some(SessionId::new("4")),
                    seen_unix_ms: Some(1_798_000_000_002),
                    ..Sheet::default()
                },
            ],
            decided: decisions::tests::answers(),
        }
    }

    #[test]
    fn answers_are_said_with_what_they_answer() {
        let mut question = Question {
            queries: vec![query("One commit each?"), query("Then wait?")],
            answers: vec![
                QueryAnswer {
                    choice: Some(0),
                    note: " ".to_owned(),
                },
                QueryAnswer {
                    choice: Some(1),
                    note: "Until Monday.\n".to_owned(),
                },
            ],
            ..Question::default()
        };
        assert_eq!(
            question.answers_in_words(),
            "1. One commit each?\nAnswer: Yes\n\n2. Then wait?\nAnswer: No\nNote: Until Monday."
        );
        // The title says what the only one is about.
        question.queries = vec![Query::default()];
        question.answers = vec![QueryAnswer {
            choice: None,
            note: "Neither.".to_owned(),
        }];
        assert_eq!(question.answers_in_words(), "Answer: Neither.");
    }

    #[test]
    fn a_recommendation_of_nothing_is_none() {
        let wire = wire::Query {
            recommended: 3,
            ..query_to_wire(&query("One commit each?"))
        };
        assert_eq!(query_from_wire(wire).recommended, None);
    }

    #[test]
    fn a_change_from_a_newer_client_is_not_known() {
        let request = wire::QuestionRequest {
            request: Some(wire::question_request::Request::Change(
                wire::ChangeQuestion { id: 1, change: 99 },
            )),
        };
        let session = || Ok(SessionId::new("3"));
        assert_eq!(
            request_from_wire(request, session).expect("it is read"),
            None
        );
    }
}
