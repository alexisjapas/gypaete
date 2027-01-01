//! What the user answers to the decisions that are written in the files of a
//! repository. It is kept and given as the answers to questions are: one
//! daemon gives each once, whichever windows are open.
//!
//! What was read may have changed by the time an agent can be told, since it
//! is mostly that agent which writes there: it is read again just before, and
//! an answer to something else than what the user read is not given.
//!
//! Nothing says that an agent wrote an answer down but the files. An answer
//! is on its way for as long as its agent is at work, and is
//! [`AnswerStep::Back`] from then on: what is still written waits again.

use gypaete_proto::{
    AnswerDecision, AnswerStep, Decision, DecisionAnswer, DecisionChoice, DecisionList, ErrorCode,
    ErrorReply, QuestionStep, ServerReply, SessionId, SessionInfo, Status,
};
use serde_json::{Value, json};

use super::{Before, NOTE_BYTES, Questions, checked_text, number, oldest_of, session, string};
use crate::handovers::can_be_handed_one;
use crate::messages::{Messages, Topic};
use crate::registry::Request;

/// How many answers can be on their way at a time.
const ON_THEIR_WAY: usize = 50;
/// How many that came back are kept of each repository: they say why, until
/// the decision is answered again.
const BACK: usize = 20;
/// What an agent is told of one, with all that is quoted.
const TOLD_BYTES: usize = 64 << 10;
/// An agent that has not begun after so long, at rest, is not going to: what
/// it was told went elsewhere.
const NOT_BEGUN_MS: u64 = 60_000;

const GONE: &str = "its agent is gone";
const NOT_WRITTEN_DOWN: &str = "its agent ended its turn, and it is still written as it was";
const CHANGED: &str = "it changed since you read it";
const NOT_THERE: &str = "it is no longer written where you read it";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Decided {
    pub(super) answer: DecisionAnswer,
    /// What its agent is told, as the user was shown it.
    told: String,
    /// It is written on another computer: nothing here can be compared.
    elsewhere: bool,
    look: Look,
}

/// Whether what the user read is what is written, now that its agent is at
/// rest.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Needed,
    /// It is being read, under this number.
    Asked(u64),
    Same,
}

/// What is to be read before an answer is given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToRead {
    pub(crate) id: u64,
    pub(crate) ticket: u64,
    pub(crate) repository: String,
}

impl Decided {
    fn is_held(&self) -> bool {
        matches!(self.answer.step, AnswerStep::Held(_))
    }

    fn is_back(&self) -> bool {
        matches!(self.answer.step, AnswerStep::Back(_))
    }
}

/// Whether the agent that has an answer since `since` is no longer at work on
/// it, from what is known of it now. `begun` when it had begun by then, so
/// that the next time it is at rest is after it.
fn is_let_go(info: Option<&SessionInfo>, since: u64, begun: bool, now: u64) -> bool {
    let Some(info) = info.filter(|info| info.exit.is_none()) else {
        return true;
    };
    match info.status {
        // An agent that starts has said nothing yet; one that ended has.
        Status::None => info.status_unix_ms != 0,
        // Nor is it done while a task of its own runs in the background: it
        // goes on once that ends (ADR 0039).
        Status::Working if begun => false,
        _ if !info.is_at_rest() => false,
        _ => (begun && info.status_unix_ms >= since) || now.saturating_sub(since) > NOT_BEGUN_MS,
    }
}

impl Questions {
    /// Takes in what the user decided, for the agent of `to`. `request` is
    /// answered once it is on disk.
    pub(crate) fn decide(
        &mut self,
        request: Request,
        given: AnswerDecision,
        to: &SessionInfo,
        now: u64,
    ) -> Result<(), ErrorReply> {
        let refused = |code, why: &str| Err(ErrorReply::new(code, why));
        let words = checked_text("the answer", &given.words, NOTE_BYTES)?;
        let told = checked_text("what the agent is told", &given.told, TOLD_BYTES)?;
        let says_nothing = given.choice == DecisionChoice::Words && words.is_empty();
        if told.is_empty() || says_nothing {
            return refused(ErrorCode::Invalid, "there is nothing in the answer");
        }
        // One that was started with it need not take another message.
        if !given.given && !can_be_handed_one(to) {
            let why = format!("session {} has no agent that can be given an answer", to.id);
            return refused(ErrorCode::Failed, &why);
        }
        let is_it = |one: &Decided| {
            one.answer.repository == to.repository && one.answer.decision.is(&given.decision)
        };
        let mut on_their_way = self.all.decided.iter().filter(|one| !one.is_back());
        if on_their_way.clone().any(is_it) {
            // Another window did, just before.
            return refused(
                ErrorCode::Failed,
                "it was answered already, and the agent that has the answer is still at work",
            );
        }
        if on_their_way.nth(ON_THEIR_WAY - 1).is_some() {
            let why = format!("{ON_THEIR_WAY} answers are on their way already");
            return refused(ErrorCode::Failed, &why);
        }
        let mut before = Before::default();
        let old = self.all.decided.iter().filter(|one| is_it(one));
        let old = old.map(|one| (one.answer.id, Some(one.clone())));
        before.decided.extend(old);
        self.all.decided.retain(|one| !is_it(one));
        let id = self.next_id();
        before.decided.push((id, None));
        let step = match to.status {
            _ if !given.given => AnswerStep::Held(String::new()),
            Status::Working | Status::Waiting => AnswerStep::Taken,
            Status::None | Status::Idle | Status::Done => AnswerStep::Written,
        };
        self.all.decided.push(Decided {
            answer: DecisionAnswer {
                id,
                repository: to.repository.clone(),
                decision: given.decision,
                choice: given.choice,
                words,
                to: to.id.clone(),
                step,
                step_unix_ms: now,
            },
            told,
            elsewhere: given.elsewhere,
            look: Look::Needed,
        });
        self.promise(request, ServerReply::Number(id), before);
        Ok(())
    }

    /// The user does not want an answer given after all.
    pub(crate) fn take_back_decision(
        &mut self,
        request: Request,
        id: u64,
    ) -> Result<(), ErrorReply> {
        let at = self.all.decided.iter().position(|one| one.answer.id == id);
        let Some(at) = at else {
            let why = format!("there is no answer {id}");
            return Err(ErrorReply::new(ErrorCode::NotFound, why));
        };
        if !self.all.decided[at].is_held() && !self.all.decided[at].is_back() {
            return Err(ErrorReply::new(
                ErrorCode::Failed,
                "its agent was given it already: tell it there",
            ));
        }
        let gone = self.all.decided.remove(at);
        let before = Before {
            decided: vec![(id, Some(gone))],
            ..Before::default()
        };
        self.promise(request, ServerReply::Ok, before);
        Ok(())
    }

    pub(super) fn has_held_decisions(&self) -> bool {
        self.all.decided.iter().any(Decided::is_held)
    }

    /// Has `messages` hold the answers whose agent is at rest and that are to
    /// what is still written, and no other. Returns what is to be read to
    /// know that of the rest.
    pub(super) fn settle_decisions(
        &mut self,
        sessions: &[SessionInfo],
        messages: &mut Messages,
    ) -> Vec<ToRead> {
        let promised: Vec<u64> = (self.all.decided.iter())
            .map(|one| one.answer.id)
            .filter(|id| self.is_answer_promised(*id))
            .collect();
        let mut to_read = Vec::new();
        for one in &mut self.all.decided {
            let id = one.answer.id;
            let to = sessions.iter().find(|known| known.id == one.answer.to);
            let is_ready = one.is_held()
                && !promised.contains(&id)
                && to.is_some_and(|to| to.is_at_rest() && can_be_handed_one(to));
            if !is_ready {
                // It can write anything until it is at rest again.
                one.look = Look::Needed;
            } else if one.elsewhere {
                one.look = Look::Same;
            } else if one.look == Look::Needed {
                self.reads += 1;
                one.look = Look::Asked(self.reads);
                to_read.push(ToRead {
                    id,
                    ticket: self.reads,
                    repository: one.answer.repository.clone(),
                });
            }
        }
        let ready = self.all.decided.iter().filter(|one| one.look == Look::Same);
        let ready: Vec<&Decided> = ready.collect();
        messages.retain_decisions(|session, id| {
            let mut ready = ready.iter();
            ready.any(|one| one.answer.id == id && one.answer.to == *session)
        });
        for one in ready {
            let topic = Topic::Decision(one.answer.id);
            if !messages.holds(&one.answer.to, topic) {
                messages.post_with(&one.answer.to, topic, gypaete_agents::DECIDED, &one.told);
            }
        }
        to_read
    }

    /// What is written was read again, for one answer. Returns whether
    /// something is to be told.
    pub(crate) fn read_again(
        &mut self,
        read: &ToRead,
        found: &Result<DecisionList, ErrorReply>,
        now: u64,
    ) -> bool {
        let mut decided = self.all.decided.iter_mut();
        let one = decided.find(|one| one.answer.id == read.id);
        // Its agent went on meanwhile, or it was taken back.
        let Some(one) = one.filter(|one| one.look == Look::Asked(read.ticket)) else {
            return false;
        };
        let why = match found {
            Err(error) => format!("it could not be read again: {}", error.message),
            Ok(list) => {
                let read = &one.answer.decision;
                let now = list.decisions.iter().filter(|now| now.is(read));
                let now: Vec<&Decision> = now.collect();
                if now.iter().any(|now| now.reads_as(read)) {
                    one.look = Look::Same;
                    return false;
                }
                match list.left_out {
                    _ if !now.is_empty() => CHANGED.to_owned(),
                    0 => NOT_THERE.to_owned(),
                    _ => "it could not be read again: there is too much to read".to_owned(),
                }
            }
        };
        one.answer.step = AnswerStep::Back(why);
        one.answer.step_unix_ms = now;
        self.changed = true;
        self.write();
        true
    }

    /// Looks at the agents that have an answer, as they are now: whatever
    /// happened while nobody looked, one that is no longer at work has let go
    /// of it. Returns whether something is to be told.
    pub(crate) fn look_at_those_who_have_one<'a>(
        &mut self,
        runs: impl Fn(&SessionId) -> Option<&'a SessionInfo>,
        now: u64,
    ) -> bool {
        let mut changed = false;
        for one in &mut self.all.decided {
            let to = runs(&one.answer.to);
            let is_there = to.is_some_and(|to| {
                can_be_handed_one(to) && (to.status != Status::None || to.status_unix_ms == 0)
            });
            let since = one.answer.step_unix_ms;
            let is_back = match one.answer.step {
                AnswerStep::Back(_) => false,
                AnswerStep::Held(_) => !is_there,
                AnswerStep::Written => is_let_go(to, since, false, now),
                AnswerStep::Taken => is_let_go(to, since, true, now),
            };
            if is_back {
                let why = if is_there { NOT_WRITTEN_DOWN } else { GONE };
                one.answer.step = AnswerStep::Back(why.to_owned());
                one.answer.step_unix_ms = now;
                changed = true;
            }
        }
        for kept in &mut self.all.questions {
            let question = &mut kept.question;
            let begun = match question.step {
                _ if question.let_go => continue,
                QuestionStep::Written | QuestionStep::ByHand => false,
                QuestionStep::Taken | QuestionStep::InTerminal(_) => true,
                _ => continue,
            };
            let has_it = question.to.as_ref().or(question.session.as_ref());
            question.let_go = is_let_go(has_it.and_then(&runs), question.step_unix_ms, begun, now);
            changed |= question.let_go;
        }
        if changed {
            self.changed = true;
            self.write();
        }
        changed
    }

    /// Takes note of why each answer that is not given is not. Returns
    /// whether something is to be told.
    pub(super) fn describe_decisions(
        &mut self,
        sessions: &[SessionInfo],
        messages: &Messages,
    ) -> bool {
        let mut changed = false;
        for one in self.all.decided.iter_mut().filter(|one| one.is_held()) {
            let to = &one.answer.to;
            let session = sessions.iter().find(|known| known.id == *to);
            let held = messages.why_held(to, Topic::Decision(one.answer.id), session);
            let Some(held) = held else {
                continue;
            };
            let step = AnswerStep::Held(held.in_words().to_owned());
            changed |= one.answer.step != step;
            one.answer.step = step;
        }
        changed
    }

    /// The answer was written in the terminal of its agent.
    pub(crate) fn decision_written(&mut self, id: u64, now: u64) {
        self.move_decisions_on(now, |answer| {
            (answer.id == id).then_some(AnswerStep::Written)
        });
    }

    /// The agent of a session began a turn. Returns whether something is to
    /// be told.
    pub(super) fn decisions_begun(&mut self, session: &SessionId, now: u64) -> bool {
        self.move_decisions_on(now, |answer| {
            let is_it = answer.step == AnswerStep::Written && answer.to == *session;
            is_it.then_some(AnswerStep::Taken)
        })
    }

    fn move_decisions_on(
        &mut self,
        now: u64,
        next: impl Fn(&DecisionAnswer) -> Option<AnswerStep>,
    ) -> bool {
        let mut moved = false;
        for one in &mut self.all.decided {
            if let Some(step) = next(&one.answer) {
                one.answer.step = step;
                one.answer.step_unix_ms = now;
                moved = true;
            }
        }
        if moved {
            self.changed = true;
            self.write();
        }
        moved
    }

    fn is_answer_promised(&self, id: u64) -> bool {
        let writing = self.writing.iter().flatten().chain(&self.promised);
        let mut changed = writing.flat_map(|promise| &promise.before.decided);
        changed.any(|(known, _)| *known == id)
    }
}

/// Those that came back and are not among the last ones of their repository.
pub(super) fn forgotten(decided: &[Decided]) -> Vec<u64> {
    let back = decided.iter().filter(|one| one.is_back()).map(|one| {
        let answer = &one.answer;
        (answer.repository.as_str(), answer.step_unix_ms, answer.id)
    });
    oldest_of(back.collect(), BACK)
}

pub(super) fn to_json(one: &Decided) -> Value {
    let answer = &one.answer;
    let decision = &answer.decision;
    let (step, why) = match &answer.step {
        AnswerStep::Held(_) => ("answered", ""),
        AnswerStep::Written => ("written", ""),
        AnswerStep::Taken => ("taken", ""),
        AnswerStep::Back(why) => ("back", why.as_str()),
    };
    json!({
        "id": answer.id,
        "repository": answer.repository,
        "decision": {
            "topic": decision.topic,
            "topic_title": decision.topic_title,
            "purpose": decision.purpose,
            "question": decision.question,
            "document": decision.document,
            "record_title": decision.record_title,
            "short": decision.short,
            "changes": decision.changes,
            "recommended": decision.recommended,
            "refused": decision.refused,
            "worktree": decision.worktree,
            "edition": decision.edition,
        },
        "choice": match answer.choice {
            DecisionChoice::Accept => "accept",
            DecisionChoice::Refuse => "refuse",
            DecisionChoice::Words => "words",
        },
        "words": answer.words,
        "to": answer.to.to_string(),
        "told": one.told,
        "elsewhere": one.elsewhere,
        "step": step,
        "why": why,
        "step_unix_ms": answer.step_unix_ms,
    })
}

pub(super) fn from_json(entry: &Value) -> Result<Decided, String> {
    let decision = &entry["decision"];
    Ok(Decided {
        answer: DecisionAnswer {
            id: number(entry, "id").ok_or("an answer in it has no number")?,
            repository: string(entry, "repository"),
            decision: Decision {
                topic: string(decision, "topic"),
                topic_title: string(decision, "topic_title"),
                purpose: string(decision, "purpose"),
                question: string(decision, "question"),
                document: string(decision, "document"),
                record_title: string(decision, "record_title"),
                short: string(decision, "short"),
                changes: string(decision, "changes"),
                recommended: string(decision, "recommended"),
                refused: string(decision, "refused"),
                worktree: string(decision, "worktree"),
                edition: number(decision, "edition").unwrap_or(0),
            },
            choice: match string(entry, "choice").as_str() {
                "accept" => DecisionChoice::Accept,
                "refuse" => DecisionChoice::Refuse,
                "words" => DecisionChoice::Words,
                other => return Err(format!("an answer in it says {other:?}")),
            },
            words: string(entry, "words"),
            to: session(entry, "to").ok_or("an answer in it is for nobody")?,
            step: match string(entry, "step").as_str() {
                "answered" => AnswerStep::Held(String::new()),
                "written" => AnswerStep::Written,
                "taken" => AnswerStep::Taken,
                "back" => AnswerStep::Back(string(entry, "why")),
                other => return Err(format!("an answer in it is at an unknown step, {other:?}")),
            },
            step_unix_ms: number(entry, "step_unix_ms").unwrap_or(0),
        },
        told: string(entry, "told"),
        elsewhere: entry["elsewhere"].as_bool().unwrap_or(false),
        look: Look::Needed,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Bench, REQUEST, session as a_session};
    use super::*;

    fn written() -> Decision {
        Decision {
            topic: "fix".to_owned(),
            question: "Which way?".to_owned(),
            recommended: "Left.".to_owned(),
            ..Decision::default()
        }
    }

    fn answer(to: &SessionInfo) -> AnswerDecision {
        AnswerDecision {
            decision: written(),
            elsewhere: false,
            choice: DecisionChoice::Words,
            words: "Right.".to_owned(),
            to: to.id.clone(),
            told: "Right.".to_owned(),
            given: false,
        }
    }

    impl Bench {
        fn decide(&mut self, answer: AnswerDecision, to: &SessionInfo) -> Result<u64, ErrorReply> {
            let kept = self.ask_for(|all, now| all.decide(REQUEST, answer, to, now));
            kept.map(|reply| match reply {
                ServerReply::Number(id) => id,
                other => panic!("not a number: {other:?}"),
            })
        }

        fn answer_step(&mut self, id: u64) -> AnswerStep {
            let answers = self.questions().list().decided;
            let mut answers = answers.into_iter();
            answers.find(|one| one.id == id).expect("it is there").step
        }

        fn settles(&mut self, to: &SessionInfo) -> Vec<ToRead> {
            let sessions = [to.clone()];
            let questions = self.questions.as_mut().expect("it is there");
            questions.settle(&sessions, &mut self.messages)
        }

        fn looks(&mut self, info: Option<&SessionInfo>, now: u64) -> bool {
            self.questions().look_at_those_who_have_one(|_| info, now)
        }
    }

    fn at(status: Status, since: u64) -> SessionInfo {
        SessionInfo {
            status,
            status_unix_ms: since,
            ..a_session("1", "fix")
        }
    }

    fn list(decision: Decision) -> Result<DecisionList, ErrorReply> {
        Ok(DecisionList {
            decisions: vec![decision],
            ..DecisionList::default()
        })
    }

    #[test]
    fn what_is_written_is_read_again_each_time_its_agent_comes_to_rest() {
        let mut bench = Bench::new();
        let (works, rests) = (at(Status::Working, 1), at(Status::Idle, 1));
        let id = bench.decide(answer(&works), &works).expect("it is kept");
        let topic = Topic::Decision(id);
        assert!(bench.settles(&works).is_empty());
        bench.start_again();
        let first = bench.settles(&rests).remove(0);
        assert_eq!((first.id, &*first.repository), (id, "app"));
        assert!(!bench.messages.holds(&rests.id, topic));
        // It is asked once.
        assert!(bench.settles(&rests).is_empty());

        // Its agent went on before the answer to that came.
        assert!(bench.settles(&works).is_empty());
        let second = bench.settles(&rests).remove(0);
        bench.questions().read_again(&first, &list(written()), 5);
        bench.settles(&rests);
        assert!(!bench.messages.holds(&rests.id, topic));
        assert!(!bench.questions().read_again(&second, &list(written()), 5));
        bench.settles(&rests);
        assert!(bench.messages.holds(&rests.id, topic));
        // Not written in time either: something is typed there, and sent.
        bench.settles(&works);
        assert!(!bench.messages.holds(&rests.id, topic));

        // What cannot be known is not taken to be the same.
        for (found, why) in [
            (Ok(DecisionList::default()), NOT_THERE),
            (
                list(Decision {
                    recommended: "Right.".to_owned(),
                    ..written()
                }),
                CHANGED,
            ),
            (
                Ok(DecisionList {
                    left_out: 1,
                    ..DecisionList::default()
                }),
                "it could not be read again: there is too much to read",
            ),
            (
                Err(ErrorReply::new(ErrorCode::Failed, "no git")),
                "it could not be read again: no git",
            ),
        ] {
            let id = bench.decide(answer(&works), &works);
            let id = id.unwrap_or_else(|_| bench.questions().list().decided[0].id);
            bench.settles(&works);
            let read = bench.settles(&rests).remove(0);
            assert!(bench.questions().read_again(&read, &found, 6));
            assert_eq!(bench.answer_step(id), AnswerStep::Back(why.to_owned()));
        }

        // One that is written on another computer is not looked for here.
        let elsewhere = AnswerDecision {
            elsewhere: true,
            ..answer(&works)
        };
        let id = bench.decide(elsewhere, &works).expect("it is kept");
        assert!(bench.settles(&rests).is_empty());
        assert!(bench.messages.holds(&rests.id, Topic::Decision(id)));
    }

    #[test]
    fn an_answer_is_out_for_as_long_as_its_agent_is_at_work() {
        let begun = |bench: &mut Bench| {
            let id = bench.decide(answer(&at(Status::Idle, 1)), &at(Status::Idle, 1));
            let id = id.expect("it is kept");
            bench.questions().decision_written(id, 100);
            assert_eq!(bench.answer_step(id), AnswerStep::Written);
            assert!(bench.questions().begun(&SessionId::new("1"), 110));
            id
        };
        let ended = AnswerStep::Back(NOT_WRITTEN_DOWN.to_owned());
        let gone = AnswerStep::Back(GONE.to_owned());
        for (info, expected) in [
            // What is known of it is from before it began.
            (Some(at(Status::Idle, 90)), AnswerStep::Taken),
            (Some(at(Status::Working, 115)), AnswerStep::Taken),
            (Some(at(Status::Waiting, 120)), AnswerStep::Taken),
            // Its turn ended, and a task it started runs on.
            (
                Some(SessionInfo {
                    background_tasks: 1,
                    ..at(Status::Working, 120)
                }),
                AnswerStep::Taken,
            ),
            (Some(at(Status::Done, 120)), ended.clone()),
            (Some(at(Status::Idle, 120)), ended.clone()),
            // Its agent ended, and its tab is there.
            (Some(at(Status::None, 120)), gone.clone()),
            (None, gone.clone()),
        ] {
            let mut bench = Bench::new();
            let id = begun(&mut bench);
            // Whatever a daemon before this one saw.
            bench.start_again();
            let is_back = matches!(expected, AnswerStep::Back(_));
            assert_eq!(bench.looks(info.as_ref(), 130), is_back, "{info:?}");
            assert_eq!(bench.answer_step(id), expected, "{info:?}");
        }

        // What was typed and that no turn began with is not out for ever.
        let mut bench = Bench::new();
        let rests = at(Status::Idle, 1);
        let id = bench.decide(answer(&rests), &rests).expect("it is kept");
        bench.questions().decision_written(id, 100);
        assert!(!bench.looks(Some(&rests), 100 + NOT_BEGUN_MS));
        assert!(bench.looks(Some(&rests), 101 + NOT_BEGUN_MS));
        assert_eq!(bench.answer_step(id), ended);
    }

    #[test]
    fn a_question_is_let_go_of_with_the_turn_of_its_agent() {
        let mut bench = Bench::new();
        let works = at(Status::Working, 1);
        let id = bench.ask(&works, "Accept it?").expect("it is asked");
        assert!(!bench.looks(None, 5));
        bench.answer(id, Some(&works)).expect("it is answered");
        bench.questions().written(id, 100);
        assert!(bench.questions().begun(&works.id, 110));
        assert!(!bench.looks(Some(&at(Status::Waiting, 120)), 130));
        assert!(bench.looks(Some(&at(Status::Idle, 120)), 130));
        assert!(bench.questions().list().questions[0].let_go);
        // Said once, and kept.
        assert!(!bench.looks(Some(&at(Status::Idle, 120)), 130));
        bench.start_again();
        assert!(bench.questions().list().questions[0].let_go);
    }

    #[test]
    fn one_is_answered_once_and_can_be_taken_back_until_it_is_given() {
        let mut bench = Bench::new();
        let here = at(Status::Working, 1);
        let id = bench.decide(answer(&here), &here).expect("it is kept");
        let twice = bench.decide(answer(&here), &here).expect_err("it is out");
        assert!(twice.message.contains("answered already"), "{twice:?}");
        // The record of one is its question too, and another is another.
        let other = AnswerDecision {
            decision: Decision {
                question: "When?".to_owned(),
                ..written()
            },
            ..answer(&here)
        };
        bench.decide(other, &here).expect("it is kept");
        let take_back = |all: &mut Questions, _| all.take_back_decision(REQUEST, id);
        bench.ask_for(take_back).expect("it is taken back");
        assert_eq!(bench.questions().list().decided.len(), 1);
        let id = bench.decide(answer(&here), &here).expect("it is kept");
        bench.questions().decision_written(id, 9);
        let take_back = |all: &mut Questions, _| all.take_back_decision(REQUEST, id);
        assert!(bench.ask_for(take_back).is_err());
        // Neither one that says nothing, nor one nobody can be given.
        let empty = AnswerDecision {
            words: " ".to_owned(),
            ..answer(&here)
        };
        assert!(bench.decide(empty, &here).is_err());
        let deaf = SessionInfo {
            agent: "codex".to_owned(),
            ..here.clone()
        };
        assert!(bench.decide(answer(&deaf), &deaf).is_err());
        let started = AnswerDecision {
            given: true,
            decision: Decision {
                question: "Where?".to_owned(),
                ..written()
            },
            ..answer(&deaf)
        };
        let id = bench.decide(started, &deaf).expect("it has it");
        assert_eq!(bench.answer_step(id), AnswerStep::Taken);
    }

    #[test]
    fn those_that_came_back_are_not_kept_for_ever() {
        let decided = |id: u64| {
            let mut one = from_json(&json!({
                "id": id, "to": "1", "choice": "words", "step": "back", "step_unix_ms": id,
            }))
            .expect("it is one");
            one.answer.repository = "app".to_owned();
            one
        };
        let all: Vec<Decided> = (1..=BACK as u64 + 2).map(decided).collect();
        assert_eq!(forgotten(&all), [1, 2]);
    }
}
