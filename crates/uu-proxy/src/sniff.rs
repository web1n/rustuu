mod tls;

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::time::{timeout, Duration, Instant};

const MAX_TLS_PROBE_BYTES: usize = 64 * 1024;
const TLS_PROBE_TIMEOUT: Duration = Duration::from_secs(1);

/// A stream that replays the bytes consumed while looking for a TLS
/// ClientHello before reading more bytes from the underlying connection.
pub struct PrefixedStream<S> {
    prefix: Vec<u8>,
    offset: usize,
    inner: S,
}

impl<S> PrefixedStream<S> {
    fn new(inner: S, prefix: Vec<u8>) -> Self {
        Self {
            prefix,
            offset: 0,
            inner,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for PrefixedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.offset < self.prefix.len() {
            let count = (self.prefix.len() - self.offset).min(buffer.remaining());
            buffer.put_slice(&self.prefix[self.offset..self.offset + count]);
            self.offset += count;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buffer)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PrefixedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buffer)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

pub async fn inspect_client_stream<S>(
    mut stream: S,
) -> io::Result<(PrefixedStream<S>, Option<String>)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let deadline = Instant::now() + TLS_PROBE_TIMEOUT;
    let mut prefix = Vec::new();
    let mut sni = None;
    let mut buffer = [0u8; 8192];

    loop {
        match tls::probe(&prefix) {
            tls::ProbeResult::Matched { sni: detected_sni } => {
                sni = detected_sni;
                break;
            }
            tls::ProbeResult::NoMatch => break,
            tls::ProbeResult::NeedMore => {}
        }

        if prefix.len() >= MAX_TLS_PROBE_BYTES {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let size = match timeout(remaining, stream.read(&mut buffer)).await {
            Ok(result) => result?,
            Err(_) => break,
        };
        if size == 0 {
            break;
        }
        let remaining_capacity = MAX_TLS_PROBE_BYTES - prefix.len();
        prefix.extend_from_slice(&buffer[..size.min(remaining_capacity)]);
    }

    Ok((PrefixedStream::new(stream, prefix), sni))
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::{sleep, Duration};

    use super::inspect_client_stream;

    fn tls_client_hello(host: &str) -> Vec<u8> {
        fn push_u16(output: &mut Vec<u8>, value: usize) {
            output.extend_from_slice(&(value as u16).to_be_bytes());
        }

        fn push_u24(output: &mut Vec<u8>, value: usize) {
            output.extend_from_slice(&[
                ((value >> 16) & 0xff) as u8,
                ((value >> 8) & 0xff) as u8,
                (value & 0xff) as u8,
            ]);
        }

        let host = host.as_bytes();
        let mut server_name = Vec::new();
        push_u16(&mut server_name, host.len() + 3);
        server_name.push(0);
        push_u16(&mut server_name, host.len());
        server_name.extend_from_slice(host);

        let mut extensions = Vec::new();
        push_u16(&mut extensions, 0); // server_name extension
        push_u16(&mut extensions, server_name.len());
        extensions.extend_from_slice(&server_name);

        let mut hello = vec![0x03, 0x03];
        hello.extend_from_slice(&[0x11; 32]); // random
        hello.push(0); // session id length
        push_u16(&mut hello, 2); // cipher suite list length
        hello.extend_from_slice(&[0x13, 0x01]);
        hello.extend_from_slice(&[1, 0]); // one null compression method
        push_u16(&mut hello, extensions.len());
        hello.extend_from_slice(&extensions);

        let mut handshake = vec![1];
        push_u24(&mut handshake, hello.len());
        handshake.extend_from_slice(&hello);

        let mut record = vec![0x16, 0x03, 0x01];
        push_u16(&mut record, handshake.len());
        record.extend_from_slice(&handshake);
        record
    }

    #[tokio::test]
    async fn tls_sni_is_detected_across_partial_reads_and_all_bytes_are_replayed() {
        let (mut writer, reader) = tokio::io::duplex(4096);
        let hello = tls_client_hello("target.example");
        let expected = hello.clone();
        let writer_task = tokio::spawn(async move {
            for chunk in hello.chunks(7) {
                writer.write_all(chunk).await.unwrap();
                sleep(Duration::from_millis(1)).await;
            }
        });

        let (mut replay, sni) = inspect_client_stream(reader).await.unwrap();
        assert_eq!(sni.as_deref(), Some("target.example"));
        let mut replayed = Vec::new();
        replay.read_to_end(&mut replayed).await.unwrap();
        assert_eq!(replayed, expected);
        writer_task.await.unwrap();
    }

    #[tokio::test]
    async fn non_tls_request_is_replayed_without_inventing_sni() {
        let (mut writer, reader) = tokio::io::duplex(1024);
        let request = b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n".to_vec();
        writer.write_all(&request).await.unwrap();
        writer.shutdown().await.unwrap();

        let (mut replay, sni) = inspect_client_stream(reader).await.unwrap();
        assert_eq!(sni, None);
        let mut replayed = Vec::new();
        replay.read_to_end(&mut replayed).await.unwrap();
        assert_eq!(replayed, request);
    }
}
