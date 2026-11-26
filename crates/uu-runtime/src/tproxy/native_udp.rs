use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use tokio::sync::Mutex;
use uu_channel::{TproxyTcpBridge, TproxyUdpBridge};
use uu_proto::udp_codec::{ReplayWindow, TproxyUdpDatagram, TproxyUdpPacket, UdpFlow};
use uu_proxy::{Endpoint, ProxyError, UdpSession};

use super::{
    connect_authenticated, quality_timestamp_millis, target_ipv4, upstream, TproxySessionConfig,
    TproxyUdpTransport,
};

/// A `uu_proxy::UdpSession` backed by an authenticated native TPROXY UDP
/// bridge. It supports IPv4 targets and deliberately rejects IPv6 until the
/// target address representation is confirmed end-to-end.
pub struct TproxyUdpSession {
    // Keep the authenticated control connection alive for the UDP association.
    _control: Arc<Mutex<TproxyTcpBridge>>,
    udp: Arc<TproxyUdpBridge>,
    bridge_field: u32,
    /// The router selects the 23-byte MC-with-timestamp codec when the auth
    /// response advertises `support_channel_quality_report`. Keep this
    /// negotiated instead of guessing from the endpoint or login request.
    with_timestamp: bool,
    next_sequence: AtomicU32,
    replay: Mutex<ReplayWindow>,
    cid: u32,
}

impl TproxyUdpSession {
    pub async fn connect(config: TproxySessionConfig) -> Result<Self, ProxyError> {
        if config.transport != TproxyUdpTransport::NativeUdp {
            return Err(ProxyError::Unsupported(
                "TproxyUdpSession requires NativeUdp transport".into(),
            ));
        }
        let tcp = connect_authenticated(&config).await?;
        // The router copies the auth response's JSON `session_id` into the
        // bridge's +0x04 field and uses it as native UDP field2. Keep an
        // explicit override for packet-level tests, but follow that default
        // on the real path. Native UDP still does not use command 14.
        let bridge_field = config
            .bridge_field
            .or(tcp.auth().session_id)
            .ok_or_else(|| {
                ProxyError::Unsupported(
                    "native TPROXY UDP requires auth session_id or an explicit field2/bridge field"
                        .into(),
                )
            })?;
        // The router copies auth response `support_channel_quality_report`
        // into bridge+0x95. `init_udp_tproxy_bridge` then selects the GC
        // codec (23-byte `[00,19]`) when it is true, otherwise the ordinary
        // MC codec (21-byte `[00,17]`).
        let with_timestamp = tcp.auth().support_channel_quality_report == Some(true);
        let udp_peer = config.udp_peer.ok_or_else(|| {
            ProxyError::Unsupported("native TPROXY UDP transport has no udp_peer".into())
        })?;
        let udp = TproxyUdpBridge::bind(config.udp_local_bind, udp_peer)
            .await
            .map_err(upstream)?;
        Ok(Self {
            _control: Arc::new(Mutex::new(tcp)),
            udp: Arc::new(udp),
            bridge_field,
            with_timestamp,
            next_sequence: AtomicU32::new(0),
            replay: Mutex::new(ReplayWindow::new()),
            cid: config.cid,
        })
    }
}

#[async_trait]
impl UdpSession for TproxyUdpSession {
    async fn send_to(
        &self,
        payload: &[u8],
        _source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        let target_ip = target_ipv4(target).await?;
        let flow = UdpFlow {
            cid: self.cid,
            peer_addr: target_ip.octets(),
            peer_port: target.port.to_be_bytes(),
            payload: Bytes::copy_from_slice(payload),
        };
        let sequence = self.next_sequence.fetch_add(1, Ordering::Relaxed);
        let timestamp = self.with_timestamp.then(quality_timestamp_millis);
        let packet = TproxyUdpPacket::from_flow(&flow, self.bridge_field, sequence, timestamp);
        self.udp.send(&packet).await.map_err(upstream)
    }

    async fn recv_from(&self, payload: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        loop {
            let datagram = self.udp.recv_datagram_unchecked().await.map_err(upstream)?;
            let TproxyUdpDatagram::Data(packet) = datagram else {
                // Control/unknown packets belong to the bridge control path,
                // never to a SOCKS5 UDP response.
                continue;
            };
            if packet.field2 != self.bridge_field || packet.field6 != self.cid {
                continue;
            }
            if !self.replay.lock().await.accept(packet.sequence) {
                continue;
            }
            if packet.payload.len() > payload.len() {
                return Err(ProxyError::Protocol(
                    format!(
                        "TPROXY UDP response is too large: {} > {}",
                        packet.payload.len(),
                        payload.len()
                    )
                    .into(),
                ));
            }
            payload[..packet.payload.len()].copy_from_slice(&packet.payload);
            return Ok((
                packet.payload.len(),
                Endpoint {
                    host: Ipv4Addr::from(packet.field11).to_string(),
                    port: u16::from_be_bytes(packet.field15),
                },
            ));
        }
    }
}
