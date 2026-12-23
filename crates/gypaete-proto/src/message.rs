//! The messages of the two protocols, as the rest of the code base sees them.
//!
//! Each type converts to and from the type generated from the schema. The
//! conversion from the wire is where a message is checked: a session-scoped
//! request without a session, or a size that is not one, never gets further.
//!
//! Every enumeration of messages has an `Unknown` case. It is what a message
//! from a newer version decodes to when this version does not know it, so
//! that the receiver can say so instead of treating it as an error.

use std::fmt;

use gypaete_term::GridSize;

use crate::frame::Frame;
use crate::framing::{ProtocolError, WireMessage};
use crate::wire;

/// Identifies a session on one daemon.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    /// `None` when the exit code could not be read.
    pub code: Option<u32>,
}

/// A session: one program running in a pseudo-terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    /// Label chosen when the session was created; may be empty.
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    /// When the program was started, in milliseconds since the Unix epoch.
    pub created_unix_ms: u64,
    pub size: GridSize,
    /// Window title set by the program; empty when it set none.
    pub title: String,
    /// `Some` once the program has exited. The session stays, with its last
    /// screen, until it is closed.
    pub exit: Option<Exit>,
    /// Process identifier of the program; 0 if unknown.
    pub pid: u32,
}

impl SessionInfo {
    /// What to call the session in a list: its name, else the title the
    /// program set, else the program.
    pub fn label(&self) -> &str {
        [&self.name, &self.title, &self.program]
            .into_iter()
            .find(|label| !label.is_empty())
            .map_or("", String::as_str)
    }
}

/// What to run in a new session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreateSession {
    /// Empty: the shell of the daemon's user.
    pub program: String,
    pub args: Vec<String>,
    /// Empty: the home directory of the daemon's user.
    pub cwd: String,
    /// The complete environment of the program. Empty: the daemon's own.
    pub env: Vec<(String, String)>,
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
    pub name: String,
}

/// Bytes for the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub bytes: Vec<u8>,
    /// A report the program asked for, such as a mouse event: unlike typing,
    /// it does not bring the view back to the bottom of the history.
    pub report: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resize {
    pub size: GridSize,
    /// Size of one cell in pixels, `(0, 0)` when unknown.
    pub cell_pixels: (u16, u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// The receiver does not know this request.
    Unsupported,
    /// No such session.
    NotFound,
    /// The request was understood and could not be carried out.
    Failed,
    /// The request is malformed.
    Invalid,
    /// A code this version does not know.
    Unknown,
}

/// A request that failed, with a message meant for the user.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ErrorReply {
    pub code: ErrorCode,
    pub message: String,
}

impl ErrorReply {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

// --------------------------------------------------------- Client protocol

/// What a client asks of the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientRequest {
    /// Answered with [`ServerReply::Sessions`].
    ListSessions,
    /// Asks for a [`ServerEvent`] whenever a session appears, changes or
    /// goes away. Answered with [`ServerReply::Ok`].
    Subscribe,
    /// Answered with [`ServerReply::Session`].
    CreateSession(CreateSession),
    /// Starts receiving a session's terminal. Answered with
    /// [`ServerReply::Session`].
    Attach(SessionId),
    /// Answered with [`ServerReply::Ok`].
    Detach(SessionId),
    /// Answered with [`ServerReply::Frame`] once the screen differs from the
    /// previous frame this client received, which can be much later.
    NextFrame(SessionId),
    /// Not answered.
    Input { session: SessionId, input: Input },
    /// Not answered.
    Resize { session: SessionId, resize: Resize },
    /// Scrolls through the history; positive goes back. Not answered.
    Scroll { session: SessionId, lines: i32 },
    /// Hangs up on the program if it still runs, and forgets the session.
    /// Answered with [`ServerReply::Ok`].
    CloseSession(SessionId),
    /// A request this version does not know.
    Unknown,
}

/// Client to daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientMessage {
    /// Echoed in the reply; 0 when no reply is expected.
    pub id: u64,
    pub request: ClientRequest,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ServerReply {
    Ok,
    Error(ErrorReply),
    Sessions(Vec<SessionInfo>),
    Session(SessionInfo),
    Frame(Frame),
}

/// Something the daemon tells a client without being asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    SessionAdded(SessionInfo),
    /// Title, size or exit.
    SessionChanged(SessionInfo),
    SessionRemoved(SessionId),
    Bell(SessionId),
    /// The program asked to copy this text to the clipboard.
    ClipboardStore {
        session: SessionId,
        text: String,
    },
}

/// Daemon to client.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerMessage {
    Reply {
        /// The `id` of the request this answers.
        to: u64,
        reply: ServerReply,
    },
    Event(ServerEvent),
    /// A message this version does not know.
    Unknown,
}

// ----------------------------------------------------------- Host protocol

/// Daemon to host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostRequest {
    /// Asks for the next frame of a subscription; an unknown subscription is
    /// created, and its first frame is full. Answered with
    /// [`HostMessage::Frame`] once the screen differs from the previous one.
    NextFrame {
        subscription: u64,
    },
    Unsubscribe {
        subscription: u64,
    },
    Input(Input),
    Resize(Resize),
    /// Scrolls through the history; positive goes back.
    Scroll {
        lines: i32,
    },
    /// Hangs up on the program if it still runs, then exits.
    Close,
    /// A request this version does not know.
    Unknown,
}

/// Host to daemon.
#[derive(Clone, Debug, PartialEq)]
pub enum HostMessage {
    /// Sent first, then again whenever the title, the size or the exit status
    /// changes.
    Info(SessionInfo),
    Frame {
        subscription: u64,
        frame: Frame,
    },
    Bell,
    ClipboardStore(String),
    /// A message this version does not know.
    Unknown,
}

// -------------------------------------------------------------- Conversions

impl WireMessage for ClientMessage {
    type Proto = wire::ClientMessage;

    fn to_proto(&self) -> wire::ClientMessage {
        use wire::client_message::Body;
        let (session, body) = match &self.request {
            ClientRequest::ListSessions => (None, Body::ListSessions(wire::ListSessions {})),
            ClientRequest::Subscribe => (None, Body::Subscribe(wire::Subscribe {})),
            ClientRequest::CreateSession(create) => (
                None,
                Body::CreateSession(wire::CreateSession {
                    program: create.program.clone(),
                    args: create.args.clone(),
                    cwd: create.cwd.clone(),
                    env: create
                        .env
                        .iter()
                        .map(|(name, value)| wire::EnvVar {
                            name: name.clone(),
                            value: value.clone(),
                        })
                        .collect(),
                    size: Some(size_to_wire(create.size)),
                    cell_width: u32::from(create.cell_pixels.0),
                    cell_height: u32::from(create.cell_pixels.1),
                    name: create.name.clone(),
                }),
            ),
            ClientRequest::Attach(session) => (Some(session), Body::Attach(wire::Attach {})),
            ClientRequest::Detach(session) => (Some(session), Body::Detach(wire::Detach {})),
            ClientRequest::NextFrame(session) => {
                (Some(session), Body::NextFrame(wire::NextFrame {}))
            }
            ClientRequest::Input { session, input } => {
                (Some(session), Body::Input(input_to_wire(input)))
            }
            ClientRequest::Resize { session, resize } => {
                (Some(session), Body::Resize(resize_to_wire(*resize)))
            }
            ClientRequest::Scroll { session, lines } => {
                (Some(session), Body::Scroll(wire::Scroll { lines: *lines }))
            }
            ClientRequest::CloseSession(session) => {
                (Some(session), Body::CloseSession(wire::CloseSession {}))
            }
            ClientRequest::Unknown => {
                return wire::ClientMessage {
                    id: self.id,
                    ..Default::default()
                };
            }
        };
        wire::ClientMessage {
            id: self.id,
            session: session.map(|session| session.0.clone()).unwrap_or_default(),
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::ClientMessage) -> Result<Self, ProtocolError> {
        use wire::client_message::Body;
        let session = || {
            if proto.session.is_empty() {
                Err(ProtocolError::malformed("a request without its session"))
            } else {
                Ok(SessionId(proto.session.clone()))
            }
        };
        let request = match proto.body {
            Some(Body::ListSessions(_)) => ClientRequest::ListSessions,
            Some(Body::Subscribe(_)) => ClientRequest::Subscribe,
            Some(Body::CreateSession(create)) => ClientRequest::CreateSession(CreateSession {
                program: create.program,
                args: create.args,
                cwd: create.cwd,
                env: create
                    .env
                    .into_iter()
                    .map(|variable| (variable.name, variable.value))
                    .collect(),
                // A client that does not know its size yet gets the default.
                size: match create.size {
                    Some(size) => size_from_wire(Some(size))?,
                    None => GridSize::default(),
                },
                cell_pixels: cell_pixels_from_wire(create.cell_width, create.cell_height),
                name: create.name,
            }),
            Some(Body::Attach(_)) => ClientRequest::Attach(session()?),
            Some(Body::Detach(_)) => ClientRequest::Detach(session()?),
            Some(Body::NextFrame(_)) => ClientRequest::NextFrame(session()?),
            Some(Body::Input(input)) => ClientRequest::Input {
                session: session()?,
                input: input_from_wire(input),
            },
            Some(Body::Resize(resize)) => ClientRequest::Resize {
                session: session()?,
                resize: resize_from_wire(resize)?,
            },
            Some(Body::Scroll(scroll)) => ClientRequest::Scroll {
                session: session()?,
                lines: scroll.lines,
            },
            Some(Body::CloseSession(_)) => ClientRequest::CloseSession(session()?),
            None => ClientRequest::Unknown,
        };
        Ok(ClientMessage {
            id: proto.id,
            request,
        })
    }
}

impl WireMessage for ServerMessage {
    type Proto = wire::ServerMessage;

    fn to_proto(&self) -> wire::ServerMessage {
        use wire::server_message::Body;
        use wire::{session_event, terminal_event};
        let (reply_to, body) = match self {
            ServerMessage::Reply { to, reply } => (
                *to,
                match reply {
                    ServerReply::Ok => Body::Ok(wire::Ok {}),
                    ServerReply::Error(error) => Body::Error(wire::Error {
                        code: match error.code {
                            ErrorCode::Unsupported => wire::ErrorCode::Unsupported,
                            ErrorCode::NotFound => wire::ErrorCode::NotFound,
                            ErrorCode::Failed => wire::ErrorCode::Failed,
                            ErrorCode::Invalid => wire::ErrorCode::Invalid,
                            ErrorCode::Unknown => wire::ErrorCode::Unspecified,
                        } as i32,
                        message: error.message.clone(),
                    }),
                    ServerReply::Sessions(sessions) => Body::Sessions(wire::SessionList {
                        sessions: sessions.iter().map(session_to_wire).collect(),
                    }),
                    ServerReply::Session(session) => Body::Session(session_to_wire(session)),
                    ServerReply::Frame(frame) => Body::Frame(frame.0.clone()),
                },
            ),
            ServerMessage::Event(event) => (
                0,
                match event {
                    ServerEvent::SessionAdded(session) => Body::SessionEvent(wire::SessionEvent {
                        event: Some(session_event::Event::Added(session_to_wire(session))),
                    }),
                    ServerEvent::SessionChanged(session) => {
                        Body::SessionEvent(wire::SessionEvent {
                            event: Some(session_event::Event::Changed(session_to_wire(session))),
                        })
                    }
                    ServerEvent::SessionRemoved(session) => {
                        Body::SessionEvent(wire::SessionEvent {
                            event: Some(session_event::Event::Removed(session.0.clone())),
                        })
                    }
                    ServerEvent::Bell(session) => Body::TerminalEvent(wire::TerminalEvent {
                        session: session.0.clone(),
                        event: Some(terminal_event::Event::Bell(wire::Bell {})),
                    }),
                    ServerEvent::ClipboardStore { session, text } => {
                        Body::TerminalEvent(wire::TerminalEvent {
                            session: session.0.clone(),
                            event: Some(terminal_event::Event::ClipboardStore(text.clone())),
                        })
                    }
                },
            ),
            ServerMessage::Unknown => return wire::ServerMessage::default(),
        };
        wire::ServerMessage {
            reply_to,
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::ServerMessage) -> Result<Self, ProtocolError> {
        use wire::server_message::Body;
        use wire::{session_event, terminal_event};
        let reply = |reply| ServerMessage::Reply {
            to: proto.reply_to,
            reply,
        };
        Ok(match proto.body {
            Some(Body::Ok(_)) => reply(ServerReply::Ok),
            Some(Body::Error(error)) => reply(ServerReply::Error(ErrorReply {
                code: match wire::ErrorCode::try_from(error.code) {
                    Ok(wire::ErrorCode::Unsupported) => ErrorCode::Unsupported,
                    Ok(wire::ErrorCode::NotFound) => ErrorCode::NotFound,
                    Ok(wire::ErrorCode::Failed) => ErrorCode::Failed,
                    Ok(wire::ErrorCode::Invalid) => ErrorCode::Invalid,
                    Ok(wire::ErrorCode::Unspecified) | Err(_) => ErrorCode::Unknown,
                },
                message: error.message,
            })),
            Some(Body::Sessions(list)) => reply(ServerReply::Sessions(
                list.sessions
                    .into_iter()
                    .map(session_from_wire)
                    .collect::<Result<_, _>>()?,
            )),
            Some(Body::Session(session)) => {
                reply(ServerReply::Session(session_from_wire(session)?))
            }
            Some(Body::Frame(frame)) => reply(ServerReply::Frame(Frame(frame))),
            Some(Body::SessionEvent(event)) => match event.event {
                Some(session_event::Event::Added(session)) => {
                    ServerMessage::Event(ServerEvent::SessionAdded(session_from_wire(session)?))
                }
                Some(session_event::Event::Changed(session)) => {
                    ServerMessage::Event(ServerEvent::SessionChanged(session_from_wire(session)?))
                }
                Some(session_event::Event::Removed(id)) => {
                    ServerMessage::Event(ServerEvent::SessionRemoved(session_id_from_wire(id)?))
                }
                None => ServerMessage::Unknown,
            },
            Some(Body::TerminalEvent(event)) => {
                let session = session_id_from_wire(event.session)?;
                match event.event {
                    Some(terminal_event::Event::Bell(_)) => {
                        ServerMessage::Event(ServerEvent::Bell(session))
                    }
                    Some(terminal_event::Event::ClipboardStore(text)) => {
                        ServerMessage::Event(ServerEvent::ClipboardStore { session, text })
                    }
                    None => ServerMessage::Unknown,
                }
            }
            None => ServerMessage::Unknown,
        })
    }
}

impl WireMessage for HostRequest {
    type Proto = wire::ToHost;

    fn to_proto(&self) -> wire::ToHost {
        use wire::to_host::Body;
        let (subscription, body) = match self {
            HostRequest::NextFrame { subscription } => {
                (*subscription, Body::NextFrame(wire::NextFrame {}))
            }
            HostRequest::Unsubscribe { subscription } => {
                (*subscription, Body::Unsubscribe(wire::Unsubscribe {}))
            }
            HostRequest::Input(input) => (0, Body::Input(input_to_wire(input))),
            HostRequest::Resize(resize) => (0, Body::Resize(resize_to_wire(*resize))),
            HostRequest::Scroll { lines } => (0, Body::Scroll(wire::Scroll { lines: *lines })),
            HostRequest::Close => (0, Body::Close(wire::Close {})),
            HostRequest::Unknown => return wire::ToHost::default(),
        };
        wire::ToHost {
            subscription,
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::ToHost) -> Result<Self, ProtocolError> {
        use wire::to_host::Body;
        let subscription = proto.subscription;
        Ok(match proto.body {
            Some(Body::NextFrame(_)) => HostRequest::NextFrame { subscription },
            Some(Body::Unsubscribe(_)) => HostRequest::Unsubscribe { subscription },
            Some(Body::Input(input)) => HostRequest::Input(input_from_wire(input)),
            Some(Body::Resize(resize)) => HostRequest::Resize(resize_from_wire(resize)?),
            Some(Body::Scroll(scroll)) => HostRequest::Scroll {
                lines: scroll.lines,
            },
            Some(Body::Close(_)) => HostRequest::Close,
            None => HostRequest::Unknown,
        })
    }
}

impl WireMessage for HostMessage {
    type Proto = wire::FromHost;

    fn to_proto(&self) -> wire::FromHost {
        use wire::from_host::Body;
        let (subscription, body) = match self {
            HostMessage::Info(session) => (0, Body::Info(session_to_wire(session))),
            HostMessage::Frame {
                subscription,
                frame,
            } => (*subscription, Body::Frame(frame.0.clone())),
            HostMessage::Bell => (0, Body::Bell(wire::Bell {})),
            HostMessage::ClipboardStore(text) => (0, Body::ClipboardStore(text.clone())),
            HostMessage::Unknown => return wire::FromHost::default(),
        };
        wire::FromHost {
            subscription,
            body: Some(body),
        }
    }

    fn from_proto(proto: wire::FromHost) -> Result<Self, ProtocolError> {
        use wire::from_host::Body;
        Ok(match proto.body {
            Some(Body::Info(session)) => HostMessage::Info(session_from_wire(session)?),
            Some(Body::Frame(frame)) => HostMessage::Frame {
                subscription: proto.subscription,
                frame: Frame(frame),
            },
            Some(Body::Bell(_)) => HostMessage::Bell,
            Some(Body::ClipboardStore(text)) => HostMessage::ClipboardStore(text),
            None => HostMessage::Unknown,
        })
    }
}

fn session_to_wire(session: &SessionInfo) -> wire::Session {
    wire::Session {
        id: session.id.0.clone(),
        name: session.name.clone(),
        program: session.program.clone(),
        args: session.args.clone(),
        cwd: session.cwd.clone(),
        created_unix_ms: session.created_unix_ms,
        size: Some(size_to_wire(session.size)),
        title: session.title.clone(),
        exited: session.exit.is_some(),
        exit_code: session.exit.and_then(|exit| exit.code),
        pid: session.pid,
    }
}

fn session_from_wire(session: wire::Session) -> Result<SessionInfo, ProtocolError> {
    Ok(SessionInfo {
        id: session_id_from_wire(session.id)?,
        name: session.name,
        program: session.program,
        args: session.args,
        cwd: session.cwd,
        created_unix_ms: session.created_unix_ms,
        size: size_from_wire(session.size)?,
        title: session.title,
        exit: session.exited.then_some(Exit {
            code: session.exit_code,
        }),
        pid: session.pid,
    })
}

fn session_id_from_wire(id: String) -> Result<SessionId, ProtocolError> {
    if id.is_empty() {
        Err(ProtocolError::malformed("a session without an identifier"))
    } else {
        Ok(SessionId(id))
    }
}

fn size_to_wire(size: GridSize) -> wire::GridSize {
    wire::GridSize {
        cols: u32::from(size.cols),
        rows: u32::from(size.rows),
    }
}

fn size_from_wire(size: Option<wire::GridSize>) -> Result<GridSize, ProtocolError> {
    let size = size.ok_or_else(|| ProtocolError::malformed("a size is missing"))?;
    match (u16::try_from(size.cols), u16::try_from(size.rows)) {
        (Ok(cols), Ok(rows)) if cols > 0 && rows > 0 => Ok(GridSize::new(cols, rows)),
        _ => Err(ProtocolError::malformed(format!(
            "{} by {} is not the size of a terminal",
            size.cols, size.rows
        ))),
    }
}

/// A cell size too large to be one is treated as unknown.
fn cell_pixels_from_wire(width: u32, height: u32) -> (u16, u16) {
    match (u16::try_from(width), u16::try_from(height)) {
        (Ok(width), Ok(height)) => (width, height),
        _ => (0, 0),
    }
}

fn input_to_wire(input: &Input) -> wire::Input {
    wire::Input {
        data: input.bytes.clone(),
        report: input.report,
    }
}

fn input_from_wire(input: wire::Input) -> Input {
    Input {
        bytes: input.data,
        report: input.report,
    }
}

fn resize_to_wire(resize: Resize) -> wire::Resize {
    wire::Resize {
        size: Some(size_to_wire(resize.size)),
        cell_width: u32::from(resize.cell_pixels.0),
        cell_height: u32::from(resize.cell_pixels.1),
    }
}

fn resize_from_wire(resize: wire::Resize) -> Result<Resize, ProtocolError> {
    Ok(Resize {
        size: size_from_wire(resize.size)?,
        cell_pixels: cell_pixels_from_wire(resize.cell_width, resize.cell_height),
    })
}

#[cfg(test)]
mod tests {
    use gypaete_term::{Emulator, EmulatorConfig, Snapshot};

    use super::*;
    use crate::framing::{Receiver, Sender};

    fn session(id: &str) -> SessionInfo {
        SessionInfo {
            id: SessionId::new(id),
            name: "review".to_owned(),
            program: "claude".to_owned(),
            args: vec!["--continue".to_owned()],
            cwd: "/home/someone/project".to_owned(),
            created_unix_ms: 1_798_000_000_000,
            size: GridSize::new(112, 34),
            title: "✳ Review the parser".to_owned(),
            exit: None,
            pid: 4242,
        }
    }

    fn exited(id: &str, code: Option<u32>) -> SessionInfo {
        SessionInfo {
            exit: Some(Exit { code }),
            ..session(id)
        }
    }

    fn frame() -> Frame {
        let mut emulator = Emulator::new(GridSize::new(8, 2), EmulatorConfig::default());
        emulator.advance(b"hello");
        let mut snapshot = Snapshot::default();
        emulator.snapshot(&mut snapshot);
        Frame::diff(None, &snapshot).expect("frame")
    }

    fn input() -> Input {
        Input {
            bytes: b"ls\r".to_vec(),
            report: false,
        }
    }

    fn resize() -> Resize {
        Resize {
            size: GridSize::new(100, 30),
            cell_pixels: (9, 18),
        }
    }

    /// Sends each message through a stream and checks what comes out.
    fn round_trip<M: WireMessage + PartialEq + fmt::Debug>(messages: Vec<M>) {
        let mut stream = Vec::new();
        let mut sender = Sender::new(&mut stream);
        for message in &messages {
            sender.send(message).expect("send");
        }
        let mut receiver = Receiver::<_, M>::new(stream.as_slice());
        for message in &messages {
            assert_eq!(&receiver.receive().expect("receive"), message);
        }
        assert!(matches!(receiver.receive(), Err(ProtocolError::Closed)));
    }

    #[test]
    fn client_messages_round_trip() {
        let id = SessionId::new("s1");
        let requests = vec![
            ClientRequest::ListSessions,
            ClientRequest::Subscribe,
            ClientRequest::CreateSession(CreateSession {
                program: "claude".to_owned(),
                args: vec!["--continue".to_owned()],
                cwd: "/tmp".to_owned(),
                env: vec![("PATH".to_owned(), "/bin".to_owned())],
                size: GridSize::new(112, 34),
                cell_pixels: (9, 18),
                name: "review".to_owned(),
            }),
            ClientRequest::Attach(id.clone()),
            ClientRequest::Detach(id.clone()),
            ClientRequest::NextFrame(id.clone()),
            ClientRequest::Input {
                session: id.clone(),
                input: input(),
            },
            ClientRequest::Resize {
                session: id.clone(),
                resize: resize(),
            },
            ClientRequest::Scroll {
                session: id.clone(),
                lines: -3,
            },
            ClientRequest::CloseSession(id),
            ClientRequest::Unknown,
        ];
        round_trip(
            requests
                .into_iter()
                .zip(1..)
                .map(|(request, id)| ClientMessage { id, request })
                .collect(),
        );
    }

    #[test]
    fn server_messages_round_trip() {
        let id = SessionId::new("s1");
        let replies = vec![
            ServerReply::Ok,
            ServerReply::Error(ErrorReply::new(ErrorCode::NotFound, "no such session: s9")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Unsupported, "")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Failed, "program not found")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Invalid, "bad")),
            ServerReply::Error(ErrorReply::new(ErrorCode::Unknown, "?")),
            ServerReply::Sessions(vec![
                session("s1"),
                exited("s2", Some(1)),
                exited("s3", None),
            ]),
            ServerReply::Sessions(Vec::new()),
            ServerReply::Session(session("s1")),
            ServerReply::Frame(frame()),
        ];
        let mut messages: Vec<ServerMessage> = replies
            .into_iter()
            .zip(1..)
            .map(|(reply, to)| ServerMessage::Reply { to, reply })
            .collect();
        messages.extend(
            [
                ServerEvent::SessionAdded(session("s1")),
                ServerEvent::SessionChanged(exited("s1", Some(0))),
                ServerEvent::SessionRemoved(id.clone()),
                ServerEvent::Bell(id.clone()),
                ServerEvent::ClipboardStore {
                    session: id,
                    text: "copied".to_owned(),
                },
            ]
            .map(ServerMessage::Event),
        );
        messages.push(ServerMessage::Unknown);
        round_trip(messages);
    }

    #[test]
    fn host_messages_round_trip() {
        round_trip(vec![
            HostRequest::NextFrame { subscription: 7 },
            HostRequest::Unsubscribe { subscription: 7 },
            HostRequest::Input(input()),
            HostRequest::Input(Input {
                bytes: b"\x1b[<64;3;2M".to_vec(),
                report: true,
            }),
            HostRequest::Resize(resize()),
            HostRequest::Scroll { lines: 5 },
            HostRequest::Close,
            HostRequest::Unknown,
        ]);
        round_trip(vec![
            HostMessage::Info(session("s1")),
            HostMessage::Info(exited("s1", Some(130))),
            HostMessage::Frame {
                subscription: 7,
                frame: frame(),
            },
            HostMessage::Bell,
            HostMessage::ClipboardStore("copied".to_owned()),
            HostMessage::Unknown,
        ]);
    }

    #[test]
    fn a_request_about_a_session_must_name_it() {
        let proto = wire::ClientMessage {
            id: 1,
            session: String::new(),
            body: Some(wire::client_message::Body::Attach(wire::Attach {})),
        };
        assert!(matches!(
            ClientMessage::from_proto(proto),
            Err(ProtocolError::Malformed(_))
        ));
    }

    #[test]
    fn sizes_that_are_not_sizes_are_refused() {
        for (cols, rows) in [(0, 24), (80, 0), (70_000, 24)] {
            let proto = wire::ToHost {
                subscription: 0,
                body: Some(wire::to_host::Body::Resize(wire::Resize {
                    size: Some(wire::GridSize { cols, rows }),
                    cell_width: 0,
                    cell_height: 0,
                })),
            };
            assert!(
                matches!(
                    HostRequest::from_proto(proto),
                    Err(ProtocolError::Malformed(_))
                ),
                "{cols} by {rows}"
            );
        }
    }

    #[test]
    fn a_new_session_without_a_size_gets_the_default() {
        let proto = wire::ClientMessage {
            id: 1,
            session: String::new(),
            body: Some(wire::client_message::Body::CreateSession(
                wire::CreateSession::default(),
            )),
        };
        let message = ClientMessage::from_proto(proto).expect("decodes");
        assert_eq!(
            message.request,
            ClientRequest::CreateSession(CreateSession::default())
        );
    }

    #[test]
    fn a_session_is_called_by_its_name_then_its_title_then_its_program() {
        let mut info = session("s1");
        assert_eq!(info.label(), "review");
        info.name.clear();
        assert_eq!(info.label(), "✳ Review the parser");
        info.title.clear();
        assert_eq!(info.label(), "claude");
    }
}
