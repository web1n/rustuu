mod bridge;

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll};

use hickory_resolver::net::runtime::{DnsUdpSocket, TokioTime};
use tokio::sync::mpsc::{self, Receiver, Sender};
use uu_proto::udp_over_tcp::UdpOverTcpFrame;

use crate::{RawConfig, UdpTcpBridge};

const DNS_QUEUE_SIZE: usize = 32;
const FIRST_DNS_CHANNEL_ID: u16 = 0x401;
const MAX_DNS_PACKET: usize = 4096;

static NEXT_DNS_CHANNEL_ID: AtomicU16 = AtomicU16::new(FIRST_DNS_CHANNEL_ID);
static NEXT_DNS_BRIDGE_ID: AtomicU32 = AtomicU32::new(1);

type InboundPacket = (Vec<u8>, SocketAddr);

/// Hickory's UDP socket facade backed by the standard UU UDP-over-TCP bridge.
///
/// Hickory still sees a normal DNS UDP socket, while every packet is encoded
/// as a UU UDP-over-TCP frame and sent through the active Acc data channel.
pub(crate) struct TunneledDnsUdpSocket {
    channel_id: u16,
    session_marker: u32,
    outbound: Sender<UdpOverTcpFrame>,
    inbound: Mutex<Receiver<InboundPacket>>,
}

impl TunneledDnsUdpSocket {
    pub(crate) async fn connect(
        config: RawConfig,
        _local_addr: SocketAddr,
        _server_addr: SocketAddr,
    ) -> io::Result<Self> {
        if let Some(reason) = config.udp_support_error() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("UU {reason}"),
            ));
        }
        let session_marker = u32::try_from(config.session_id).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "UU DNS session id does not fit the UDP bridge protocol",
            )
        })?;
        let channel_id = next_channel_id();
        let bridge_id = NEXT_DNS_BRIDGE_ID.fetch_add(1, Ordering::Relaxed);
        let bridge = UdpTcpBridge::connect(
            &config.data_host,
            config.data_port,
            config.session_id,
            bridge_id,
            config.connect_timeout,
        )
        .await
        .map_err(channel_error)?;
        let (reader, writer) = bridge.into_split();
        let (outbound, outbound_rx) = mpsc::channel(DNS_QUEUE_SIZE);
        let (inbound_tx, inbound) = mpsc::channel(DNS_QUEUE_SIZE);
        tokio::spawn(bridge::run(
            reader,
            writer,
            outbound_rx,
            inbound_tx,
            channel_id,
            session_marker,
        ));
        tracing::debug!(
            channel_id,
            bridge_id,
            dns_transport = "udp-over-tcp",
            "Tunneled DNS UDP bridge connected"
        );
        Ok(Self {
            channel_id,
            session_marker,
            outbound,
            inbound: Mutex::new(inbound),
        })
    }
}

impl DnsUdpSocket for TunneledDnsUdpSocket {
    type Time = TokioTime;

    fn poll_recv_from(
        &self,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<(usize, SocketAddr)>> {
        let mut inbound = self
            .inbound
            .lock()
            .map_err(|_| io::Error::other("tunneled DNS inbound queue mutex poisoned"))?;
        match Pin::new(&mut *inbound).poll_recv(cx) {
            Poll::Ready(Some((packet, source))) => {
                if packet.len() > buf.len() {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "tunneled DNS response exceeds receive buffer",
                    )));
                }
                buf[..packet.len()].copy_from_slice(&packet);
                Poll::Ready(Ok((packet.len(), source)))
            }
            Poll::Ready(None) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "tunneled DNS bridge closed",
            ))),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_send_to(
        &self,
        _cx: &mut Context<'_>,
        buf: &[u8],
        target: SocketAddr,
    ) -> Poll<io::Result<usize>> {
        if buf.len() > MAX_DNS_PACKET {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "DNS packet exceeds tunneled UDP limit",
            )));
        }
        let SocketAddr::V4(target) = target else {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "tunneled DNS currently supports IPv4 servers only",
            )));
        };
        let body = match (uu_proto::udp_over_tcp::UdpChannelBody {
            session_marker: self.session_marker,
            target_ipv4: target.ip().octets(),
            target_port: target.port(),
            channel_id: None,
            extension: None,
            payload: buf.to_vec().into(),
        })
        .encode(true)
        {
            Ok(body) => body,
            Err(error) => {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    error.to_string(),
                )))
            }
        };
        let frame = UdpOverTcpFrame::new(self.channel_id, body);
        match self.outbound.try_send(frame) {
            Ok(()) => Poll::Ready(Ok(buf.len())),
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => Poll::Ready(Err(
                io::Error::new(io::ErrorKind::WouldBlock, "tunneled DNS send queue is full"),
            )),
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => Poll::Ready(Err(
                io::Error::new(io::ErrorKind::NotConnected, "tunneled DNS bridge closed"),
            )),
        }
    }
}

fn next_channel_id() -> u16 {
    let id = NEXT_DNS_CHANNEL_ID.fetch_add(1, Ordering::Relaxed);
    if id < FIRST_DNS_CHANNEL_ID {
        FIRST_DNS_CHANNEL_ID
    } else {
        id
    }
}

fn channel_error(error: crate::ChannelError) -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{next_channel_id, FIRST_DNS_CHANNEL_ID};

    #[test]
    fn dns_channel_ids_start_above_reserved_range() {
        assert!(next_channel_id() >= FIRST_DNS_CHANNEL_ID);
    }
}
