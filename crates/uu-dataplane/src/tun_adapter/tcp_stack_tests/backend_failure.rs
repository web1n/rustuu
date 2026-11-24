use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError};
use uu_tun::{MemoryPacketDevice, PacketDevice};

use super::super::super::run_tun_data_plane;
use crate::tun_adapter::tcp_test_support::{recv_tcp_segment, tcp_packet, TcpPacketSpec};
use crate::tun_adapter::TunDataPlaneConfig;

struct FailFirstBackend {
    attempts: AtomicUsize,
    opened: mpsc::UnboundedSender<usize>,
}

#[async_trait]
impl Backend for FailFirstBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        _target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        self.opened
            .send(attempt)
            .map_err(|error| ProxyError::Unsupported(error.to_string()))?;
        if attempt == 0 {
            return Err(ProxyError::Unsupported(
                "first TCP upstream is unavailable".to_owned(),
            ));
        }

        let (client, mut server) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            let mut buffer = [0; 1024];
            loop {
                let size = match server.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(size) => size,
                };
                if server.write_all(&buffer[..size]).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(client))
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("UDP unused in TCP test".to_owned()))
    }
}

#[tokio::test]
async fn failed_tcp_upstream_does_not_stop_dispatcher_for_next_flow() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(FailFirstBackend {
            attempts: AtomicUsize::new(0),
            opened: opened_tx,
        }),
        TunDataPlaneConfig::default(),
        cancellation.clone(),
    ));

    let target = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 90), 443));
    let failed_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 90), 41090));
    let (client_sequence, server_sequence) =
        establish_tcp_flow(&peer, failed_client, target, 1000).await;
    peer.send_packet(&tcp_packet(
        failed_client,
        target,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: true,
            payload: b"unavailable",
        },
    ))
    .await
    .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(3), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        0
    );

    let working_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 91), 41091));
    let (client_sequence, server_sequence) =
        establish_tcp_flow(&peer, working_client, target, 2000).await;
    let payload = b"next flow still echoes";
    peer.send_packet(&tcp_packet(
        working_client,
        target,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: true,
            payload,
        },
    ))
    .await
    .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(3), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        1
    );

    let echoed = timeout(Duration::from_secs(3), async {
        let mut echoed = Vec::new();
        while echoed.len() < payload.len() {
            let segment = recv_tcp_segment(&peer).await.unwrap();
            if segment.source == target.ip()
                && segment.destination == working_client.ip()
                && segment.source_port == target.port()
                && segment.destination_port == working_client.port()
            {
                echoed.extend_from_slice(&segment.payload);
            }
        }
        echoed
    })
    .await
    .expect("next TCP flow should receive its backend echo");
    assert_eq!(echoed, payload);

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

async fn establish_tcp_flow(
    peer: &MemoryPacketDevice,
    client: SocketAddr,
    server: SocketAddr,
    client_isn: u32,
) -> (u32, u32) {
    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_isn,
            acknowledgment: 0,
            syn: true,
            ack: false,
            psh: false,
            payload: b"",
        },
    ))
    .await
    .unwrap();
    let syn_ack = timeout(Duration::from_secs(2), async {
        loop {
            let segment = recv_tcp_segment(peer).await.unwrap();
            if segment.source == server.ip()
                && segment.destination == client.ip()
                && segment.source_port == server.port()
                && segment.destination_port == client.port()
                && segment.syn
                && segment.ack
            {
                break segment;
            }
        }
    })
    .await
    .expect("TCP flow should receive SYN-ACK");

    let client_sequence = client_isn + 1;
    let server_sequence = syn_ack.sequence + 1;
    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: false,
            payload: b"",
        },
    ))
    .await
    .unwrap();
    (client_sequence, server_sequence)
}
