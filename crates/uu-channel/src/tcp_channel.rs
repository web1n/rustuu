//! The command-8/9 TCP data channel used by the raw Acc proxy path.
//!
//! The channel has two distinct phases:
//!
//! 1. a length-prefixed `ProxyPacket` command-8 request and command-9 reply;
//! 2. an optional single-byte-XOR protected, unframed application stream.
//!
//! It is deliberately separate from `TproxyTcpBridge`: the latter owns the
//! authenticated `TproxyHeader`/UDP bridge framing, while this channel carries
//! raw TCP application bytes after the command-9 acknowledgement.

use std::net::IpAddr;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::timeout;
use uu_proto::frame::{FrameError, LengthPrefixedCodec, DEFAULT_MAX_FRAME};
use uu_proto::proxy_packet;

use crate::config::RawConfig;
use crate::error::ChannelError;
use crate::raw_open::open_raw_transport;
use crate::stream::XorStream;

/// Connect to a data node and wait for the command-9 acknowledgement.
pub(crate) async fn open_ip(
    config: &RawConfig,
    target_ip: IpAddr,
    target_port: u16,
) -> Result<XorStream, ChannelError> {
    let mut stream =
        open_raw_transport(config, target_ip, target_port, 1, "legacy-command9").await?;

    let result = timeout(config.connect_timeout, read_open_reply(&mut stream))
        .await
        .map_err(|_| ChannelError::TcpTimeout("command 9 read"))??;
    if result != 0 {
        tracing::warn!(result, "Command 9 rejected command 8 request");
        return Err(ChannelError::TcpRejected(result));
    }
    tracing::debug!("Command 8/9 handshake accepted");

    Ok(XorStream::new(stream, config.xor_key))
}

async fn read_open_reply<R>(stream: &mut R) -> Result<i64, ChannelError>
where
    R: AsyncRead + Unpin,
{
    let mut length = [0u8; 4];
    read_open_reply_bytes(stream, &mut length, "length").await?;
    let length = LengthPrefixedCodec::body_length(&length, DEFAULT_MAX_FRAME)
        .map_err(map_open_reply_frame_error)?
        .ok_or_else(|| ChannelError::TcpHandshake("command 9 length is incomplete".into()))?;
    let mut body = vec![0u8; length];
    read_open_reply_bytes(stream, &mut body, "body").await?;
    let reply = proxy_packet::decode_command9_reply(&body).map_err(map_open_reply_packet_error)?;
    tracing::debug!(result = reply.result, "Command 9 reply received");
    Ok(reply.result)
}

fn map_open_reply_packet_error(error: uu_proto::proxy_packet::ProxyPacketError) -> ChannelError {
    match error {
        uu_proto::proxy_packet::ProxyPacketError::UnexpectedCommand { actual, .. } => {
            ChannelError::TcpUnexpectedCommand(actual)
        }
        error => ChannelError::TcpHandshake(error.to_string()),
    }
}

fn map_open_reply_frame_error(error: FrameError) -> ChannelError {
    match error {
        FrameError::LengthOutOfRange(length) => ChannelError::TcpFrameTooLarge(length),
        FrameError::LengthOverflow => {
            ChannelError::TcpHandshake("command 9 length overflow".into())
        }
    }
}

async fn read_open_reply_bytes<R>(
    stream: &mut R,
    buffer: &mut [u8],
    stage: &'static str,
) -> Result<(), ChannelError>
where
    R: AsyncRead + Unpin,
{
    stream
        .read_exact(buffer)
        .await
        .map_err(|error| {
            ChannelError::TcpHandshake(format!("command 9 {stage} is truncated: {error}"))
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests;
