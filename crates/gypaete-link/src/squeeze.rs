//! What crosses the network, compressed (ADR 0068): the bytes of the client
//! protocol are mostly cells of screens, which say the same thing over and
//! over.
//!
//! One stream of deflate for each direction of each client, for as long as
//! it is connected: a frame is mostly made of what those before it had. It
//! is flushed after everything that is written, so that nothing waits for
//! what follows it.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, ReadBuf};

/// How much is read at once: most frames whole.
pub(crate) const AT_ONCE: usize = 64 * 1024;

/// The end of a stream that is written to, compressed if the computer at the
/// other end reads it so.
pub(crate) struct Writer<W> {
    inner: W,
    /// Not there when the bytes are carried as they are.
    compress: Option<Compress>,
    squeezed: Vec<u8>,
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    pub(crate) fn new(inner: W, squeezed: bool) -> Self {
        Self {
            inner,
            // The least work: what is there to be gained is repetition,
            // which it finds as well as the others do.
            compress: squeezed.then(|| Compress::new(Compression::fast(), false)),
            squeezed: Vec::new(),
        }
    }

    pub(crate) fn inner(&mut self) -> &mut W {
        &mut self.inner
    }

    /// Writes all of `bytes`, which the other end can read whole from then
    /// on.
    pub(crate) async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let Some(compress) = &mut self.compress else {
            return self.inner.write_all(bytes).await;
        };
        if bytes.is_empty() {
            return Ok(());
        }
        squeeze(compress, bytes, &mut self.squeezed)?;
        self.inner.write_all(&self.squeezed).await
    }
}

/// Compresses `bytes` into `out`, up to the last one.
fn squeeze(compress: &mut Compress, mut bytes: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    out.clear();
    loop {
        out.reserve(bytes.len() / 4 + 256);
        let before = compress.total_in();
        compress.compress_vec(bytes, out, FlushCompress::Sync)?;
        bytes = &bytes[(compress.total_in() - before) as usize..];
        // Room that is left says that nothing is kept back.
        if bytes.is_empty() && out.len() < out.capacity() {
            return Ok(());
        }
    }
}

/// The end of a stream that is read from, compressed if the computer at the
/// other end writes it so.
pub(crate) struct Reader<R> {
    inner: R,
    /// Not there when the bytes are carried as they are.
    squeezed: Option<Squeezed>,
}

struct Squeezed {
    decompress: Decompress,
    /// What was read and not decompressed yet: the part of it from `start`
    /// to `end`.
    read: Box<[u8]>,
    start: usize,
    end: usize,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    pub(crate) fn new(inner: R, squeezed: bool) -> Self {
        Self {
            inner,
            squeezed: squeezed.then(|| Squeezed {
                decompress: Decompress::new(false),
                read: vec![0; AT_ONCE].into_boxed_slice(),
                start: 0,
                end: 0,
            }),
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for Reader<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let Some(squeezed) = &mut this.squeezed else {
            return Pin::new(&mut this.inner).poll_read(cx, out);
        };
        if out.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            // First what is there already: more can come out of what was
            // read than there was room for the last time.
            if squeezed.expand(out)? {
                return Poll::Ready(Ok(()));
            }
            let mut read = ReadBuf::new(&mut squeezed.read);
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read))?;
            let end = read.filled().len();
            if end == 0 {
                return Poll::Ready(Ok(()));
            }
            (squeezed.start, squeezed.end) = (0, end);
        }
    }
}

impl Squeezed {
    /// Decompresses into `out` as much as fits there. Returns whether
    /// anything came: nothing does once all that was read was used.
    fn expand(&mut self, out: &mut ReadBuf<'_>) -> io::Result<bool> {
        loop {
            let (taken, given) = (self.decompress.total_in(), self.decompress.total_out());
            self.decompress
                .decompress(
                    &self.read[self.start..self.end],
                    out.initialize_unfilled(),
                    FlushDecompress::None,
                )
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            let taken = (self.decompress.total_in() - taken) as usize;
            let given = (self.decompress.total_out() - given) as usize;
            self.start += taken;
            out.advance(given);
            if given > 0 {
                return Ok(true);
            }
            if self.start == self.end {
                return Ok(false);
            }
            // Neither: what is left is not of this stream.
            if taken == 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt as _;

    use super::*;

    /// Bytes that do not compress, the same each time.
    fn noise(length: usize) -> Vec<u8> {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .take(length)
        .collect()
    }

    #[tokio::test]
    async fn what_is_written_can_be_read_at_once_and_whole() {
        for squeezed in [true, false] {
            let (near, far) = tokio::io::duplex(1 << 20);
            let mut writer = Writer::new(near, squeezed);
            let mut reader = Reader::new(far, squeezed);
            let messages = [
                b"hello".to_vec(),
                b"x".to_vec(),
                vec![7; 300_000],
                noise(200_000),
                Vec::new(),
                b"the last".to_vec(),
            ];
            for message in messages {
                // The writer stays open: what is read did not wait for its
                // end, nor for the message after it.
                writer.write(&message).await.expect("written");
                let mut read = vec![0; message.len()];
                reader.read_exact(&mut read).await.expect("read");
                assert!(read == message);
            }
            drop(writer);
            assert_eq!(reader.read(&mut [0; 8]).await.expect("the end"), 0);
        }
    }

    #[tokio::test]
    async fn what_is_repeated_costs_little() {
        let mut writer = Writer::new(Vec::new(), true);
        let screen = noise(20_000);
        writer.write(&screen).await.expect("written");
        let first = writer.inner().len();
        writer.write(&screen).await.expect("written");
        assert!(first > 19_000);
        assert!(writer.inner().len() - first < 500);
    }

    #[tokio::test]
    async fn a_reader_with_little_room_loses_nothing() {
        let mut writer = Writer::new(Vec::new(), true);
        let message = [vec![b' '; 10_000], noise(300), vec![b'-'; 10_000]].concat();
        writer.write(&message).await.expect("written");
        let bytes = std::mem::take(writer.inner());
        // One byte of the network at a time, then a few of the message.
        let (mut near, far) = tokio::io::duplex(1);
        let sending = tokio::spawn(async move { near.write_all(&bytes).await });
        let mut reader = Reader::new(far, true);
        let mut read = Vec::new();
        let mut some = [0; 7];
        // To the end: what closes a flush comes after the last byte.
        loop {
            match reader.read(&mut some).await.expect("read") {
                0 => break,
                count => read.extend_from_slice(&some[..count]),
            }
        }
        assert!(read == message);
        sending.await.expect("it ran").expect("all was sent");
    }

    #[tokio::test]
    async fn what_is_not_compressed_is_refused() {
        let nonsense = [0xff; 64];
        let mut reader = Reader::new(&nonsense[..], true);
        assert!(reader.read(&mut [0; 64]).await.is_err());
    }
}
