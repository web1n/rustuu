use std::io;
use std::net::IpAddr;
use std::sync::Arc;

use futures::SinkExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Endpoint, ProxyError};
use uu_tun::netstack_smoltcp::udp::WriteHalf as UdpWriteHalf;
use uu_tun::{TunFlowKey, TunFlowTarget};

use super::super::dns::TunDnsCache;

const PACKET_BUFFER_SIZE: usize = 65_535;

pub(super) struct UdpFlow {
    pub(super) outbound: mpsc::Sender<UdpOutbound>,
    pub(super) cancellation: CancellationToken,
    pub(super) task: tokio::task::JoinHandle<()>,
}

impl Drop for UdpFlow {
    fn drop(&mut self) {
        self.cancellation.cancel();
        self.task.abort();
    }
}

pub(super) struct UdpOutbound {
    pub(super) payload: Vec<u8>,
    pub(super) target: Endpoint,
}

pub(super) struct UdpReply {
    pub(super) key: TunFlowKey,
    pub(super) payload: Vec<u8>,
    pub(super) cancellation: CancellationToken,
}

pub(super) async fn run_udp_flow(
    key: TunFlowKey,
    session: uu_proxy::BoxUdpSession,
    flow_target: TunFlowTarget,
    dns_cache: Arc<TunDnsCache>,
    mut outbound: mpsc::Receiver<UdpOutbound>,
    replies: mpsc::Sender<UdpReply>,
    cancellation: CancellationToken,
) {
    let session = Arc::new(session);
    let send_session = session.clone();
    let send_cancellation = cancellation.clone();
    let send_loop = async move {
        loop {
            let packet = tokio::select! {
                _ = send_cancellation.cancelled() => return Ok::<(), ProxyError>(()),
                packet = outbound.recv() => match packet {
                    Some(packet) => packet,
                    None => return Ok(()),
                }
            };
            let result = tokio::select! {
                _ = send_cancellation.cancelled() => return Ok(()),
                result = send_session.send_to(&packet.payload, key.source.port(), &packet.target) => result,
            };
            result?;
        }
    };

    let receive_session = session;
    let receive_cancellation = cancellation.clone();
    let receive_loop = async move {
        let mut buffer = vec![0; PACKET_BUFFER_SIZE];
        loop {
            let received = tokio::select! {
                _ = receive_cancellation.cancelled() => return Ok::<(), ProxyError>(()),
                result = receive_session.recv_from(&mut buffer) => result,
            };
            let (size, remote) = received?;
            if size > buffer.len() {
                return Err(ProxyError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "UDP backend returned an invalid payload length",
                )));
            }
            let remote_ip = remote.host.parse::<IpAddr>();
            if remote.port != flow_target.port || remote_ip.is_err() {
                tracing::debug!(%remote.host, remote_port = remote.port, expected_port = flow_target.port, "Ignoring invalid TUN UDP backend response endpoint");
                continue;
            }
            if remote_ip.ok() != Some(flow_target.original_ip) {
                tracing::trace!(%remote.host, expected_ip = %flow_target.original_ip, "Backend UDP response uses a mapped address; restoring the original TUN tuple");
            }
            if size == 0 {
                tracing::debug!(%remote.host, remote_port = remote.port, "Dropping zero-length UDP response unsupported by netstack-smoltcp 0.2.5 writer");
                continue;
            }
            if flow_target.port == 53 {
                dns_cache.observe_response(&buffer[..size], key);
            }

            let reply = UdpReply {
                key,
                payload: buffer[..size].to_vec(),
                cancellation: receive_cancellation.clone(),
            };
            tokio::select! {
                _ = receive_cancellation.cancelled() => return Ok(()),
                result = replies.send(reply) => {
                    if result.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    };

    tokio::select! {
        _ = cancellation.cancelled() => {},
        result = send_loop => if let Err(error) = result {
            tracing::debug!(source = %key.source, destination = %key.destination, error = %error, "TUN UDP backend send failed");
        },
        result = receive_loop => if let Err(error) = result {
            tracing::debug!(source = %key.source, destination = %key.destination, error = %error, "TUN UDP backend receive failed");
        },
    }
    cancellation.cancel();
}

pub(super) async fn run_udp_writer(
    mut writer: UdpWriteHalf,
    mut replies: mpsc::Receiver<UdpReply>,
    cancellation: CancellationToken,
) -> io::Result<()> {
    loop {
        let reply = tokio::select! {
            _ = cancellation.cancelled() => return Ok(()),
            reply = replies.recv() => match reply {
                Some(reply) => reply,
                None => return Ok(()),
            }
        };
        if reply.cancellation.is_cancelled() {
            continue;
        }
        let flow_cancellation = reply.cancellation.clone();
        let result = tokio::select! {
            _ = cancellation.cancelled() => return Ok(()),
            _ = flow_cancellation.cancelled() => continue,
            result = writer.send((reply.payload, reply.key.destination, reply.key.source)) => result,
        };
        result?;
    }
}
