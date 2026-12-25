//! What the user chose and wrote for the questions of agents, and did not
//! send yet (ADR 0043). The window keeps it, as it does comments: the daemon
//! is told once they send it.

use std::collections::HashMap;

use gypaete_client::{QueryAnswer, Question, QuestionList, QuestionStep};
use serde_json::{Value, json};

/// By the number of the question, one answer for each of its queries.
pub(crate) type Drafts = HashMap<u64, Vec<QueryAnswer>>;

/// What is there to start from: what was chosen so far or, for an answer that
/// was taken back, what it was.
pub(crate) fn of(drafts: &Drafts, question: &Question) -> Vec<QueryAnswer> {
    let mut answers = drafts
        .get(&question.id)
        .unwrap_or(&question.answers)
        .clone();
    answers.resize(question.queries.len(), QueryAnswer::default());
    answers
}

/// How many are answered.
pub(crate) fn answered(answers: &[QueryAnswer]) -> usize {
    answers.iter().filter(|answer| !answer.is_empty()).count()
}

/// Lets go of what is about questions that do not wait for an answer any
/// more. A question its agent took back or replaced keeps what was written
/// for it, to be read there (ADR 0054): what replaces it starts empty, as
/// the owner chose.
pub(crate) fn settle(drafts: &mut Drafts, now: &QuestionList) {
    drafts.retain(|id, _| {
        let mut questions = now.questions.iter();
        questions.any(|question| question.id == *id && keeps_its_draft(question))
    });
}

/// Whether what was written for a question is kept: while it waits, and
/// once its agent no longer asks it.
pub(crate) fn keeps_its_draft(question: &Question) -> bool {
    question.is_open()
        || matches!(
            question.step,
            QuestionStep::Withdrawn(_) | QuestionStep::Replaced(_)
        )
}

pub(crate) fn to_json(drafts: &Drafts) -> Value {
    let answer = |answer: &QueryAnswer| json!({ "choice": answer.choice, "note": answer.note });
    let mut drafts: Vec<(&u64, &Vec<QueryAnswer>)> = drafts.iter().collect();
    drafts.sort_unstable_by_key(|(id, _)| **id);
    let drafts = drafts.into_iter().map(|(id, answers)| {
        let answers: Vec<Value> = answers.iter().map(answer).collect();
        json!({ "question": id, "answers": answers })
    });
    drafts.collect()
}

pub(crate) fn from_json(kept: &Value) -> Drafts {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let answer = |kept: &Value| QueryAnswer {
        choice: kept["choice"]
            .as_u64()
            .and_then(|choice| usize::try_from(choice).ok()),
        note: kept["note"].as_str().unwrap_or_default().to_owned(),
    };
    let draft = |kept: &Value| {
        let answers: Vec<QueryAnswer> = list(&kept["answers"]).iter().map(answer).collect();
        Some((kept["question"].as_u64()?, answers))
    };
    list(kept).iter().filter_map(draft).collect()
}

#[cfg(test)]
mod tests {
    use gypaete_client::{Query, SessionId};

    use super::*;

    fn question(id: u64, step: QuestionStep) -> Question {
        Question {
            id,
            session: Some(SessionId::new("1")),
            title: "Merge together".to_owned(),
            queries: vec![
                Query {
                    choices: vec!["Yes".to_owned(), "No".to_owned()],
                    ..Query::default()
                };
                2
            ],
            step,
            ..Question::default()
        }
    }

    fn list(questions: Vec<Question>) -> QuestionList {
        QuestionList {
            questions,
            ..QuestionList::default()
        }
    }

    fn answer(choice: Option<usize>, note: &str) -> QueryAnswer {
        QueryAnswer {
            choice,
            note: note.to_owned(),
        }
    }

    #[test]
    fn what_was_chosen_is_there_until_it_is_sent() {
        let open = list(vec![question(1, QuestionStep::Open)]);
        let mut drafts = Drafts::from([(1, vec![answer(Some(1), "Not yet.")])]);
        settle(&mut drafts, &open);
        let answers = of(&drafts, &open.questions[0]);
        assert_eq!(answers, [answer(Some(1), "Not yet."), answer(None, "")]);
        assert_eq!(answered(&answers), 1);

        let sent = list(vec![question(1, QuestionStep::Written)]);
        settle(&mut drafts, &sent);
        assert_eq!(drafts, Drafts::new());
        // Once it is taken back, it starts from what it was.
        let mut back = question(1, QuestionStep::Open);
        back.answers = vec![answer(Some(0), ""), answer(None, "Both.")];
        assert_eq!(of(&drafts, &back), back.answers);
    }

    #[test]
    fn what_was_written_stays_with_a_question_its_agent_no_longer_asks() {
        let draft = vec![answer(Some(1), ""), answer(Some(0), "But why?")];
        let mut drafts = Drafts::from([(1, draft.clone()), (2, draft.clone())]);
        let replaced = question(1, QuestionStep::Replaced(3));
        let withdrawn = question(2, QuestionStep::Withdrawn("Not needed.".to_owned()));
        let again = question(3, QuestionStep::Open);
        settle(&mut drafts, &list(vec![replaced, withdrawn, again.clone()]));
        assert_eq!(drafts, Drafts::from([(1, draft.clone()), (2, draft)]));
        // What replaces it starts empty.
        assert_eq!(of(&drafts, &again), [answer(None, ""), answer(None, "")]);
        settle(&mut drafts, &list(vec![again]));
        assert_eq!(drafts, Drafts::new());
    }

    #[test]
    fn it_is_read_as_it_was_written() {
        let drafts = Drafts::from([
            (1, vec![answer(Some(1), "Not \"yet\".\nLater.")]),
            (7, vec![answer(None, ""), answer(Some(0), "")]),
        ]);
        assert_eq!(from_json(&to_json(&drafts)), drafts);
        for nothing in [json!(null), json!([{}]), json!([3]), json!({"question": 1})] {
            assert_eq!(from_json(&nothing), Drafts::new());
        }
    }
}
