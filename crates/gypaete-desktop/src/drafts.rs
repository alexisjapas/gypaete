//! What the user chose and wrote for the questions of agents, and did not
//! send yet (ADR 0043). The window keeps it, as it does comments: the daemon
//! is told once they send it.

use std::collections::HashMap;

use gypaete_client::{QueryAnswer, Question, QuestionList};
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
/// more. What an agent asks again, in the place of what it had asked, keeps
/// what was written, and what was chosen among the same choices.
pub(crate) fn settle(drafts: &mut Drafts, before: &QuestionList, now: &QuestionList) {
    let is_open = |id: u64| {
        let mut questions = now.questions.iter();
        questions.any(|question| question.id == id && question.is_open())
    };
    let gone: Vec<u64> = drafts.keys().copied().filter(|id| !is_open(*id)).collect();
    for id in gone {
        let Some(answers) = drafts.remove(&id) else {
            continue;
        };
        if now.questions.iter().any(|question| question.id == id) {
            continue;
        }
        let Some(old) = before.questions.iter().find(|question| question.id == id) else {
            continue;
        };
        let again = now.questions.iter().find(|question| {
            question.is_open()
                && question.id > id
                && question.session == old.session
                && question.title == old.title
        });
        let Some(again) = again else {
            continue;
        };
        let kept = answers.into_iter().enumerate().map(|(index, answer)| {
            let choices = |question: &Question| question.queries.get(index).cloned();
            QueryAnswer {
                choice: answer.choice.filter(|_| choices(old) == choices(again)),
                note: answer.note,
            }
        });
        let kept = kept.collect();
        drafts.entry(again.id).or_insert(kept);
    }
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
    use gypaete_client::{Query, QuestionStep, SessionId};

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
        settle(&mut drafts, &QuestionList::default(), &open);
        let answers = of(&drafts, &open.questions[0]);
        assert_eq!(answers, [answer(Some(1), "Not yet."), answer(None, "")]);
        assert_eq!(answered(&answers), 1);

        let sent = list(vec![question(1, QuestionStep::Written)]);
        settle(&mut drafts, &open, &sent);
        assert_eq!(drafts, Drafts::new());
        // Once it is taken back, it starts from what it was.
        let mut back = question(1, QuestionStep::Open);
        back.answers = vec![answer(Some(0), ""), answer(None, "Both.")];
        assert_eq!(of(&drafts, &back), back.answers);
    }

    #[test]
    fn what_was_written_goes_to_the_question_that_takes_the_place_of_another() {
        let before = list(vec![question(1, QuestionStep::Open)]);
        let mut again = question(2, QuestionStep::Open);
        again.queries[1].choices.push("Later".to_owned());
        let draft = vec![answer(Some(1), ""), answer(Some(0), "But why?")];
        let mut drafts = Drafts::from([(1, draft)]);
        settle(&mut drafts, &before, &list(vec![again]));
        let kept = vec![answer(Some(1), ""), answer(None, "But why?")];
        assert_eq!(drafts, Drafts::from([(2, kept)]));
        settle(&mut drafts, &before, &list(Vec::new()));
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
