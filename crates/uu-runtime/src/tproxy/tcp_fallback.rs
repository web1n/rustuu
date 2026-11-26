//! TPROXY UDP-over-TCP fallback session.

use async_trait::async_trait;
use bytes::Bytes;
use tokio::sync::Mutex;
use uu_proto::udp_codec::TproxyTcpFallbackUdpFrame;
use uu_proxy::{Endpoint, ProxyError, UdpSession};

use crate::tproxy::{connect_authenticated, target_ipv4, TproxySessionConfig, TproxyUdpTransport};

/// A TPROXY UDP session using the authenticated TCP bridge and raw `0x11`
/// fallback frames.
pub(crate) struct TproxyTcpFallbackSession {
    reader: Mutex<uu_channel::TproxyTcpBridgeReader>,
    writer: Mutex<uu_channel::TproxyTcpBridgeWriter>,
    cid: u32,
}

impl TproxyTcpFallbackSession {
    pub(crate) async fn connect(config: TproxySessionConfig) -> Result<Self, ProxyError> {
        if config.transport != TproxyUdpTransport::TcpFallback {
            return Err(ProxyError::Unsupported(
                "TproxyTcpFallbackSession requires TcpFallback transport".into(),
            ));
        }
        let tcp = connect_authenticated(&config).await?;
        let (reader, writer) = tcp.into_split();
        Ok(Self {
            reader: Mutex::new(reader),
            writer: Mutex::new(writer),
            cid: config.cid,
        })
    }
}

#[async_trait]
impl UdpSession for TproxyTcpFallbackSession {
    async fn send_to(
        &self,
        payload: &[u8],
        _source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        let target_ip = target_ipv4(target).await?;
        let cid = u16::try_from(self.cid).map_err(|_| {
            ProxyError::Unsupported("TPROXY TCP fallback CID must fit in 16 bits".into())
        })?;
        let frame = TproxyTcpFallbackUdpFrame {
            cid,
            peer_addr: target_ip.octets(),
            peer_port: target.port.to_be_bytes(),
            payload: Bytes::copy_from_slice(payload),
        }
        .encode()
        .map_err(|error| ProxyError::Protocol(Box::new(error)))?;
        self.writer
            .lock()
            .await
            .send_tproxy_header(&frame)
            .await
            .map_err(crate::tproxy::upstream)
    }

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let frames = self
                .reader
                .lock()
                .await
                .recv_tproxy_headers(&mut buffer)
                .await
                .map_err(crate::tproxy::upstream)?;
            for frame in frames {
                if frame.message_type != 0x11 {
                    continue;
                }
                let wire = frame
                    .encode(None)
                    .map_err(|error| ProxyError::Protocol(Box::new(error)))?;
                let frame = TproxyTcpFallbackUdpFrame::decode(&wire)
                    .map_err(|error| ProxyError::Protocol(Box::new(error)))?;
                if u32::from(frame.cid) != self.cid {
                    continue;
                }
                if frame.payload.len() > payload.len() {
                    return Err(ProxyError::Protocol(
                        format!(
                            "TPROXY TCP UDP response is too large: {} > {}",
                            frame.payload.len(),
                            payload.len()
                        )
                        .into(),
                    ));
                }
                payload[..frame.payload.len()].copy_from_slice(&frame.payload);
                return Ok((
                    frame.payload.len(),
                    Endpoint {
                        host: std::net::Ipv4Addr::from(frame.peer_addr).to_string(),
                        port: u16::from_be_bytes(frame.peer_port),
                    },
                ));
            }
        }
    }
}
