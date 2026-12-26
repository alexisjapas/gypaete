//! Messages on a byte stream: four bytes of length, little endian, then the
//! message.

use std::fmt;
use std::io::{self, ErrorKind, Read, Write};
use std::marker::PhantomData;

use prost::Message;

/// Longest message accepted. Nothing legitimate comes close: a full frame of
/// a very large terminal is a few megabytes. The limit keeps a corrupted or
/// hostile length from turning into an allocation.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    /// The other side closed the connection between two messages.
    #[error("the connection was closed")]
    Closed,
    #[error("the connection failed")]
    Io(#[from] io::Error),
    #[error("a message of {0} bytes exceeds the limit of {MAX_MESSAGE_BYTES}")]
    TooLarge(usize),
    /// The bytes are not a message of this protocol, or the message does not
    /// make sense.
    #[error("malformed message: {0}")]
    Malformed(String),
    /// The other side refused the connection and said why.
    #[error("{0}")]
    Refused(String),
}

impl ProtocolError {
    pub(crate) fn malformed(what: impl Into<String>) -> Self {
        Self::Malformed(what.into())
    }
}

/// A message of one of the protocols. Implemented by the four message types
/// of this crate and by nothing else.
pub trait WireMessage: Sized {
    #[doc(hidden)]
    type Proto: Message + Default;

    #[doc(hidden)]
    fn to_proto(&self) -> Self::Proto;

    #[doc(hidden)]
    fn from_proto(proto: Self::Proto) -> Result<Self, ProtocolError>;
}

/// The sending half of a connection, for messages of type `M`.
pub struct Sender<W, M> {
    writer: W,
    buffer: Vec<u8>,
    message: PhantomData<fn(M)>,
}

impl<W, M> fmt::Debug for Sender<W, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender").finish_non_exhaustive()
    }
}

impl<W: Write, M: WireMessage> Sender<W, M> {
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            buffer: Vec::new(),
            message: PhantomData,
        }
    }

    /// Sends one message, and flushes: a message that waits in a buffer is
    /// latency for whoever is typing.
    pub fn send(&mut self, message: &M) -> Result<(), ProtocolError> {
        write_proto(&mut self.writer, &mut self.buffer, &message.to_proto())
    }
}

/// The receiving half of a connection, for messages of type `M`.
pub struct Receiver<R, M> {
    reader: R,
    buffer: Vec<u8>,
    message: PhantomData<fn() -> M>,
}

impl<R, M> fmt::Debug for Receiver<R, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Receiver").finish_non_exhaustive()
    }
}

impl<R: Read, M: WireMessage> Receiver<R, M> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            buffer: Vec::new(),
            message: PhantomData,
        }
    }

    /// Waits for the next message. [`ProtocolError::Closed`] means the other
    /// side hung up cleanly.
    pub fn receive(&mut self) -> Result<M, ProtocolError> {
        let proto = read_proto(&mut self.reader, &mut self.buffer)?;
        M::from_proto(proto)
    }
}

/// Writes `message` with its length in front, in a single write so that two
/// threads sharing a socket could never interleave halves of messages.
pub(crate) fn write_proto<W: Write>(
    writer: &mut W,
    buffer: &mut Vec<u8>,
    message: &impl Message,
) -> Result<(), ProtocolError> {
    let length = message.encoded_len();
    if length > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::TooLarge(length));
    }
    buffer.clear();
    buffer.reserve(4 + length);
    buffer.extend_from_slice(&(length as u32).to_le_bytes());
    message
        .encode(buffer)
        .map_err(|error| ProtocolError::malformed(error.to_string()))?;
    writer.write_all(buffer)?;
    writer.flush()?;
    Ok(())
}

pub(crate) fn read_proto<R: Read, P: Message + Default>(
    reader: &mut R,
    buffer: &mut Vec<u8>,
) -> Result<P, ProtocolError> {
    let mut length = [0; 4];
    read_length(reader, &mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::TooLarge(length));
    }
    buffer.clear();
    buffer.resize(length, 0);
    reader.read_exact(buffer)?;
    P::decode(buffer.as_slice()).map_err(|error| ProtocolError::malformed(error.to_string()))
}

/// Reads the four bytes of a length. The end of the stream before the first
/// of them is a clean close; anywhere else it is a truncated message.
fn read_length<R: Read>(reader: &mut R, length: &mut [u8; 4]) -> Result<(), ProtocolError> {
    let mut filled = 0;
    while filled < length.len() {
        match reader.read(&mut length[filled..]) {
            Ok(0) if filled == 0 => return Err(ProtocolError::Closed),
            Ok(0) => return Err(io::Error::from(ErrorKind::UnexpectedEof).into()),
            Ok(read) => filled += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::wire;

    fn hello() -> wire::Hello {
        wire::Hello {
            protocol: wire::Protocol::Client as i32,
            min_version: 1,
            max_version: 3,
            software: "test 1.0".to_owned(),
            waits_for_daemon: false,
        }
    }

    #[test]
    fn messages_follow_each_other_on_a_stream() {
        let mut stream = Vec::new();
        let mut buffer = Vec::new();
        write_proto(&mut stream, &mut buffer, &hello()).expect("write");
        write_proto(&mut stream, &mut buffer, &wire::Hello::default()).expect("write");

        let mut reader = Cursor::new(stream);
        let first: wire::Hello = read_proto(&mut reader, &mut buffer).expect("first");
        let second: wire::Hello = read_proto(&mut reader, &mut buffer).expect("second");
        assert_eq!(first, hello());
        assert_eq!(second, wire::Hello::default());
        assert!(matches!(
            read_proto::<_, wire::Hello>(&mut reader, &mut buffer),
            Err(ProtocolError::Closed)
        ));
    }

    /// `Hello` is the one message that can never change: an old program and
    /// a new one must at least be able to tell each other apart.
    #[test]
    fn the_bytes_of_hello_are_fixed() {
        let mut stream = Vec::new();
        write_proto(&mut stream, &mut Vec::new(), &hello()).expect("write");
        assert_eq!(
            stream,
            [
                16, 0, 0, 0, // length
                0x08, 1, // field 1: client protocol
                0x10, 1, // field 2: lowest version
                0x18, 3, // field 3: highest version
                0x22, 8, b't', b'e', b's', b't', b' ', b'1', b'.', b'0', // field 4
            ]
        );
    }

    #[test]
    fn a_truncated_message_is_an_error_not_a_clean_close() {
        let mut stream = Vec::new();
        write_proto(&mut stream, &mut Vec::new(), &hello()).expect("write");
        for cut in 1..stream.len() {
            let mut reader = Cursor::new(&stream[..cut]);
            let result = read_proto::<_, wire::Hello>(&mut reader, &mut Vec::new());
            assert!(
                matches!(result, Err(ProtocolError::Io(_))),
                "cut at {cut}: {result:?}"
            );
        }
    }

    #[test]
    fn a_length_over_the_limit_is_refused_before_allocating() {
        let mut reader = Cursor::new(u32::MAX.to_le_bytes().to_vec());
        let result = read_proto::<_, wire::Hello>(&mut reader, &mut Vec::new());
        assert!(matches!(result, Err(ProtocolError::TooLarge(_))));
    }

    #[test]
    fn bytes_that_are_not_a_message_are_malformed() {
        let mut stream = 3u32.to_le_bytes().to_vec();
        stream.extend_from_slice(&[0xff, 0xff, 0xff]);
        let result = read_proto::<_, wire::Hello>(&mut Cursor::new(stream), &mut Vec::new());
        assert!(matches!(result, Err(ProtocolError::Malformed(_))));
    }
}
