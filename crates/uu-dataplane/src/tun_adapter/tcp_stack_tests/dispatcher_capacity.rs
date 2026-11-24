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

use crate::tun_adapter::tcp_test_support as support;
use crate::tun_adapter::{run_tun_data_plane, TunDataPlaneConfig};
use support::{recv_tcp_segment, tcp_packet, tcp_rst_packet, TcpPacketSpec};

struct FirstConnectHangsBackend {
    attempts: AtomicUsize,
    opened: mpsc::UnboundedSender<usize>,
}

struct WaitForEofBackend {
    opened: mpsc::Sender<Endpoint>,
    client_eof: mpsc::Sender<()>,
}

#[async_trait]
impl Backend for WaitForEofBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.opened
            .send(target)
            .await
            .map_err(|error| ProxyError::Unsupported(error.to_string()))?;
        let (client, mut server) = tokio::io::duplex(1024);
        let client_eof = self.client_eof.clone();
        tokio::spawn(async move {
            let mut request = Vec::new();
            if server.read_to_end(&mut request).await.is_ok() {
                let _ = client_eof.send(()).await;
            }
        });
        Ok(Box::new(client))
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("UDP unused in TCP test".to_owned()))
    }
}

#[async_trait]
impl Backend for FirstConnectHangsBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        _target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        let attempt = self.attempts.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.opened.send(attempt);
        if attempt == 1 {
            return std::future::pending().await;
        }

        let (client, mut server) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            let mut buffer = [0u8; 1024];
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
async fn timed_out_backend_connect_releases_tcp_dispatcher_slot() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(FirstConnectHangsBackend {
            attempts: AtomicUsize::new(0),
            opened: opened_tx,
        }),
        TunDataPlaneConfig {
            max_tcp_flows: 1,
            tcp_connect_timeout: Duration::from_millis(100),
            ..TunDataPlaneConfig::default()
        },
        cancellation.clone(),
    ));

    let target = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 42), 443));
    let first_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 42), 41042));
    start_tcp_flow(&peer, first_client, target, 3000).await;
    assert_eq!(
        timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        1
    );

    tokio::time::sleep(Duration::from_millis(150)).await;

    let second_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 43), 41043));
    start_tcp_flow(&peer, second_client, target, 4000).await;
    assert_eq!(
        timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        2
    );

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn tcp_socket_limit_drops_new_syn_until_reset_releases_slot() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let (opened_tx, mut opened_rx) = mpsc::channel(4);
    let (eof_tx, mut eof_rx) = mpsc::channel(1);
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(WaitForEofBackend {
            opened: opened_tx,
            client_eof: eof_tx,
        }),
        TunDataPlaneConfig {
            max_tcp_flows: 1,
            ..TunDataPlaneConfig::default()
        },
        cancellation.clone(),
    ));

    let target = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 43), 443));
    let first_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 43), 41043));
    let (client_next_sequence, server_next_sequence) =
        start_tcp_flow(&peer, first_client, target, 3000).await;
    assert_eq!(
        timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap()
            .port,
        target.port()
    );

    let second_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 44), 41044));
    peer.send_packet(&tcp_packet(
        second_client,
        target,
        TcpPacketSpec {
            sequence: 4000,
            acknowledgment: 0,
            syn: true,
            ack: false,
            psh: false,
            payload: b"",
        },
    ))
    .await
    .unwrap();
    assert!(timeout(
        Duration::from_millis(100),
        recv_syn_ack_for(&peer, second_client, target),
    )
    .await
    .is_err());

    peer.send_packet(&tcp_rst_packet(
        first_client,
        target,
        client_next_sequence,
        server_next_sequence,
    ))
    .await
    .unwrap();
    timeout(Duration::from_secs(1), eof_rx.recv())
        .await
        .unwrap()
        .unwrap();

    start_tcp_flow(&peer, second_client, target, 4000).await;
    assert_eq!(
        timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap()
            .port,
        target.port()
    );

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

async fn start_tcp_flow(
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
    let syn_ack = timeout(
        Duration::from_secs(2),
        recv_syn_ack_for(peer, client, server),
    )
    .await
    .unwrap()
    .unwrap();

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
    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: true,
            payload: b"hello",
        },
    ))
    .await
    .unwrap();
    (client_sequence + b"hello".len() as u32, server_sequence)
}

async fn recv_syn_ack_for(
    peer: &MemoryPacketDevice,
    client: SocketAddr,
    server: SocketAddr,
) -> std::io::Result<support::TcpSegment> {
    loop {
        let segment = recv_tcp_segment(peer).await?;
        if segment.source == server.ip()
            && segment.destination == client.ip()
            && segment.source_port == server.port()
            && segment.destination_port == client.port()
            && segment.syn
            && segment.ack
        {
            return Ok(segment);
        }
    }
}
