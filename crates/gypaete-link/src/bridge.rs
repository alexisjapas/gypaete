//! The bytes of the client protocol, carried between the socket of a
//! daemon and a stream of another computer (ADR 0050).
//!
//! They are compressed on the way, when both computers know how
//! ([`crate::squeeze`]), and nothing else is done to them, but for two
//! things the link says itself:
//! which paired computer a connection comes from, to the daemon of this
//! computer, after the `Hello` of the client and before anything else; and
//! why a connection cannot be carried, to a client of this computer, in
//! the place of the answer of a daemon.

use std::io;
use std::path::PathBuf;

use gypaete_client::{start_daemon, wait_for_starting_daemon};
use gypaete_proto::handshake::{refusal, waits_for_daemon};
use gypaete_proto::local::RuntimeDir;
use gypaete_proto::{ClientMessage, ClientRequest, Sender};
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use crate::SOFTWARE;
use crate::link::is_squeezed;
use crate::squeeze::{AT_ONCE, Reader, Writer};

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

/// The name of the socket of the daemon in the runtime directory.
pub(crate) const DAEMON_SOCKET: &str = "daemon.sock";

/// The daemon of this computer, which a stream of another one is joined
/// to: started when none runs, as a client starts one, unless the client
/// waits for one.
#[derive(Clone, Debug)]
pub(crate) struct Daemon {
    pub(crate) directory: RuntimeDir,
    /// The `gypaete` program of this computer.
    pub(crate) program: PathBuf,
    /// Told each time the socket of a daemon appears in the directory.
    pub(crate) appeared: tokio::sync::watch::Sender<()>,
}

impl Daemon {
    /// The daemon that runs; `None` when none does.
    pub(crate) async fn running(&self) -> Result<Option<UnixStream>, String> {
        match UnixStream::connect(self.directory.daemon_socket()).await {
            Ok(stream) => Ok(Some(stream)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(format!("the daemon cannot be reached: {error}")),
        }
    }

    /// The daemon that runs, or the next one that does.
    async fn once_it_runs(&self) -> Result<UnixStream, String> {
        let mut appeared = self.appeared.subscribe();
        loop {
            // One that starts has its socket before it listens there, and
            // holds a lock until it does.
            let directory = self.directory.clone();
            let started =
                tokio::task::spawn_blocking(move || wait_for_starting_daemon(&directory)).await;
            if let Ok(Err(error)) = started {
                log::warn!("cannot wait for a daemon that starts: {error}");
            }
            if let Some(stream) = self.running().await? {
                return Ok(stream);
            }
            log::info!("a client waits for a daemon to run");
            if appeared.changed().await.is_err() {
                return Err("no daemon runs".to_owned());
            }
        }
    }

    pub(crate) async fn connect(&self) -> Result<UnixStream, String> {
        let socket = self.directory.daemon_socket();
        if let Some(stream) = self.running().await? {
            return Ok(stream);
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
/// one. `computer` is the name this computer gave it, and `squeezed` whether
/// both compress what they send.
pub(crate) async fn carry_in(
    computer: String,
    send: SendStream,
    recv: RecvStream,
    squeezed: bool,
    daemon: Daemon,
) {
    let (mut send, mut recv) = (Writer::new(send, squeezed), Reader::new(recv, squeezed));
    let Ok(hello) = hello(&mut recv).await else {
        return;
    };
    let joined = if waits_for_daemon(&hello) {
        tokio::select! {
            joined = daemon.once_it_runs() => joined,
            // The client is gone, or its computer.
            _ = send.inner().stopped() => return,
        }
    } else {
        daemon.connect().await
    };
    let local = match joined {
        Ok(local) => local,
        Err(why) => {
            log::warn!("a client of {computer} was refused: {why}");
            let _ = send.write(&refusal(&SOFTWARE, &why)).await;
            let _ = send.inner().finish();
            // The words are sent before the stream is let go of.
            let _ = send.inner().stopped().await;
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
    send: Writer<SendStream>,
    recv: Reader<RecvStream>,
    first: Vec<u8>,
}

/// Why no answer came on a new stream.
pub(crate) enum NotOpened {
    /// The connection was closed under it.
    Closed(ConnectionError),
    /// The stream ended, in these words, and the connection did not.
    HungUp(String),
    /// The client of this computer did not wait for it.
    Left,
}

/// Opens a stream of `connection` for a client of this computer that said
/// `hello`, and waits for the other end to answer. Until it does, a
/// connection that is closed under the stream is told as such: it is how a
/// computer that forgot this one, or refuses it, says so.
///
/// A client that waits for a daemon there can leave long before, or say more
/// on `local`: that is added to `hello`, for a stream opened again to have it
/// all.
pub(crate) async fn open(
    hello: &mut Vec<u8>,
    local: &mut OwnedReadHalf,
    connection: &Connection,
) -> Result<Opened, NotOpened> {
    let why = |otherwise: &str| {
        connection.close_reason().map_or_else(
            || NotOpened::HungUp(otherwise.to_owned()),
            NotOpened::Closed,
        )
    };
    let (send, recv) = connection
        .open_bi()
        .await
        .map_err(|error| why(&error.to_string()))?;
    let squeezed = is_squeezed(connection);
    let (mut send, mut recv) = (Writer::new(send, squeezed), Reader::new(recv, squeezed));
    send.write(hello)
        .await
        .map_err(|_| why("the connection was lost"))?;
    let mut first = vec![0; 4096];
    let mut more = [0; 256];
    let read = loop {
        tokio::select! {
            read = recv.read(&mut first) => break read,
            reason = connection.closed() => return Err(NotOpened::Closed(reason)),
            said = local.read(&mut more) => match said {
                Ok(said) if said > 0 => {
                    hello.extend_from_slice(&more[..said]);
                    send.write(&more[..said])
                        .await
                        .map_err(|_| why("the connection was lost"))?;
                }
                _ => return Err(NotOpened::Left),
            },
        }
    };
    match read {
        Ok(read) if read > 0 => {
            first.truncate(read);
            Ok(Opened { send, recv, first })
        }
        Ok(_) | Err(_) => Err(why("the other computer hung up")),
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
    mut send: Writer<SendStream>,
    mut recv: Reader<RecvStream>,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let up = async {
        let mut bytes = vec![0; AT_ONCE];
        while let Ok(read) = local_read.read(&mut bytes).await
            && read > 0
            && send.write(&bytes[..read]).await.is_ok()
        {}
        let _ = send.inner().finish();
    };
    let down = async {
        let mut bytes = vec![0; AT_ONCE];
        while let Ok(read) = recv.read(&mut bytes).await
            && read > 0
            && local_write.write_all(&bytes[..read]).await.is_ok()
        {}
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
