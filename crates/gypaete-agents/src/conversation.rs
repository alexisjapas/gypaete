//! An agent that runs without its terminal (ADR 0072): it is told and it
//! tells by lines, and what they say becomes a [`Thread`] that is the same
//! whatever the agent.
//!
//! Nothing here reads or writes: whoever runs the program hands over the
//! lines it wrote, and writes those this has for it.

use std::ffi::OsString;
use std::path::PathBuf;

use gypaete_proto::{
    ConversationReply, ConversationRequest, ConversationState, Entry, EntryKind, ErrorCode,
    ErrorReply, NoticeKind, TurnEnd, Usage,
};

use crate::claude::{self, stream::Stream};
use crate::thread::Thread;

/// The conversation of one run of an agent's program.
#[derive(Debug)]
pub struct Conversation {
    thread: Thread,
    stream: Stream,
}

impl Conversation {
    /// The conversation of a program that was just started in `cwd` with
    /// `args`, as what comes after `entries`.
    pub fn new(cwd: PathBuf, args: &[OsString], entries: Vec<Entry>) -> Self {
        let thread = Thread::new(entries);
        let mut stream = Stream::new(cwd, claude::chooses_mode(args));
        stream.start();
        Self { thread, stream }
    }

    pub fn thread(&self) -> &Thread {
        &self.thread
    }

    pub fn thread_mut(&mut self) -> &mut Thread {
        &mut self.thread
    }

    pub fn state(&self) -> &ConversationState {
        self.thread.state()
    }

    /// Adds something that is said of the conversation itself.
    pub fn note(&mut self, kind: NoticeKind, words: &str) {
        let words = words.to_owned();
        self.thread.add(0, EntryKind::Notice { kind, words });
    }

    /// Takes a line the program wrote. What is not one of those it is known
    /// to write is passed over: a program around it can write too, and a
    /// later version can say more.
    pub fn heard(&mut self, line: &[u8]) {
        self.stream.heard(&mut self.thread, line);
    }

    /// The lines to write to the program, each without its end.
    pub fn take_lines(&mut self) -> Vec<String> {
        self.stream.take_lines()
    }

    /// What was last said of the limits of the account, once.
    pub fn take_usage(&mut self) -> Option<Usage> {
        self.stream.take_usage()
    }

    /// What it is about, in a few words of the agent, once it is known.
    pub fn take_title(&mut self) -> Option<String> {
        self.stream.take_title()
    }

    /// The program has ended, and `why` is what there is to say of it.
    pub fn ended(&mut self, why: &str) {
        self.thread.end_turn(TurnEnd::Failed, "");
        self.thread.settle(true);
        self.thread.change_state(|state| {
            state.requests.clear();
            state.background.clear();
            state.ready = false;
            why.clone_into(&mut state.over);
        });
    }

    /// Does what a client asks, and answers it. `None` for
    /// [`ConversationRequest::Next`] when there is nothing new: it is to be
    /// asked again after a change.
    pub fn asked(&mut self, request: &ConversationRequest) -> Option<ConversationReply> {
        let reply = match request {
            ConversationRequest::Next { run, seen } => {
                ConversationReply::Update(Box::new(self.thread.since(*run, *seen)?))
            }
            ConversationRequest::ReadEntries { before } => {
                ConversationReply::Update(Box::new(self.thread.before(*before)))
            }
            ConversationRequest::ReadOutput { entry } => match self.thread.output(*entry) {
                Some((text, cut)) => ConversationReply::Output { text, cut },
                None => refused(ErrorCode::NotFound, "nothing is kept of what it gave"),
            },
            ConversationRequest::ReadAsked(id) => match self.stream.whole(&self.thread, id) {
                Some(asked) => ConversationReply::Asked(Box::new(asked)),
                None => refused(ErrorCode::NotFound, "it is not asked any more"),
            },
            _ if !self.state().over.is_empty() => {
                refused(ErrorCode::Failed, "the program of the agent has ended")
            }
            ConversationRequest::Say(say)
                if say.text.trim().is_empty() && say.pictures.is_empty() =>
            {
                refused(ErrorCode::Invalid, "there is nothing in it")
            }
            ConversationRequest::Say(say) => {
                self.stream.say(&mut self.thread, say);
                ConversationReply::Ok
            }
            ConversationRequest::TakeBack(key) => {
                done(self.stream.take_back(key), "the agent has read it already")
            }
            ConversationRequest::Interrupt => {
                if self.state().turn_unix_ms != 0 {
                    self.stream.interrupt();
                }
                ConversationReply::Ok
            }
            ConversationRequest::Answer { id, answer } => {
                match self.stream.answer(&mut self.thread, id, answer) {
                    Ok(()) => ConversationReply::Ok,
                    Err(why) => refused(ErrorCode::NotFound, why),
                }
            }
            ConversationRequest::SetChoice(choice) => {
                self.stream.set_choice(&mut self.thread, choice);
                ConversationReply::Ok
            }
            ConversationRequest::SetMode(mode) => {
                self.stream.set_mode(mode);
                ConversationReply::Ok
            }
            ConversationRequest::StopTask(id) => {
                done(self.stream.stop_task(id), "it has ended already")
            }
            ConversationRequest::Unknown => refused(
                ErrorCode::Unsupported,
                "this version of Gypaete does not know this request",
            ),
        };
        Some(reply)
    }

    /// What the first request it waits for would allow from then on.
    #[cfg(test)]
    pub(crate) fn stream_waits(&self) -> serde_json::Value {
        self.stream.first_always()
    }
}

fn done(done: bool, otherwise: &str) -> ConversationReply {
    if done {
        ConversationReply::Ok
    } else {
        refused(ErrorCode::NotFound, otherwise)
    }
}

fn refused(code: ErrorCode, why: &str) -> ConversationReply {
    ConversationReply::Error(ErrorReply::new(code, why))
}
