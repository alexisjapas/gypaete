//! Sockets turned into events, and messages into bytes.
//!
//! Each connection, to a client or to a host, has a thread that reads it and
//! a thread that writes it. The thread that owns the daemon's state never
//! touches a socket: it receives events and queues messages. A peer that
//! stops reading fills its queue and is dropped, instead of being waited for.

use std::io::{self, BufReader, ErrorKind};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver as Queue, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use gypaete_proto::handshake::{self, Protocol, Told};
use gypaete_proto::{
    ClientMessage, ClientRequest, HostMessage, HostRequest, ProtocolError, Receiver, Sender,
    ServerMessage, SessionId, SessionInfo, WireMessage,
};

use crate::SOFTWARE;
use crate::registry::Event;

/// Messages waiting to be written to one client. Frames cannot pile up, a
/// client has at most one in flight per session; this bounds everything else.
const CLIENT_OUTBOX: usize = 1024;

/// Messages waiting to be written to one host.
const HOST_OUTBOX: usize = 1024;

/// How long a host is given to answer when the daemon connects to it. A host
/// that is stuck must not keep the daemon from starting.
const HOST_HANDSHAKE: Duration = Duration::from_secs(5);

/// The daemon's end of a connection: a queue of messages to write, and a
/// handle on the socket to close it.
pub(crate) struct Link<M> {
    pub(crate) id: u64,
    outbox: SyncSender<M>,
    stream: UnixStream,
    /// Hung up on by the thread that writes, when it ends.
    written: Queue<()>,
}

impl<M> Link<M> {
    /// Queues a message. Returns `false` when the peer is gone or has
    /// stopped reading: the connection is then to be forgotten.
    pub(crate) fn send(&self, message: M) -> bool {
        self.outbox.try_send(message).is_ok()
    }

    pub(crate) fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Lets go of the connection: what was queued is written, and the
    /// peer is then hung up on. Returns what tells when that is done.
    pub(crate) fn finish(self) -> Written {
        Written(self.written)
    }
}

/// What a connection that was let go of still has to write.
pub(crate) struct Written(Queue<()>);

impl Written {
    /// Returns once it is written, or at `deadline`: a peer that does not
    /// read is not waited for.
    pub(crate) fn wait(self, deadline: Instant) {
        // Nothing is ever sent: this ends when the thread that writes
        // does, or in time.
        let _ = self
            .0
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
}

pub(crate) type ClientLink = Link<ServerMessage>;

/// A connection to the host of a session, with the session as the host
/// described it when the daemon connected.
pub(crate) struct HostLink {
    pub(crate) info: SessionInfo,
    /// Which build of its program the host said it is; empty when it said
    /// none.
    pub(crate) build: String,
    link: Link<HostRequest>,
}

impl HostLink {
    pub(crate) fn id(&self) -> u64 {
        self.link.id
    }

    pub(crate) fn send(&self, request: HostRequest) -> bool {
        self.link.send(request)
    }

    pub(crate) fn close(&self) {
        self.link.close();
    }

    /// See [`Link::finish`].
    pub(crate) fn finish(self) -> Written {
        self.link.finish()
    }
}

/// What the daemon tells each client of itself when a connection opens.
pub(crate) struct Identity {
    /// Which build of its program the daemon is; empty when it could not
    /// look at it.
    pub(crate) build: String,
    /// The builds whose place it took, the last one first.
    pub(crate) replaced: Vec<String>,
}

/// Hands each client to a thread of its own, so that one that connects and
/// says nothing does not keep the others out.
pub(crate) fn accept_clients(
    listener: &UnixListener,
    events: &SyncSender<Event>,
    closing: &AtomicBool,
    identity: &Arc<Identity>,
) {
    let mut next_id = 1;
    for stream in listener.incoming() {
        if closing.load(Ordering::Acquire) {
            return;
        }
        let Ok(stream) = stream else {
            continue;
        };
        let id = next_id;
        next_id += 1;
        let events = events.clone();
        let identity = Arc::clone(identity);
        // Without a thread the connection is dropped, which the client sees.
        let _ = thread::Builder::new()
            .name("gypaete-client".to_owned())
            .spawn(move || serve_client(stream, id, &events, &identity));
    }
}

fn serve_client(mut stream: UnixStream, id: u64, events: &SyncSender<Event>, identity: &Identity) {
    let told = Told {
        software: &SOFTWARE,
        build: &identity.build,
        replaced: &identity.replaced,
    };
    if handshake::accept(&mut stream, Protocol::Client, told).is_err() {
        return;
    }
    let Some(link) = start_writer(&stream, id, CLIENT_OUTBOX, "gypaete-client-writer") else {
        return;
    };
    if events.send(Event::ClientConnected(link)).is_err() {
        return;
    }

    let mut requests = Receiver::<_, ClientMessage>::new(BufReader::new(stream));
    // Told by the link that carries a connection from another computer, in
    // its first message, and by nothing else (ADR 0050).
    let mut elsewhere = None;
    let mut first = true;
    while let Ok(mut message) = requests.receive() {
        if std::mem::take(&mut first)
            && let ClientRequest::ComesFrom { computer } = &message.request
        {
            log::info!("client {id} comes from the computer {computer:?}");
            elsewhere = Some(computer.clone());
            continue;
        }
        if let Some(computer) = &elsewhere {
            from_elsewhere(&mut message.request);
            if matches!(message.request, ClientRequest::ListMains { follow: true })
                && events.send(Event::FollowedBy(computer.clone())).is_err()
            {
                return;
            }
        }
        let event = Event::ClientRequest {
            client: id,
            message,
        };
        if events.send(event).is_err() {
            return;
        }
    }
    if let Some(computer) = elsewhere {
        log::info!("client {id} of the computer {computer:?} is gone");
    }
    let _ = events.send(Event::ClientGone { client: id });
}

/// What a client of another computer asks is done with what this computer
/// has: the environment of its programs and where its agents are looked
/// for are those of the daemon (ADR 0050). The ones of the other computer,
/// if it sent them, name programs and directories that are not here.
fn from_elsewhere(request: &mut ClientRequest) {
    match request {
        ClientRequest::CreateSession(create) => create.env.clear(),
        ClientRequest::StartSession { start, .. } | ClientRequest::JoinMain { start, .. } => {
            start.env.clear();
        }
        ClientRequest::ListAgents { path } => path.clear(),
        _ => {}
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum HostConnectError {
    #[error("failed to connect to the session host")]
    Connect(#[source] io::Error),
    #[error("the session host did not answer as expected")]
    Protocol(#[from] ProtocolError),
    #[error("the session host did not describe its session")]
    NoInfo,
}

impl HostConnectError {
    /// Nothing listens on the socket: the host that created it is gone.
    pub(crate) fn is_stale(&self) -> bool {
        matches!(
            self,
            Self::Connect(error)
                if matches!(error.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound)
        )
    }
}

/// What a host sends, not read yet.
pub(crate) struct HostReader {
    messages: Receiver<BufReader<UnixStream>, HostMessage>,
    link: u64,
    session: SessionId,
}

impl HostReader {
    /// Starts relaying what the host sends as events. To be called once the
    /// owner of the state has the link: it drops what a host says about a
    /// session it does not know, and a program that ends at once would have
    /// its exit lost that way.
    pub(crate) fn start(self, events: &SyncSender<Event>) {
        let Self {
            mut messages,
            link,
            session,
        } = self;
        let gone = Event::HostGone {
            link,
            session: session.clone(),
        };
        let for_reader = events.clone();
        let reader = thread::Builder::new()
            .name("gypaete-host-reader".to_owned())
            .spawn(move || {
                let events = for_reader;
                while let Ok(message) = messages.receive() {
                    let event = Event::HostMessage {
                        link,
                        session: session.clone(),
                        message,
                    };
                    if events.send(event).is_err() {
                        return;
                    }
                }
                let _ = events.send(Event::HostGone { link, session });
            });
        if reader.is_err() {
            // Nobody will ever hear this host: as good as gone.
            let _ = events.send(gone);
        }
    }
}

/// Connects to the host listening on `socket`. What the host sends after
/// introducing its session waits for [`HostReader::start`].
pub(crate) fn connect_host(
    socket: &Path,
    id: u64,
) -> Result<(HostLink, HostReader), HostConnectError> {
    let mut stream = UnixStream::connect(socket).map_err(HostConnectError::Connect)?;
    let connect = HostConnectError::Connect;
    stream
        .set_read_timeout(Some(HOST_HANDSHAKE))
        .map_err(connect)?;
    let host = handshake::connect(&mut stream, Protocol::Host, &SOFTWARE)?;

    // A host introduces its session before anything else.
    let mut messages =
        Receiver::<_, HostMessage>::new(BufReader::new(stream.try_clone().map_err(connect)?));
    let HostMessage::Info(info) = messages.receive()? else {
        return Err(HostConnectError::NoInfo);
    };
    stream.set_read_timeout(None).map_err(connect)?;

    let link = start_writer(&stream, id, HOST_OUTBOX, "gypaete-host-writer")
        .ok_or_else(|| HostConnectError::Connect(io::Error::other("failed to start a thread")))?;

    let reader = HostReader {
        messages,
        link: id,
        session: info.id.clone(),
    };
    let host = HostLink {
        info: *info,
        build: host.build,
        link,
    };
    Ok((host, reader))
}

/// Starts the thread that writes to `stream` and returns the queue it drains.
fn start_writer<M: WireMessage + Send + 'static>(
    stream: &UnixStream,
    id: u64,
    capacity: usize,
    name: &str,
) -> Option<Link<M>> {
    let (for_writer, for_link) = (stream.try_clone().ok()?, stream.try_clone().ok()?);
    let (outbox, messages) = mpsc::sync_channel(capacity);
    let (writing, written) = mpsc::channel::<()>();
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            write_loop(&for_writer, &messages);
            // Whoever waits for what was queued is told by this.
            drop(writing);
        })
        .ok()?;
    Some(Link {
        id,
        outbox,
        stream: for_link,
        written,
    })
}

/// Writes queued messages until the queue is dropped or the peer stops
/// reading.
fn write_loop<M: WireMessage>(stream: &UnixStream, messages: &Queue<M>) {
    let mut sender = Sender::new(stream);
    while let Ok(message) = messages.recv() {
        if sender.send(&message).is_err() {
            break;
        }
    }
    // Wakes the reading thread, which reports that the peer is gone.
    let _ = stream.shutdown(Shutdown::Both);
}
