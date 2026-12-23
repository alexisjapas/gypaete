//! Reporting what an agent does, from one of its hooks.

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use gypaete_proto::handshake::{self, Protocol};
use gypaete_proto::{
    AgentEvent, ClientMessage, ClientRequest, Receiver, Sender, ServerMessage, ServerReply,
    SessionId,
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
        request: ClientRequest::AgentEvent {
            session: session.clone(),
            event,
        },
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
