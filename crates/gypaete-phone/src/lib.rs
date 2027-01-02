//! What the client for the phone is built on (ADR 0008 and 0070): all of it
//! but what is drawn. Kotlin calls it through UniFFI, and only shows what it
//! says.
//!
//! The interface is coarse on purpose, since crossing it costs: [`Phone::now`]
//! is everything there is to show outside of a terminal, [`Screen::draw`] the
//! rows of a terminal that changed, [`Talk::draw`] those of a conversation. Each is asked for again once a watcher
//! is told that there is something new.
//!
//! What asks a computer blocks until it answers: it is called away from the
//! thread that draws.

mod follow;
mod phone;
mod screen;
mod talk;
mod view;

pub use phone::{Pairing, PairingStep, PairingWatcher, Phone, Trouble, Watcher};
pub use screen::{Cursor, Drawing, Line, PhoneKey, Run, Screen, ScreenWatcher};
pub use talk::{
    AskedChoiceView, AskedQuestionView, AskedStepView, AskedView, AskedWhat, Background, Chosen,
    Ending, LineKind, StepMark, StepOutput, StepView, Talk, TalkLine, TalkRow, Talked, Unread,
    time_in_words,
};
pub use view::{
    Answer, ComputerState, ComputerView, Document, Mark, Now, Place, Project, QueryView,
    QuestionView, ReadyView, SessionView, Wait,
};

uniffi::setup_scaffolding!();
