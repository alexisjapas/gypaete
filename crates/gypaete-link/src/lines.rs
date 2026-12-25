//! Messages of the link as lines of JSON: between the link and the
//! commands that ask it to pair (on a socket of the runtime directory), and
//! between two links that pair (on a stream of their connection). Both ends
//! are this program, and what they say is a few words: lines are enough,
//! and can be read.

use std::io::{self, BufRead};

use serde_json::Value;
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _,
};

/// The longest line that is read. Nothing the link says comes near.
const LONGEST: u64 = 16 * 1024;

fn too_long() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "a line that is too long")
}

fn parse(line: &[u8]) -> io::Result<Value> {
    let value: Value = serde_json::from_slice(line)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, "not an object"))
    }
}

/// The next message; `None` when the other end has finished.
pub(crate) async fn read<R: AsyncBufRead + Unpin>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut line = Vec::new();
    let read = (&mut *reader)
        .take(LONGEST)
        .read_until(b'\n', &mut line)
        .await?;
    if read == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(if read as u64 == LONGEST {
            too_long()
        } else {
            io::Error::new(io::ErrorKind::UnexpectedEof, "a line that does not end")
        });
    }
    parse(&line).map(Some)
}

pub(crate) async fn write<W: AsyncWrite + Unpin>(
    writer: &mut W,
    message: &Value,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

/// The next message, for a command that waits for it.
pub(crate) fn read_blocking(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut line = Vec::new();
    let read = io::Read::take(&mut *reader, LONGEST).read_until(b'\n', &mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(too_long());
    }
    parse(&line).map(Some)
}

pub(crate) fn write_blocking(writer: &mut impl io::Write, message: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// The text of `field`, if it is one.
pub(crate) fn text<'a>(message: &'a Value, field: &str) -> Option<&'a str> {
    message.get(field).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn lines_are_read_as_they_were_written() {
        let mut written = Vec::new();
        write(&mut written, &json!({"ask": "pair"}))
            .await
            .expect("write");
        write(&mut written, &json!({"answer": true}))
            .await
            .expect("write");
        let mut reader = &written[..];
        assert_eq!(
            read(&mut reader).await.expect("read"),
            Some(json!({"ask": "pair"}))
        );
        assert_eq!(
            read(&mut reader).await.expect("read"),
            Some(json!({"answer": true}))
        );
        assert_eq!(read(&mut reader).await.expect("read"), None);

        let mut reader = &written[..];
        assert_eq!(
            read_blocking(&mut reader).expect("read"),
            Some(json!({"ask": "pair"}))
        );
    }

    #[tokio::test]
    async fn what_is_not_a_message_is_refused() {
        for bad in [&b"[1, 2]\n"[..], b"not json\n", b"{\"cut\": "] {
            let mut reader = bad;
            assert!(read(&mut reader).await.is_err(), "{bad:?}");
        }
        let long = vec![b' '; LONGEST as usize + 10];
        let mut reader = &long[..];
        let error = read(&mut reader).await.expect_err("too long");
        assert_eq!(error.to_string(), "a line that is too long");
    }
}
