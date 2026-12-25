//! Reporting what an agent does, from one of its hooks, and what it says of
//! the limits of its account, from its status line.

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::{
    AgentEvent, ClientMessage, ClientRequest, Receiver, Sender, ServerMessage, ServerReply,
    SessionId, Usage,
};

use crate::ClientError;

/// Tells the daemon on `socket` what the agent of `session` reports about
/// itself. Returns once the daemon has taken it in, so that two reports made
/// one after the other are taken in that order.
///
/// This is for a hook: a program that an agent runs and waits for, again and
/// again. It makes one exchange on a connection of its own, without a
/// thread, never starts a daemon, and waits no longer than `patience` for
/// each thing it expects from the daemon.
pub fn report(
    socket: &Path,
    software: &str,
    session: &SessionId,
    event: AgentEvent,
    patience: Duration,
) -> Result<(), ClientError> {
    let request = ClientRequest::AgentEvent {
        session: session.clone(),
        event,
    };
    exchange(socket, software, request, patience)
}

/// Tells the daemon on `socket` what the agent of `session` said of the
/// limits of its account, in the same way as [`report`]. A daemon that does
/// not know of limits refuses it.
pub fn report_usage(
    socket: &Path,
    software: &str,
    session: &SessionId,
    usage: Usage,
    patience: Duration,
) -> Result<(), ClientError> {
    let request = ClientRequest::ReportUsage {
        session: session.clone(),
        usage,
    };
    exchange(socket, software, request, patience)
}

/// Makes one request on a connection of its own, and waits for its answer.
fn exchange(
    socket: &Path,
    software: &str,
    request: ClientRequest,
    patience: Duration,
) -> Result<(), ClientError> {
    let connect = |source| ClientError::Connect {
        path: socket.to_owned(),
        source,
    };
    let mut stream = UnixStream::connect(socket).map_err(connect)?;
    stream.set_read_timeout(Some(patience)).map_err(connect)?;
    stream.set_write_timeout(Some(patience)).map_err(connect)?;
    handshake::connect(&mut stream, Protocol::Client, software)?;

    const REQUEST: u64 = 1;
    let reading = stream.try_clone().map_err(connect)?;
    Sender::new(stream).send(&ClientMessage {
        id: REQUEST,
        request,
    })?;
    let mut messages = Receiver::<_, ServerMessage>::new(BufReader::new(reading));
    loop {
        // Nothing but the reply is expected on this connection; whatever a
        // newer daemon might say before it is passed over.
        if let ServerMessage::Reply { to: REQUEST, reply } = messages.receive()? {
            return match reply {
                ServerReply::Ok => Ok(()),
                ServerReply::Error(error) => Err(ClientError::Refused(error)),
                _ => Err(ClientError::UnexpectedReply),
            };
        }
    }
}
