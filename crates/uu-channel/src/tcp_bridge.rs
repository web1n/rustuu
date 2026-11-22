use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{
    tcp::{OwnedReadHalf, OwnedWriteHalf},
    TcpStream,
};
use tokio::time::timeout as time_timeout;
use uu_proto::proxy_packet::encode_tcp_bridge_handshake_checked;
use uu_proto::udp_over_tcp::{UdpOverTcpCodec, UdpOverTcpFrame};

use crate::error::ChannelError;

/// A standard (non-netask, non-TPROXY) UU UDP-over-TCP bridge.
///
/// The endpoint is deliberately supplied by the caller. The control-plane
/// `data_host:data_port` mapping is the standard bridge endpoint established
/// by the router/APK static analysis.
pub struct UdpTcpBridge {
    stream: TcpStream,
}

/// The read side of a standard UDP-over-TCP bridge.
pub struct UdpTcpBridgeReader {
    stream: OwnedReadHalf,
    codec: UdpOverTcpCodec,
}

/// The write side of a standard UDP-over-TCP bridge.
pub struct UdpTcpBridgeWriter {
    stream: OwnedWriteHalf,
}

impl UdpTcpBridge {
    pub async fn connect(
        host: &str,
        port: u16,
        session_id: u64,
        bridge_id: u32,
        timeout: Duration,
    ) -> Result<Self, ChannelError> {
        let mut stream = uu_net::connect_tcp(host, port, timeout)
            .await
            .map_err(ChannelError::Connect)?;
        let handshake = encode_tcp_bridge_handshake_checked(session_id, bridge_id)
            .map_err(|error| ChannelError::BridgeHandshake(error.to_string()))?;
        time_timeout(timeout, stream.write_all(&handshake))
            .await
            .map_err(|_| {
                ChannelError::Connect(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "UDP bridge handshake write timed out",
                ))
            })?
            .map_err(ChannelError::Connect)?;
        Ok(Self { stream })
    }

    /// Split the bridge after the command-14 handshake so reads and writes can
    /// progress concurrently. The router keeps one TCP connection open for
    /// both directions.
    pub fn into_split(self) -> (UdpTcpBridgeReader, UdpTcpBridgeWriter) {
        let (reader, writer) = self.stream.into_split();
        (
            UdpTcpBridgeReader {
                stream: reader,
                codec: UdpOverTcpCodec::new(),
            },
            UdpTcpBridgeWriter { stream: writer },
        )
    }
}

impl UdpTcpBridgeReader {
    /// Read one TCP chunk and return all complete frames now available.
    pub async fn recv(&mut self, buffer: &mut [u8]) -> Result<Vec<UdpOverTcpFrame>, ChannelError> {
        let read = self
            .stream
            .read(buffer)
            .await
            .map_err(ChannelError::Connect)?;
        if read == 0 {
            return Err(ChannelError::BridgeClosed);
        }
        self.codec
            .feed(&buffer[..read])
            .map_err(ChannelError::BridgeProtocol)
    }

    pub fn buffered_len(&self) -> usize {
        self.codec.buffered_len()
    }
}

impl UdpTcpBridgeWriter {
    pub async fn send(&mut self, frame: &UdpOverTcpFrame) -> Result<(), ChannelError> {
        let encoded = frame.encode().map_err(ChannelError::BridgeProtocol)?;
        self.stream
            .write_all(&encoded)
            .await
            .map_err(ChannelError::Connect)
    }
}
