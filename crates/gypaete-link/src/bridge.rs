//! The bytes of the client protocol, carried between the socket of a
//! daemon and a stream of another computer (ADR 0050).
//!
//! They are carried as they are, but for two things the link says itself:
//! which paired computer a connection comes from, to the daemon of this
//! computer, after the `Hello` of the client and before anything else; and
//! why a connection cannot be carried, to a client of this computer, in
//! the place of the answer of a daemon.

use std::io;
use std::path::PathBuf;

use gypaete_client::start_daemon;
use gypaete_proto::handshake::refusal;
use gypaete_proto::local::RuntimeDir;
use gypaete_proto::{ClientMessage, ClientRequest, Sender};
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use crate::SOFTWARE;

/// The longest `Hello` that is carried. One is a few dozen bytes.
const LONGEST_HELLO: usize = 4096;

/// The `Hello` of a connection, read as it is: its length, then itself.
pub(crate) async fn hello<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    reader.read_exact(&mut length).await?;
    let length = u32::from_le_bytes(length) as usize;
    if length > LONGEST_HELLO {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "this is not the start of a connection of Gypaete",
        ));
    }
    let mut frame = vec![0; 4 + length];
    frame[..4].copy_from_slice(&(length as u32).to_le_bytes());
    reader.read_exact(&mut frame[4..]).await?;
    Ok(frame)
}

/// What the link tells the daemon of a connection it carries: the
/// computer it comes from, by the name this computer gave it.
fn comes_from(computer: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let message = ClientMessage {
        id: 0,
        request: ClientRequest::ComesFrom {
            computer: computer.to_owned(),
        },
    };
    // Into memory: it fails only for a message larger than a frame.
    if Sender::new(&mut bytes).send(&message).is_err() {
        bytes.clear();
    }
    bytes
}

/// The daemon of this computer, which a stream of another one is joined
/// to: started when none runs, as a client starts one.
#[derive(Clone, Debug)]
pub(crate) struct Daemon {
    pub(crate) directory: RuntimeDir,
    /// The `gypaete` program of this computer.
    pub(crate) program: PathBuf,
}

impl Daemon {
    async fn connect(&self) -> Result<UnixStream, String> {
        let socket = self.directory.daemon_socket();
        match UnixStream::connect(&socket).await {
            Ok(stream) => return Ok(stream),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => return Err(format!("the daemon cannot be reached: {error}")),
        }
        let (program, directory) = (self.program.clone(), self.directory.clone());
        tokio::task::spawn_blocking(move || start_daemon(&program, &directory))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| format!("no daemon runs, and none could be started: {error}"))?;
        UnixStream::connect(&socket)
            .await
            .map_err(|error| format!("the daemon cannot be reached: {error}"))
    }
}

/// Carries a stream that another computer opened to the daemon of this
/// one. `computer` is the name this computer gave it.
pub(crate) async fn carry_in(
    computer: String,
    mut send: SendStream,
    mut recv: RecvStream,
    daemon: Daemon,
) {
    let Ok(hello) = hello(&mut recv).await else {
        return;
    };
    let local = match daemon.connect().await {
        Ok(local) => local,
        Err(why) => {
            log::warn!("a client of {computer} was refused: {why}");
            let _ = send.write_all(&refusal(&SOFTWARE, &why)).await;
            let _ = send.finish();
            // The words are sent before the stream is let go of.
            let _ = send.stopped().await;
            return;
        }
    };
    let (local_read, mut local_write) = local.into_split();
    let mut first = hello;
    first.extend(comes_from(&computer));
    if local_write.write_all(&first).await.is_err() {
        return;
    }
    join(local_read, local_write, send, recv).await;
}

/// A stream of a connection to another computer on which its daemon, or its
/// link, began to answer.
pub(crate) struct Opened {
    send: SendStream,
    recv: RecvStream,
    first: Vec<u8>,
}

/// Why no answer came on a new stream.
pub(crate) enum NotOpened {
    /// The connection was closed under it.
    Closed(ConnectionError),
    /// The stream ended, in these words, and the connection did not.
    HungUp(String),
}

/// Opens a stream of `connection` for a client of this computer that said
/// `hello`, and waits for the other end to answer. Until it does, a
/// connection that is closed under the stream is told as such: it is how a
/// computer that forgot this one, or refuses it, says so.
pub(crate) async fn open(hello: &[u8], connection: &Connection) -> Result<Opened, NotOpened> {
    let why = |otherwise: &str| {
        connection.close_reason().map_or_else(
            || NotOpened::HungUp(otherwise.to_owned()),
            NotOpened::Closed,
        )
    };
    let (mut send, mut recv) = connection
        .open_bi()
        .await
        .map_err(|error| why(&error.to_string()))?;
    send.write_all(hello)
        .await
        .map_err(|_| why("the connection was lost"))?;
    let mut first = vec![0; 4096];
    let read = tokio::select! {
        read = recv.read(&mut first) => read,
        reason = connection.closed() => return Err(NotOpened::Closed(reason)),
    };
    match read {
        Ok(Some(read)) => {
            first.truncate(read);
            Ok(Opened { send, recv, first })
        }
        Ok(None) | Err(_) => Err(why("the other computer hung up")),
    }
}

/// Carries a connection of a client of this computer to the daemon of
/// another one, on a stream that was opened for it.
pub(crate) async fn carry_out(
    (local_read, mut local_write): (OwnedReadHalf, OwnedWriteHalf),
    Opened { send, recv, first }: Opened,
    connection: &Connection,
) {
    if local_write.write_all(&first).await.is_err() {
        return;
    }
    // The stream ends with its connection: a QUIC stream does not notice by
    // itself that the connection was closed under it.
    tokio::select! {
        () = join(local_read, local_write, send, recv) => {}
        _ = connection.closed() => {}
    }
}

/// Refuses a client of this computer that said its `Hello`, in the place of
/// a daemon, and says why.
pub(crate) async fn refuse(mut write: OwnedWriteHalf, why: &str) {
    let _ = write.write_all(&refusal(&SOFTWARE, why)).await;
    let _ = write.shutdown().await;
}

/// Copies both ways until either side ends, then ends the other: a client
/// that is hung up on must see it at once, as it would on the socket of the
/// daemon.
async fn join<R, W>(
    mut local_read: R,
    mut local_write: W,
    mut send: SendStream,
    mut recv: RecvStream,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let up = async {
        let _ = tokio::io::copy(&mut local_read, &mut send).await;
        let _ = send.finish();
    };
    let down = async {
        let _ = tokio::io::copy(&mut recv, &mut local_write).await;
        let _ = local_write.shutdown().await;
    };
    tokio::select! {
        () = up => {}
        () = down => {}
    }
}

#[cfg(test)]
mod tests {
    use gypaete_proto::Receiver;

    use super::*;

    #[tokio::test]
    async fn a_hello_is_read_whole_and_nothing_more() {
        let mut bytes = vec![3, 0, 0, 0, 1, 2, 3, 9, 9];
        let mut reader = &bytes[..];
        assert_eq!(
            hello(&mut reader).await.expect("a hello"),
            vec![3, 0, 0, 0, 1, 2, 3]
        );
        assert_eq!(reader, [9, 9]);

        bytes = (LONGEST_HELLO as u32 + 1).to_le_bytes().to_vec();
        let mut reader = &bytes[..];
        assert!(hello(&mut reader).await.is_err());
    }

    #[test]
    fn the_computer_is_said_as_a_message_of_the_client_protocol() {
        let bytes = comes_from("laptop");
        let mut messages = Receiver::<_, ClientMessage>::new(&bytes[..]);
        let message = messages.receive().expect("a message");
        assert_eq!(message.id, 0);
        assert_eq!(
            message.request,
            ClientRequest::ComesFrom {
                computer: "laptop".to_owned()
            }
        );
    }
}
