use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use uu_crypto::xor;

const XOR_WRITE_CHUNK: usize = 16 * 1024;

pub struct XorStream {
    stream: TcpStream,
    key: u8,
    pending_header: Option<Vec<u8>>,
    pending_write: Option<PendingWrite>,
    write_scratch: Vec<u8>,
    first_read_logged: bool,
    first_write_logged: bool,
}

struct PendingWrite {
    bytes: Vec<u8>,
    offset: usize,
    payload_len: usize,
}

impl XorStream {
    pub(crate) fn new(stream: TcpStream, key: u8) -> Self {
        Self::with_pending_header_option(stream, key, None)
    }

    pub(crate) fn with_pending_header(stream: TcpStream, key: u8, header: Vec<u8>) -> Self {
        Self::with_pending_header_option(stream, key, Some(header))
    }

    fn with_pending_header_option(
        stream: TcpStream,
        key: u8,
        pending_header: Option<Vec<u8>>,
    ) -> Self {
        Self {
            stream,
            key,
            pending_header,
            pending_write: None,
            write_scratch: Vec::new(),
            first_read_logged: false,
            first_write_logged: false,
        }
    }
}

impl AsyncRead for XorStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buffer.filled().len();
        let result = Pin::new(&mut this.stream).poll_read(cx, buffer);
        if let Poll::Ready(Ok(())) = &result {
            let payload = &mut buffer.filled_mut()[before..];
            if !this.first_read_logged && !payload.is_empty() {
                let wire_prefix =
                    tracing::enabled!(tracing::Level::DEBUG).then(|| payload_prefix(payload));
                let wire_protocol_guess = classify_payload(payload);
                if this.key != 0 {
                    xor::apply(payload, this.key);
                }
                this.first_read_logged = true;
                tracing::debug!(
                    direction = "remote_to_local",
                    payload_len = payload.len(),
                    prefix = %payload_prefix(payload),
                    protocol_guess = classify_payload(payload),
                    wire_prefix = %wire_prefix.as_deref().unwrap_or_default(),
                    wire_protocol_guess,
                    payload_xor_applied = true,
                    xor_key_present = this.key != 0,
                    "Received first post-handshake payload"
                );
            } else {
                if this.key != 0 {
                    xor::apply(payload, this.key);
                }
            }
        }
        result
    }
}

impl AsyncWrite for XorStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if !this.first_write_logged {
            this.first_write_logged = true;
            tracing::debug!(
                direction = "local_to_remote",
                payload_len = data.len(),
                prefix = %payload_prefix(data),
                protocol_guess = classify_payload(data),
                xor_key_present = this.key != 0,
                "Sending first post-handshake payload"
            );
        }
        if this.pending_write.is_none() {
            if let Some(header) = this.pending_header.take() {
                let mut bytes = header;
                let header_len = bytes.len();
                bytes.reserve(data.len());
                bytes.extend_from_slice(data);
                if this.key != 0 {
                    xor::apply(&mut bytes[header_len..], this.key);
                }
                this.pending_write = Some(PendingWrite {
                    bytes,
                    offset: 0,
                    payload_len: data.len(),
                });
            }
        }
        if let Some(write) = this.pending_write.as_mut() {
            while write.offset < write.bytes.len() {
                match Pin::new(&mut this.stream).poll_write(cx, &write.bytes[write.offset..]) {
                    Poll::Ready(Ok(0)) => {
                        return Poll::Ready(Err(std::io::Error::new(
                            std::io::ErrorKind::WriteZero,
                            "update-SNI header and first payload write returned zero",
                        )));
                    }
                    Poll::Ready(Ok(written)) => write.offset += written,
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Pending => return Poll::Pending,
                }
            }
            let payload_len = write.payload_len;
            this.pending_write = None;
            tracing::debug!("Update-SNI header and first payload sent in one write operation");
            return Poll::Ready(Ok(payload_len));
        }
        if this.key == 0 {
            return Pin::new(&mut this.stream).poll_write(cx, data);
        }

        let write_len = data.len().min(XOR_WRITE_CHUNK);
        this.write_scratch.clear();
        this.write_scratch.extend_from_slice(&data[..write_len]);
        xor::apply(&mut this.write_scratch, this.key);
        let scratch = &this.write_scratch;
        Pin::new(&mut this.stream).poll_write(cx, scratch)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}

fn payload_prefix(payload: &[u8]) -> String {
    use std::fmt::Write;

    let mut output = String::with_capacity(payload.len().min(8) * 3);
    for (index, byte) in payload.iter().take(8).enumerate() {
        if index > 0 {
            output.push(' ');
        }
        write!(&mut output, "{byte:02x}").expect("writing to a String cannot fail");
    }
    output
}

fn classify_payload(payload: &[u8]) -> &'static str {
    match payload {
        [0x16, 0x03, ..] => "tls_handshake",
        [0x15, 0x03, ..] => "tls_alert",
        [b'H', b'T', b'T', b'P', ..] => "http_plaintext",
        [0x17, 0x03, ..] => "tls_application_data",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_payload, payload_prefix};

    #[test]
    fn classifies_tls_and_plaintext_prefixes() {
        assert_eq!(classify_payload(&[0x16, 0x03, 0x01]), "tls_handshake");
        assert_eq!(classify_payload(&[0x15, 0x03, 0x03]), "tls_alert");
        assert_eq!(classify_payload(b"HTTP/1.1"), "http_plaintext");
        assert_eq!(classify_payload(&[0xff]), "unknown");
    }

    #[test]
    fn limits_payload_prefix_to_eight_bytes() {
        assert_eq!(
            payload_prefix(&[0, 1, 2, 3, 4, 5, 6, 7, 8]),
            "00 01 02 03 04 05 06 07"
        );
    }
}
