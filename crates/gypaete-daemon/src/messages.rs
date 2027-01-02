//! The messages Gypaete writes to an agent that runs, in its terminal, as
//! its user would (ADR 0033).
//!
//! A message is held until it can be taken as one: the agent is at rest,
//! which its hooks tell, and its terminal shows an empty line, which the
//! screen tells. So it never lands in work that goes on, in the answer to a
//! question, in a dialog, or in the middle of what the user types. Nothing
//! is asked twice nor waited for on a clock: [`Messages::advance`] is called
//! when something happened, and the screen is followed as a client follows
//! it, only while a message is held for an agent at rest.
//!
//! An agent that runs without its terminal (ADR 0072) has no such line: it is
//! given the message as one, once it is at rest.
//!
//! This knows nothing of what a message is about: whoever [`Messages::post`]s
//! one names its [`Topic`], and hears from [`Messages::advance`] when it was
//! written.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use gypaete_agents::Agent;
use gypaete_proto::{
    AgentEventKind, ConversationRequest, Frame, HostRequest, Input, Say, SessionId, SessionInfo,
    Status,
};
use gypaete_term::input::encode_paste;
use gypaete_term::{Modes, Snapshot};

use crate::registry::now_ms;

/// What a message is about. One is held at a time for each, in a session: a
/// new one takes the place of the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Topic {
    /// The worktree has to take in what the main working tree has.
    Update,
    /// A request that the agent of another session passes on, by its number
    /// (ADR 0038).
    Handover(u64),
    /// What the user answers to a question, by its number (ADR 0043).
    Answer(u64),
    /// What the user answers to something that is written in the files of
    /// the repository, by its number.
    Decision(u64),
    /// The tests of worktrees that are merged at once failed again, and it is
    /// to repair (ADR 0044).
    Repair,
    /// The work of a topic that auto-mode started lacks something (ADR 0070).
    Auto,
    /// The user dismissed sessions the agent proposed: all of those that
    /// were not told yet, in one message.
    Dismissed,
    /// Other agents came on the topics of what the agent proposed, which is
    /// not proposed any more: all that it was not told yet, in one message.
    Overtaken,
    /// The blocking points that the reviewer of its worktree found (ADR
    /// 0058).
    Review,
    /// Something of the pull request of its worktree that the user sends it: a
    /// check that failed, or what people say. The number tells one from
    /// another.
    PullRequest(u64),
}

impl Topic {
    /// Whether the tasks an agent left in the background have to end first
    /// (ADR 0039). What the user asks for does not wait for them: one of
    /// them can be a server, which never ends.
    fn waits_for_the_end(self) -> bool {
        match self {
            Topic::Update | Topic::Repair | Topic::Auto | Topic::Review => true,
            Topic::Handover(_)
            | Topic::Answer(_)
            | Topic::Decision(_)
            | Topic::Dismissed
            | Topic::Overtaken
            | Topic::PullRequest(_) => false,
        }
    }
}

/// Why a message is not written yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// Nothing runs in the session.
    NotRunning,
    /// Its agent has not said that it is there.
    Starting,
    Working,
    /// The agent waits for the user.
    Waiting,
    /// The user has begun to type, or a dialog is open.
    Typed,
    /// The user just sent something, which the agent has not begun.
    Sent,
    /// Its screen was not seen yet.
    Shortly,
}

impl Held {
    /// In words that follow "because".
    pub(crate) fn in_words(self) -> &'static str {
        match self {
            Held::NotRunning => "its agent does not run",
            Held::Starting => "its agent is starting",
            Held::Working => "its agent is at work",
            Held::Waiting => "its agent waits for you",
            Held::Typed => "something is typed or open in its terminal",
            Held::Sent => "what was just sent in its terminal comes first",
            Held::Shortly => "its terminal is being looked at",
        }
    }
}

#[derive(Debug)]
struct Message {
    session: SessionId,
    topic: Topic,
    /// What is asked, and what goes with it: nothing, or what somebody else
    /// wrote, which the agent is to tell from the rest.
    text: String,
    besides: String,
}

/// What the terminal of a session shows, for as long as a message waits for
/// its line to be empty.
#[derive(Debug)]
struct Look {
    subscription: u64,
    screen: Snapshot,
    /// The host was asked for the next frame, and has not sent it.
    asked: bool,
    seen: Seen,
    /// What was seen last showed something typed or open. Kept while the
    /// next screen is waited for: each key would else change what is said.
    typed: bool,
}

/// What the screen of a [`Look`] is worth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    /// Nothing came yet.
    Not,
    /// It came after everything that was typed.
    Now,
    /// Something was typed since. The host is asked for a whole new screen,
    /// after what was typed: a frame that was on its way would show the
    /// line as it was before.
    Before,
}

impl Look {
    fn new(next_subscription: &mut u64, typed: bool) -> Self {
        let subscription = *next_subscription;
        *next_subscription += 1;
        Self {
            subscription,
            screen: Snapshot::default(),
            asked: false,
            seen: Seen::Not,
            typed,
        }
    }
}

/// What was typed in a session since its last request, as far as it tells
/// that one was just sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Line {
    #[default]
    Nothing,
    /// Text that Enter makes a request of.
    Request,
    /// A command of the agent, which starts no turn.
    Command,
    /// A request was sent, and the agent has not said that it began. The
    /// line is empty by then, and the agent still seems to be at rest.
    Sent,
}

/// What has an agent that runs without its terminal (ADR 0072) told
/// something, as a message of its user. Nobody waits for an answer.
pub(crate) fn told_by_gypaete(words: &str, besides: &str) -> HostRequest {
    static SAID: AtomicU64 = AtomicU64::new(1);
    let number = SAID.fetch_add(1, Ordering::Relaxed);
    HostRequest::Conversation {
        subscription: 0,
        ticket: 0,
        request: ConversationRequest::Say(Say {
            // Not the one of a message of a daemon before this one.
            key: format!("gypaete-{}-{number}", now_ms()),
            text: format!("{words}\n\n{besides}").trim_end().to_owned(),
            pictures: Vec::new(),
        }),
    }
}

#[derive(Debug, Default)]
pub(crate) struct Messages {
    held: Vec<Message>,
    looks: HashMap<SessionId, Look>,
    lines: HashMap<SessionId, Line>,
}

/// What came of [`Messages::advance`].
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Advance {
    /// To be sent to the host of the session, in this order.
    pub(crate) requests: Vec<HostRequest>,
    /// The message about this was written.
    pub(crate) written: Option<Topic>,
}

impl Messages {
    /// Holds a message for the agent of a session until it can be written.
    pub(crate) fn post(&mut self, session: &SessionId, topic: Topic, text: &str) {
        self.post_with(session, topic, text, "");
    }

    /// The same, with what goes with it: `text` is then one line, which asks
    /// for the rest to be dealt with.
    pub(crate) fn post_with(
        &mut self,
        session: &SessionId,
        topic: Topic,
        text: &str,
        besides: &str,
    ) {
        self.withdraw(session, topic);
        self.held.push(Message {
            session: session.clone(),
            topic,
            text: as_a_request(text),
            besides: besides.to_owned(),
        });
    }

    /// Forgets the messages about this that were not written, but for the
    /// sessions to `keep`.
    pub(crate) fn keep_only(&mut self, topic: Topic, keep: &[SessionId]) {
        self.held
            .retain(|message| message.topic != topic || keep.contains(&message.session));
    }

    /// Forgets a message that was not written.
    pub(crate) fn withdraw(&mut self, session: &SessionId, topic: Topic) {
        self.held
            .retain(|message| message.session != *session || message.topic != topic);
    }

    /// Forgets the answers that were not written, but for those `keep` holds
    /// for, given the session and the question.
    pub(crate) fn retain_answers(&mut self, keep: impl Fn(&SessionId, u64) -> bool) {
        self.held.retain(|message| match message.topic {
            Topic::Answer(id) => keep(&message.session, id),
            _ => true,
        });
    }

    /// The same of the answers to what is written.
    pub(crate) fn retain_decisions(&mut self, keep: impl Fn(&SessionId, u64) -> bool) {
        self.held.retain(|message| match message.topic {
            Topic::Decision(id) => keep(&message.session, id),
            _ => true,
        });
    }

    /// Whether a message about this is held for a session.
    pub(crate) fn holds(&self, session: &SessionId, topic: Topic) -> bool {
        self.held
            .iter()
            .any(|message| message.session == *session && message.topic == topic)
    }

    /// Forgets a session: it was closed.
    pub(crate) fn forget(&mut self, session: &SessionId) {
        self.held.retain(|message| message.session != *session);
        self.lost(session);
    }

    /// The host of a session is gone, and what was known of its terminal
    /// with it. What is held stays, for when the session runs again.
    pub(crate) fn lost(&mut self, session: &SessionId) {
        self.looks.remove(session);
        self.lines.remove(session);
    }

    /// The sessions to [`Self::advance`]: those a message is held for, and
    /// those whose screen is followed.
    pub(crate) fn sessions(&self) -> Vec<SessionId> {
        let mut sessions: Vec<SessionId> = self
            .held
            .iter()
            .map(|message| message.session.clone())
            .chain(self.looks.keys().cloned())
            .collect();
        sessions.sort_unstable();
        sessions.dedup();
        sessions
    }

    /// Takes note of what a user types in a session, whose agent has this
    /// `status`.
    pub(crate) fn typed(&mut self, session: &SessionId, bytes: &[u8], status: Status) {
        if let Some(look) = self.looks.get_mut(session) {
            look.seen = Seen::Before;
        }
        // What an agent that waits is given is an answer, also when it is
        // typed out: no turn begins with it, and what is held would wait
        // for one after the agent is done. A request that is sent while the
        // agent works is reported as any other (Claude Code 2.1.347).
        if status == Status::Waiting {
            return;
        }
        let line = self.lines.entry(session.clone()).or_default();
        *line = line.with(bytes);
    }

    /// Takes note of what the agent of a session reports.
    pub(crate) fn reported(&mut self, session: &SessionId, kind: AgentEventKind) {
        if matches!(kind, AgentEventKind::Started | AgentEventKind::TurnStarted) {
            self.lines.remove(session);
        }
    }

    /// Takes in a frame of the terminal of a session, if it is one that was
    /// asked for here.
    pub(crate) fn frame(&mut self, session: &SessionId, subscription: u64, frame: &Frame) {
        let Some(look) = self.looks.get_mut(session) else {
            return;
        };
        if look.subscription != subscription {
            return;
        }
        look.asked = false;
        if look.seen != Seen::Before {
            // After one that does not apply, a whole one is asked for.
            look.seen = match frame.apply(&mut look.screen) {
                Ok(()) => Seen::Now,
                Err(_) => Seen::Before,
            };
        }
    }

    /// Why a message about this is not written to a session at this moment.
    /// `None` when it can be. `info` is the session, when it runs.
    pub(crate) fn why_held(
        &self,
        session: &SessionId,
        topic: Topic,
        info: Option<&SessionInfo>,
    ) -> Option<Held> {
        let Some(info) = info.filter(|info| info.exit.is_none() && !info.stopped) else {
            return Some(Held::NotRunning);
        };
        match info.status {
            Status::None => return Some(Held::Starting),
            // Between two turns, with tasks in the background.
            Status::Working if info.is_at_rest() && !topic.waits_for_the_end() => {}
            Status::Working => return Some(Held::Working),
            Status::Waiting => return Some(Held::Waiting),
            Status::Idle | Status::Done => {}
        }
        if self.lines.get(session) == Some(&Line::Sent) {
            return Some(Held::Sent);
        }
        // There is no line that the user types in: what they write is in
        // their window until they send it.
        if info.conversation {
            return None;
        }
        let look = match self.looks.get(session) {
            Some(look) if look.seen == Seen::Now => look,
            Some(look) if look.typed => return Some(Held::Typed),
            _ => return Some(Held::Shortly),
        };
        let is_empty = look.screen.modes.contains(Modes::BRACKETED_PASTE)
            && Agent::from_name(&info.agent)
                .is_some_and(|agent| agent.shows_an_empty_line(&look.screen));
        (!is_empty).then_some(Held::Typed)
    }

    /// Goes as far as it can with what is held for a session, after
    /// something happened. `next_subscription` numbers what is asked of
    /// hosts.
    pub(crate) fn advance(
        &mut self,
        session: &SessionId,
        info: Option<&SessionInfo>,
        next_subscription: &mut u64,
    ) -> Advance {
        let mut advance = Advance::default();
        // The first that the agent is at rest for: one that waits for more
        // than another does not hold it up.
        let mut of_it = self.held.iter().enumerate();
        let first = of_it.find_map(|(index, message)| {
            if message.session != *session {
                return None;
            }
            let held = self.why_held(session, message.topic, info);
            matches!(held, None | Some(Held::Typed | Held::Sent | Held::Shortly))
                .then_some((index, held))
        });
        let Some((first, held)) = first else {
            // An agent at work draws all the time: nobody looks.
            if let Some(look) = self.looks.remove(session) {
                advance.requests.push(HostRequest::Unsubscribe {
                    subscription: look.subscription,
                });
            }
            return advance;
        };
        if held.is_none() && info.is_some_and(|info| info.conversation) {
            let message = self.held.remove(first);
            advance
                .requests
                .push(told_by_gypaete(&message.text, &message.besides));
            advance.written = Some(message.topic);
            self.lines.insert(session.clone(), Line::Sent);
            return advance;
        }
        if held.is_none()
            && let Some(look) = self.looks.remove(session)
        {
            let message = self.held.remove(first);
            // In one piece: nothing the user types comes in between.
            let apart = info
                .filter(|_| !message.besides.is_empty())
                .and_then(|info| Agent::from_name(&info.agent))
                .and_then(|agent| agent.told(&message.text, &message.besides));
            let bytes = apart.unwrap_or_else(|| {
                let Message { text, besides, .. } = &message;
                let all = format!("{text}\n\n{besides}");
                let mut bytes = encode_paste(all.trim_end(), look.screen.modes);
                bytes.push(b'\r');
                bytes
            });
            advance.requests.extend([
                HostRequest::Input {
                    subscription: look.subscription,
                    input: Input {
                        bytes,
                        // Whoever is reading further up stays there.
                        report: true,
                    },
                },
                HostRequest::Unsubscribe {
                    subscription: look.subscription,
                },
            ]);
            advance.written = Some(message.topic);
            // The next one waits for this one to be taken.
            self.lines.insert(session.clone(), Line::Sent);
            return advance;
        }
        let look = self
            .looks
            .entry(session.clone())
            .or_insert_with(|| Look::new(next_subscription, false));
        if look.seen == Seen::Now {
            look.typed = held == Some(Held::Typed);
        }
        if look.seen == Seen::Before {
            advance.requests.push(HostRequest::Unsubscribe {
                subscription: look.subscription,
            });
            *look = Look::new(next_subscription, look.typed);
        }
        if !look.asked {
            // Answered at once the first time, then when the screen changes.
            look.asked = true;
            advance.requests.push(HostRequest::NextFrame {
                subscription: look.subscription,
            });
        }
        advance
    }
}

impl Line {
    /// What the line is once this was typed. What moves the cursor, opens a
    /// menu or erases says nothing: at worst a request is not seen to be
    /// one.
    fn with(self, bytes: &[u8]) -> Self {
        const PASTE: &[u8] = b"\x1b[200~";
        let (text, entered) = match bytes {
            // A new line in the request.
            b"\x1b\r" => (bytes, false),
            [text @ .., b'\r'] => (text, true),
            _ => (bytes, false),
        };
        let started = match (self, text.first()) {
            (Line::Request | Line::Command, _) => self,
            (_, None) => self,
            (_, Some(b'/' | b'!')) => Line::Command,
            (_, Some(first)) if *first >= b' ' && *first != 0x7f => Line::Request,
            (_, Some(_)) if text.starts_with(PASTE) => Line::Request,
            _ => Line::Nothing,
        };
        match (entered, started) {
            (false, started) => started,
            (true, Line::Request) => Line::Sent,
            (true, Line::Command) => Line::Nothing,
            (true, other) => other,
        }
    }
}

/// A message as an agent takes it for a request: what starts with a sign can
/// be a command to it.
fn as_a_request(text: &str) -> String {
    let text: String = text
        .trim()
        .chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect();
    if text.starts_with(char::is_alphanumeric) {
        text
    } else {
        format!("Gypaete: {text}")
    }
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig, GridSize};

    use super::*;

    const RULE: &str = "──────────────────────────────";

    /// A frame of a terminal where the line of Claude Code holds `typed`.
    fn showing(typed: &str) -> Frame {
        let mut emulator = Emulator::new(GridSize::new(30, 5), EmulatorConfig::default());
        let screen = format!("\x1b[?2004h{RULE}\r\n❯ {typed}\r\n{RULE}\x1b[2;3H");
        emulator.advance(screen.as_bytes());
        let mut screen = Snapshot::default();
        emulator.snapshot(&mut screen);
        Frame::diff(None, &screen).expect("a whole screen")
    }

    fn agent(status: Status) -> SessionInfo {
        SessionInfo {
            id: SessionId::new("7"),
            agent: "claude".to_owned(),
            status,
            ..a_session()
        }
    }

    fn a_session() -> SessionInfo {
        SessionInfo {
            id: SessionId::new("0"),
            name: String::new(),
            program: "claude".to_owned(),
            args: Vec::new(),
            cwd: "/".to_owned(),
            created_unix_ms: 0,
            size: GridSize::new(30, 5),
            title: String::new(),
            exit: None,
            pid: 1,
            agent: String::new(),
            status: Status::None,
            status_detail: String::new(),
            status_unix_ms: 0,
            background_tasks: 0,
            model: String::new(),
            repository: String::new(),
            worktree: String::new(),
            host_is_another_build: false,
            stopped: false,
            proposals: Vec::new(),
            handovers: Vec::new(),
            review: None,
            conversation: false,
        }
    }

    /// The messages of one session, advanced after each thing that happens
    /// as the daemon does.
    struct Session {
        messages: Messages,
        id: SessionId,
        next: u64,
    }

    impl Session {
        fn new(text: &str) -> Self {
            let id = SessionId::new("7");
            let mut messages = Messages::default();
            messages.post(&id, Topic::Update, text);
            Self {
                messages,
                id,
                next: 1,
            }
        }

        fn advance(&mut self, status: Status) -> Advance {
            let info = agent(status);
            self.messages.advance(&self.id, Some(&info), &mut self.next)
        }

        /// What is written to the terminal, if anything is.
        fn written(&mut self, status: Status) -> Option<String> {
            let advance = self.advance(status);
            let written = advance.requests.into_iter().find_map(|request| {
                let HostRequest::Input { input, .. } = request else {
                    return None;
                };
                Some(String::from_utf8(input.bytes).expect("text"))
            });
            assert_eq!(written.is_some(), advance.written.is_some());
            written
        }

        fn shows(&mut self, typed: &str) {
            let subscription = self.next - 1;
            self.messages.frame(&self.id, subscription, &showing(typed));
        }

        fn types(&mut self, bytes: &[u8], status: Status) {
            self.messages.typed(&self.id, bytes, status);
        }

        fn why(&self, status: Status) -> Option<Held> {
            let info = agent(status);
            self.messages.why_held(&self.id, Topic::Update, Some(&info))
        }
    }

    #[test]
    fn a_message_is_written_whole_to_an_agent_at_rest() {
        let mut session = Session::new("Do it.\nThen say so.");
        // The screen is asked for first.
        assert_eq!(
            session.advance(Status::Done).requests,
            [HostRequest::NextFrame { subscription: 1 }]
        );
        assert_eq!(session.written(Status::Done), None);
        session.shows("");
        assert_eq!(
            session.written(Status::Done).as_deref(),
            Some("\x1b[200~Do it.\nThen say so.\x1b[201~\r")
        );
        // Once.
        assert!(session.messages.sessions().is_empty());
        assert_eq!(session.advance(Status::Done), Advance::default());
    }

    #[test]
    fn what_goes_with_a_message_is_told_apart() {
        let mut session = Session::new("Do it.");
        let id = session.id.clone();
        session.messages.forget(&id);
        let topic = Topic::Handover(3);
        session.messages.post_with(&id, topic, "Do this:", "/clear");
        session.advance(Status::Done);
        session.shows("");
        assert_eq!(
            session.written(Status::Done).as_deref(),
            Some("Do this: \x1b[200~/clear\x1b[201~\r")
        );
    }

    #[test]
    fn it_waits_for_the_agent_to_be_at_rest_without_looking() {
        let mut session = Session::new("Do it.");
        for (status, why) in [
            (Status::None, Held::Starting),
            (Status::Working, Held::Working),
            (Status::Waiting, Held::Waiting),
        ] {
            assert_eq!(session.advance(status), Advance::default());
            assert_eq!(session.why(status), Some(why));
        }
        session.advance(Status::Idle);
        // It goes to work while its screen is looked at.
        assert_eq!(
            session.advance(Status::Working).requests,
            [HostRequest::Unsubscribe { subscription: 1 }]
        );
        assert_eq!(session.messages.sessions().len(), 1);
    }

    #[test]
    fn tasks_in_the_background_hold_an_update_but_no_request() {
        let mut session = Session::new("Take it in.");
        let id = session.id.clone();
        let between_turns = SessionInfo {
            background_tasks: 1,
            ..agent(Status::Working)
        };
        let advance = |session: &mut Session, info: &SessionInfo| {
            session.messages.advance(&id, Some(info), &mut session.next)
        };
        assert_eq!(advance(&mut session, &between_turns), Advance::default());

        // It came after, and goes first.
        let request = Topic::Handover(3);
        session
            .messages
            .post_with(&id, request, "Do this:", "Fix it.");
        // Not in the middle of a turn.
        let in_a_turn = agent(Status::Working);
        assert_eq!(advance(&mut session, &in_a_turn), Advance::default());
        advance(&mut session, &between_turns);
        session.shows("");
        let why =
            |session: &Session, topic| session.messages.why_held(&id, topic, Some(&between_turns));
        assert_eq!(why(&session, request), None);
        assert_eq!(why(&session, Topic::Update), Some(Held::Working));
        assert_eq!(advance(&mut session, &between_turns).written, Some(request));
        assert!(session.messages.holds(&id, Topic::Update));
        assert_eq!(advance(&mut session, &between_turns), Advance::default());
    }

    #[test]
    fn it_waits_for_what_the_user_types_to_be_gone() {
        let mut session = Session::new("Do it.");
        session.advance(Status::Done);
        session.shows("half a tho");
        assert_eq!(session.written(Status::Done), None);
        assert_eq!(session.why(Status::Done), Some(Held::Typed));

        // It was erased, and a key came after the screen that shows it: that
        // screen is worth nothing, and another one is asked for.
        session.types(b"x", Status::Done);
        session.shows("");
        assert_eq!(session.why(Status::Done), Some(Held::Typed));
        assert_eq!(
            session.advance(Status::Done).requests,
            [
                HostRequest::Unsubscribe { subscription: 1 },
                HostRequest::NextFrame { subscription: 2 }
            ]
        );
        assert_eq!(session.why(Status::Done), Some(Held::Typed));
        session.shows("x");
        assert_eq!(session.written(Status::Done), None);

        // It was sent: the line is empty, and the agent not at work yet.
        session.types(b"\r", Status::Done);
        session.advance(Status::Done);
        session.shows("");
        assert_eq!(session.written(Status::Done), None);
        assert_eq!(session.why(Status::Done), Some(Held::Sent));
        session
            .messages
            .reported(&session.id, AgentEventKind::TurnStarted);
        assert_eq!(session.written(Status::Working), None);
        session.advance(Status::Done);
        session.shows("");
        assert!(session.written(Status::Done).is_some());
    }

    #[test]
    fn an_answer_that_is_typed_out_is_no_request() {
        let mut session = Session::new("Do it.");
        for key in [&b"t"[..], b"e", b"a", b"l", b"\r"] {
            session.types(key, Status::Waiting);
        }
        // The turn it was asked in goes on, and ends.
        for kind in [AgentEventKind::Unblocked, AgentEventKind::TurnEnded] {
            session.messages.reported(&session.id, kind);
        }
        session.advance(Status::Done);
        session.shows("");
        assert_eq!(session.why(Status::Done), None);
        assert!(session.written(Status::Done).is_some());
    }

    #[test]
    fn it_waits_for_the_comments_of_the_user_to_be_taken() {
        let mut session = Session::new("Do it.");
        let comments = Agent::Claude.told("Deal with these:", "1. a.rs, line 3");
        session.types(&comments.expect("it can be told"), Status::Done);
        session.advance(Status::Done);
        session.shows("");
        assert_eq!(session.written(Status::Done), None);
        assert_eq!(session.why(Status::Done), Some(Held::Sent));
        session
            .messages
            .reported(&session.id, AgentEventKind::TurnStarted);
        assert!(session.written(Status::Done).is_some());
    }

    #[test]
    fn the_next_message_waits_for_the_first_to_be_taken() {
        let mut session = Session::new("One.");
        session.advance(Status::Done);
        session.shows("");
        assert!(session.written(Status::Done).is_some());
        session.messages.post(&session.id, Topic::Update, "Two.");
        session.advance(Status::Done);
        session.shows("");
        assert_eq!(session.written(Status::Done), None);
        session
            .messages
            .reported(&session.id, AgentEventKind::TurnStarted);
        assert!(session.written(Status::Done).is_some());
    }

    #[test]
    fn a_session_that_is_stopped_keeps_what_is_held_and_one_that_is_closed_does_not() {
        let mut session = Session::new("Do it.");
        session.advance(Status::Done);
        session.messages.lost(&session.id);
        let id = session.id.clone();
        assert_eq!(
            session.messages.advance(&id, None, &mut session.next),
            Advance::default()
        );
        assert_eq!(session.messages.sessions(), std::slice::from_ref(&id));
        session.messages.forget(&id);
        assert!(session.messages.sessions().is_empty());
    }

    #[test]
    fn what_is_typed_tells_a_request_from_a_command() {
        let after = |typed: &[&[u8]]| {
            typed
                .iter()
                .fold(Line::Nothing, |line, bytes| line.with(bytes))
        };
        assert_eq!(after(&[b"f", b"i", b"x", b"\r"]), Line::Sent);
        assert_eq!(after(&[b"\x1b[200~fix\nit\x1b[201~", b"\r"]), Line::Sent);
        assert_eq!(after(&[b"fix\r"]), Line::Sent);
        assert_eq!(after(&[b"\xc3\xa9", b"\x1b\r"]), Line::Request);
        for typed in [&[&b"/model"[..], b"\r"][..], &[b"\r"], &[b"\x1b[B", b"\r"]] {
            assert_eq!(after(typed), Line::Nothing, "{typed:?}");
        }
        // Anything typed after it is looked at on the screen.
        assert_eq!(after(&[b"fix", b"\r", b"\x03"]), Line::Nothing);
    }

    #[test]
    fn nothing_in_a_message_is_a_command_or_a_key() {
        assert_eq!(as_a_request("  Fix it.\u{1b}[A\r\n"), "Fix it.[A");
        assert_eq!(as_a_request("/clear"), "Gypaete: /clear");
    }
}
