//! What agents ask the user, and what the user follows.

use std::sync::Arc;
use std::thread;

use gypaete_proto::{
    DecisionList, ErrorCode, ErrorReply, QuestionRequest, ServerEvent, ServerReply, SessionId,
};

use super::{Event, Registry, Request, now_ms};
use crate::questions::ToRead;

impl Registry {
    /// Does what is asked about what waits for the user. What changes it is
    /// answered once it is on disk.
    pub(super) fn about_questions(
        &mut self,
        request: Request,
        about: QuestionRequest,
    ) -> Result<(), ErrorReply> {
        let now = now_ms();
        let named = |id: &SessionId, why: &str| {
            let known = self.listed().into_iter().find(|known| known.id == *id);
            known.ok_or_else(|| ErrorReply::new(ErrorCode::NotFound, why))
        };
        let not_a_session = "this is not typed in a session";
        match about {
            QuestionRequest::List => {
                let list = self.questions.list();
                self.reply(request, ServerReply::Questions(list));
                Ok(())
            }
            QuestionRequest::ReadDocument(id) => {
                let document = self.questions.document(id)?;
                self.reply(request, ServerReply::Document(document));
                Ok(())
            }
            QuestionRequest::Ask { session, ask } => {
                let from = named(&session, not_a_session)?;
                self.questions.ask(request, &from, ask, now)
            }
            QuestionRequest::Answer { id, answers, to } => {
                let gone = "the session that was to be given the answer is closed";
                let to = to.map(|to| named(&to, gone)).transpose()?;
                self.questions
                    .answer(request, id, answers, to.as_ref(), now)
            }
            QuestionRequest::AnsweredInTerminal {
                session,
                id,
                answer,
            } => self
                .questions
                .answered_in_terminal(request, &session, id, &answer, now),
            QuestionRequest::Change { id, change } => {
                self.questions.change_step(request, id, change, now)
            }
            QuestionRequest::Follow {
                session,
                repository,
                text,
            } => {
                let from = session.map(|session| named(&session, not_a_session));
                let from = from.transpose()?;
                self.questions
                    .follow(request, from.as_ref(), &repository, &text, now)
            }
            QuestionRequest::TickFollowUp { id, done } => {
                self.questions.tick(request, id, done, now)
            }
            QuestionRequest::Tell { session, tell } => {
                let from = named(&session, not_a_session)?;
                self.questions.tell(request, &from, tell, now)
            }
            QuestionRequest::Decide(given) => {
                let gone = "the session that was to be given the answer is closed";
                let to = named(&given.to, gone)?;
                self.questions.decide(request, *given, &to, now)
            }
            QuestionRequest::TakeBackDecision(id) => self.questions.take_back_decision(request, id),
            QuestionRequest::Seen(ids) => {
                self.questions.seen(request, &ids, now);
                Ok(())
            }
            QuestionRequest::Withdraw {
                session,
                id,
                reason,
            } => self.questions.withdraw(request, &session, id, &reason, now),
        }
    }

    /// Reads what is written in a repository again, on a thread, before an
    /// answer to it is given.
    pub(super) fn read_before_it_is_given(&mut self, read: ToRead) {
        let events = self.events.clone();
        let repositories = Arc::clone(&self.repositories);
        let asked = read.clone();
        let spawned = thread::Builder::new()
            .name("gypaete-git".to_owned())
            .spawn(move || {
                let found = repositories.decisions(&asked.repository, &[]);
                let _ = events.send(Event::ReadAgain { read: asked, found });
            });
        if let Err(error) = spawned {
            let why = format!("failed to start a thread to read them: {error}");
            self.take_what_is_written(&read, &Err(ErrorReply::new(ErrorCode::Failed, why)));
        }
    }

    pub(super) fn take_what_is_written(
        &mut self,
        read: &ToRead,
        found: &Result<DecisionList, ErrorReply>,
    ) {
        if self.questions.read_again(read, found, now_ms()) {
            self.announce(&ServerEvent::QuestionsChanged, Vec::new());
        }
    }

    /// Takes note of the agents that have an answer of the user and are no
    /// longer at work.
    pub(super) fn look_at_those_who_have_an_answer(&mut self) {
        let sessions = &self.sessions;
        let runs = |id: &SessionId| sessions.get(id).map(|session| &session.info);
        if self.questions.look_at_those_who_have_one(runs, now_ms()) {
            self.announce(&ServerEvent::QuestionsChanged, Vec::new());
        }
    }

    /// Answers those whose change to what is asked is on disk by now, or
    /// could not be written, and tells what changed.
    pub(super) fn answer_what_is_written(&mut self) {
        let answers = self.questions.take_written();
        if answers.is_empty() {
            return;
        }
        for (request, reply) in answers {
            self.reply(request, reply);
        }
        self.announce(&ServerEvent::QuestionsChanged, Vec::new());
    }
}
