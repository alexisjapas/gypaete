//! What the files of a repository say its owner has to decide: the lines
//! `- Decide: ...` of its topics (ADR 0066) and the decision records that
//! are still proposed.

use crate::message::{SessionId, name_of_session, session_named};
use crate::wire;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecisionList {
    /// Those of the topics first, in the order of their names, then the
    /// records, the last one first.
    pub decisions: Vec<Decision>,
    /// How many files were not looked at and how many decisions are not
    /// told: too many, or it took too long.
    pub left_out: u64,
    /// What was decided here and can still wait in the main working tree of
    /// another computer, as [`Decision::key`] has it.
    pub settled: Vec<String>,
}

/// One decision that is written, and that nobody has to have asked about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// The name of the topic that has it. Empty for a record that no topic
    /// names, as the title, the purpose and the question.
    pub topic: String,
    pub topic_title: String,
    /// What the topic is for.
    pub purpose: String,
    /// In one line.
    pub question: String,
    /// What there is to read, from the top of the working tree; empty for
    /// none.
    pub document: String,
    /// When that is a record that is still proposed, its title.
    pub record_title: String,
    /// What that record says in short.
    pub short: String,
    /// What it changes for the owner, what is recommended and what happens if
    /// they refuse, in the words of whoever asked. Empty when nobody said.
    pub changes: String,
    pub recommended: String,
    pub refused: String,
    /// The worktree it was read in, by its name; empty for the main one.
    pub worktree: String,
    /// Another number when the text of the record is another one.
    pub edition: u64,
}

impl Decision {
    /// What tells it from the others of its repository: its topic and its
    /// question, or its document for a record that no topic names.
    pub fn key(&self) -> String {
        if self.question.is_empty() {
            self.document.clone()
        } else {
            format!("{}: {}", self.topic, self.question)
        }
    }

    /// Whether both are the same decision, be it that a topic names the
    /// record in one of them only. Two questions about one record are two.
    pub fn is(&self, other: &Self) -> bool {
        if !self.question.is_empty() && !other.question.is_empty() {
            return self.topic == other.topic && self.question == other.question;
        }
        !self.document.is_empty() && self.document == other.document
    }

    /// Whether whoever read one of them has read the other: what is asked,
    /// what is said of it, and the text of the record.
    pub fn reads_as(&self, other: &Self) -> bool {
        let read = |it: &Self| {
            let Self {
                question,
                document,
                record_title,
                changes,
                recommended,
                refused,
                ..
            } = it.clone();
            let texts = [
                question,
                document,
                record_title,
                changes,
                recommended,
                refused,
            ];
            (texts, it.edition)
        };
        read(self) == read(other)
    }
}

/// What the user says to a [`Decision`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionChoice {
    Accept,
    Refuse,
    /// What they wrote says it.
    Words,
}

/// The user decided something that is written: the daemon holds it until the
/// agent it is for can take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnswerDecision {
    /// As the user read it.
    pub decision: Decision,
    /// It is written in the repository of another computer than that of the
    /// session.
    pub elsewhere: bool,
    pub choice: DecisionChoice,
    /// What the user wrote; may be empty.
    pub words: String,
    /// The session whose agent is given it.
    pub to: SessionId,
    /// What that agent is told, as the user was shown it.
    pub told: String,
    /// The agent was started with it: there is nothing left to give.
    pub given: bool,
}

/// What became of an answer to a [`Decision`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionAnswer {
    /// Given by the daemon, among the numbers of the questions.
    pub id: u64,
    /// The repository of the session that is given it.
    pub repository: String,
    pub decision: Decision,
    pub choice: DecisionChoice,
    pub words: String,
    pub to: SessionId,
    pub step: AnswerStep,
    /// When it came to this step.
    pub step_unix_ms: u64,
}

/// How far a [`DecisionAnswer`] is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerStep {
    /// It is not written to the agent yet, for this reason.
    Held(String),
    /// It was written to the agent, which has not started on it.
    Written,
    /// The agent is at work on it.
    Taken,
    /// The agent is no longer at work, or was not given it, for this reason:
    /// what is still written then waits for the user again.
    Back(String),
}

/// Asks for the document of one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadDecisionDocument {
    pub repository: String,
    pub worktree: String,
    pub document: String,
}

fn decision_to_wire(decision: &Decision) -> wire::Decision {
    wire::Decision {
        topic: decision.topic.clone(),
        topic_title: decision.topic_title.clone(),
        purpose: decision.purpose.clone(),
        question: decision.question.clone(),
        document: decision.document.clone(),
        record_title: decision.record_title.clone(),
        short: decision.short.clone(),
        changes: decision.changes.clone(),
        recommended: decision.recommended.clone(),
        refused: decision.refused.clone(),
        worktree: decision.worktree.clone(),
        edition: decision.edition,
    }
}

fn decision_from_wire(decision: wire::Decision) -> Decision {
    Decision {
        topic: decision.topic,
        topic_title: decision.topic_title,
        purpose: decision.purpose,
        question: decision.question,
        document: decision.document,
        record_title: decision.record_title,
        short: decision.short,
        changes: decision.changes,
        recommended: decision.recommended,
        refused: decision.refused,
        worktree: decision.worktree,
        edition: decision.edition,
    }
}

pub(crate) fn list_to_wire(list: &DecisionList) -> wire::DecisionList {
    wire::DecisionList {
        decisions: list.decisions.iter().map(decision_to_wire).collect(),
        left_out: list.left_out,
        settled: list.settled.clone(),
    }
}

pub(crate) fn list_from_wire(list: wire::DecisionList) -> DecisionList {
    DecisionList {
        decisions: list.decisions.into_iter().map(decision_from_wire).collect(),
        left_out: list.left_out,
        settled: list.settled,
    }
}

fn choice_to_wire(choice: DecisionChoice) -> i32 {
    let choice = match choice {
        DecisionChoice::Accept => wire::DecisionChoice::Accept,
        DecisionChoice::Refuse => wire::DecisionChoice::Refuse,
        DecisionChoice::Words => wire::DecisionChoice::Words,
    };
    choice.into()
}

/// `None` for one this version does not know: it is not to be taken for
/// another.
fn choice_from_wire(choice: i32) -> Option<DecisionChoice> {
    match wire::DecisionChoice::try_from(choice).ok()? {
        wire::DecisionChoice::Unspecified => None,
        wire::DecisionChoice::Accept => Some(DecisionChoice::Accept),
        wire::DecisionChoice::Refuse => Some(DecisionChoice::Refuse),
        wire::DecisionChoice::Words => Some(DecisionChoice::Words),
    }
}

pub(crate) fn answer_to_wire(answer: &AnswerDecision) -> wire::AnswerDecision {
    wire::AnswerDecision {
        decision: Some(decision_to_wire(&answer.decision)),
        elsewhere: answer.elsewhere,
        choice: choice_to_wire(answer.choice),
        words: answer.words.clone(),
        to: answer.to.to_string(),
        told: answer.told.clone(),
        given: answer.given,
    }
}

pub(crate) fn answer_from_wire(answer: wire::AnswerDecision) -> Option<AnswerDecision> {
    Some(AnswerDecision {
        decision: decision_from_wire(answer.decision?),
        elsewhere: answer.elsewhere,
        choice: choice_from_wire(answer.choice)?,
        words: answer.words,
        to: session_named(answer.to)?,
        told: answer.told,
        given: answer.given,
    })
}

pub(crate) fn decided_to_wire(answer: &DecisionAnswer) -> wire::DecisionAnswer {
    use wire::decision_answer::Step;
    let (step, why) = match &answer.step {
        AnswerStep::Held(why) => (Step::Held, why.as_str()),
        AnswerStep::Written => (Step::Written, ""),
        AnswerStep::Taken => (Step::Taken, ""),
        AnswerStep::Back(why) => (Step::Back, why.as_str()),
    };
    wire::DecisionAnswer {
        id: answer.id,
        repository: answer.repository.clone(),
        decision: Some(decision_to_wire(&answer.decision)),
        choice: choice_to_wire(answer.choice),
        words: answer.words.clone(),
        to: name_of_session(Some(&answer.to)),
        step: step.into(),
        why: why.to_owned(),
        step_unix_ms: answer.step_unix_ms,
    }
}

/// `None` for what this version cannot tell: the decision then waits, which
/// is better than to hide it.
pub(crate) fn decided_from_wire(answer: wire::DecisionAnswer) -> Option<DecisionAnswer> {
    use wire::decision_answer::Step;
    let step = match answer.step() {
        Step::Unspecified => return None,
        Step::Held => AnswerStep::Held(answer.why),
        Step::Written => AnswerStep::Written,
        Step::Taken => AnswerStep::Taken,
        Step::Back => AnswerStep::Back(answer.why),
    };
    Some(DecisionAnswer {
        id: answer.id,
        repository: answer.repository,
        decision: decision_from_wire(answer.decision?),
        choice: choice_from_wire(answer.choice)?,
        words: answer.words,
        to: session_named(answer.to)?,
        step,
        step_unix_ms: answer.step_unix_ms,
    })
}

pub(crate) fn read_to_wire(read: &ReadDecisionDocument) -> wire::ReadDecisionDocument {
    wire::ReadDecisionDocument {
        repository: read.repository.clone(),
        worktree: read.worktree.clone(),
        document: read.document.clone(),
    }
}

pub(crate) fn read_from_wire(read: wire::ReadDecisionDocument) -> ReadDecisionDocument {
    ReadDecisionDocument {
        repository: read.repository,
        worktree: read.worktree,
        document: read.document,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn decision() -> Decision {
        Decision {
            topic: "phone".to_owned(),
            topic_title: "The phone".to_owned(),
            purpose: "Answer from it.".to_owned(),
            question: "Which first?".to_owned(),
            document: "docs/study.md".to_owned(),
            record_title: "ADR-0067".to_owned(),
            short: "A few words.".to_owned(),
            changes: "All.".to_owned(),
            recommended: "Yes.".to_owned(),
            refused: "Nothing.".to_owned(),
            worktree: "tarn".to_owned(),
            edition: 7,
        }
    }

    pub(crate) fn answers() -> Vec<DecisionAnswer> {
        let steps = [
            (
                DecisionChoice::Accept,
                AnswerStep::Held("it works".to_owned()),
            ),
            (DecisionChoice::Refuse, AnswerStep::Written),
            (DecisionChoice::Words, AnswerStep::Taken),
            (DecisionChoice::Words, AnswerStep::Back("gone".to_owned())),
        ];
        let answer = |((choice, step), id)| DecisionAnswer {
            id,
            repository: "gypaete".to_owned(),
            decision: decision(),
            choice,
            words: "Soon.".to_owned(),
            to: SessionId::new("3"),
            step,
            step_unix_ms: 1_798_000_000_003,
        };
        steps.into_iter().zip(20..).map(answer).collect()
    }

    #[test]
    fn two_questions_about_a_record_are_two_and_the_record_is_either() {
        let asked = |question: &str| Decision {
            question: question.to_owned(),
            ..decision()
        };
        let record = Decision {
            document: "docs/study.md".to_owned(),
            ..Decision::default()
        };
        assert!(asked("One?").is(&asked("One?")));
        assert!(!asked("One?").is(&asked("Two?")));
        assert!(asked("One?").is(&record) && record.is(&asked("Two?")));
        assert!(!Decision::default().is(&asked("One?")));
    }

    #[test]
    fn a_decision_reads_as_another_when_nothing_that_counts_changed() {
        let moved = Decision {
            worktree: String::new(),
            purpose: "Something else.".to_owned(),
            ..decision()
        };
        assert!(decision().reads_as(&moved));
        for changed in [
            Decision {
                recommended: "No.".to_owned(),
                ..decision()
            },
            Decision {
                edition: 8,
                ..decision()
            },
        ] {
            assert!(!decision().reads_as(&changed), "{changed:?}");
        }
    }

    #[test]
    fn an_answer_from_a_newer_daemon_hides_nothing() {
        let mut wire = decided_to_wire(&answers()[0]);
        wire.step = 99;
        assert_eq!(decided_from_wire(wire), None);
        let mut wire = decided_to_wire(&answers()[0]);
        wire.choice = 99;
        assert_eq!(decided_from_wire(wire), None);
    }
}
