use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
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
use crate::tun_adapter::tcp_test_support::{
    recv_tcp_segment, tcp_packet, TcpPacketSpec, TcpSegment,
};
use crate::tun_adapter::TunDataPlaneConfig;

const TCP_FLOW_CAPACITY: usize = 3;

struct TrackingEchoBackend {
    opened: mpsc::UnboundedSender<u16>,
    closed: mpsc::UnboundedSender<()>,
}

#[async_trait]
impl Backend for TrackingEchoBackend {
    async fn open(&self, target: Endpoint) -> Result<BoxStream, ProxyError> {
        self.open_with_sni(target, None).await
    }

    async fn open_with_sni(
        &self,
        target: Endpoint,
        _sni: Option<&str>,
    ) -> Result<BoxStream, ProxyError> {
        self.opened
            .send(target.port)
            .map_err(|error| ProxyError::Unsupported(error.to_string()))?;
        let (client, mut server) = tokio::io::duplex(1024);
        let closed = self.closed.clone();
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
            let _ = closed.send(());
        });
        Ok(Box::new(client))
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Err(ProxyError::Unsupported("UDP unused in TCP test".to_owned()))
    }
}

#[tokio::test]
async fn concurrent_tcp_flows_are_isolated_and_reuse_the_fixed_socket_capacity() {
    let (device, peer) = MemoryPacketDevice::pair(32).unwrap();
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    let (closed_tx, mut closed_rx) = mpsc::unbounded_channel();
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(TrackingEchoBackend {
            opened: opened_tx,
            closed: closed_tx,
        }),
        TunDataPlaneConfig {
            max_tcp_flows: TCP_FLOW_CAPACITY,
            ..TunDataPlaneConfig::default()
        },
        cancellation.clone(),
    ));

    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 60), 443));
    let flows = [
        (
            SocketAddr::from((Ipv4Addr::new(192, 0, 2, 60), 41060)),
            3000,
        ),
        (
            SocketAddr::from((Ipv4Addr::new(192, 0, 2, 61), 41061)),
            4000,
        ),
        (
            SocketAddr::from((Ipv4Addr::new(192, 0, 2, 62), 41062)),
            5000,
        ),
    ];

    // Queue all SYNs before reading replies so the fixed socket pool carries
    // several independent handshakes at the same time.
    for (client, initial_sequence) in flows {
        peer.send_packet(&tcp_packet(
            client,
            server,
            TcpPacketSpec {
                sequence: initial_sequence,
                acknowledgment: 0,
                syn: true,
                ack: false,
                psh: false,
                payload: b"",
            },
        ))
        .await
        .unwrap();
    }

    let mut server_sequences = HashMap::new();
    timeout(Duration::from_secs(2), async {
        while server_sequences.len() < TCP_FLOW_CAPACITY {
            let segment = recv_tcp_segment(&peer).await.unwrap();
            if segment.source != server.ip() || !segment.syn || !segment.ack {
                continue;
            }
            if let Some((client, initial_sequence)) = flows.iter().find(|(client, _)| {
                segment.destination == client.ip()
                    && segment.source_port == server.port()
                    && segment.destination_port == client.port()
            }) {
                assert_eq!(segment.acknowledgment, initial_sequence + 1);
                server_sequences.insert(*client, segment.sequence);
            }
        }
    })
    .await
    .expect("every concurrent flow should receive its own SYN-ACK");

    for (client, initial_sequence) in flows {
        peer.send_packet(&tcp_packet(
            client,
            server,
            TcpPacketSpec {
                sequence: initial_sequence + 1,
                acknowledgment: server_sequences[&client] + 1,
                syn: false,
                ack: true,
                psh: false,
                payload: b"",
            },
        ))
        .await
        .unwrap();
    }
    let overflow_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 63), 41063));
    peer.send_packet(&tcp_packet(
        overflow_client,
        server,
        TcpPacketSpec {
            sequence: 6000,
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
        recv_syn_ack_for(&peer, overflow_client, server),
    )
    .await
    .is_err());

    let payloads = [
        b"first-flow".as_slice(),
        b"second-flow".as_slice(),
        b"third-flow".as_slice(),
    ];
    let flow_payloads: HashMap<_, _> = flows
        .iter()
        .copied()
        .zip(payloads)
        .map(|((client, initial_sequence), payload)| (client, (initial_sequence, payload.len())))
        .collect();
    for ((client, initial_sequence), payload) in flows.into_iter().zip(payloads) {
        peer.send_packet(&tcp_packet(
            client,
            server,
            TcpPacketSpec {
                sequence: initial_sequence + 1,
                acknowledgment: server_sequences[&client] + 1,
                syn: false,
                ack: true,
                psh: true,
                payload,
            },
        ))
        .await
        .unwrap();
    }
    for _ in 0..TCP_FLOW_CAPACITY {
        assert_eq!(
            timeout(Duration::from_secs(2), opened_rx.recv())
                .await
                .unwrap()
                .unwrap(),
            server.port()
        );
    }

    let mut echoed = HashMap::<SocketAddr, Vec<u8>>::new();
    timeout(Duration::from_secs(3), async {
        while echoed.values().map(Vec::len).sum::<usize>() < payloads.iter().map(|p| p.len()).sum()
        {
            let segment = recv_tcp_segment(&peer).await.unwrap();
            if segment.source == server.ip() && segment.destination != server.ip() {
                let client = SocketAddr::new(segment.destination, segment.destination_port);
                if let Some((initial_sequence, payload_len)) = flow_payloads.get(&client) {
                    echoed
                        .entry(client)
                        .or_default()
                        .extend_from_slice(&segment.payload);
                    peer.send_packet(&tcp_packet(
                        client,
                        server,
                        TcpPacketSpec {
                            sequence: *initial_sequence + 1 + *payload_len as u32,
                            acknowledgment: segment.sequence + segment.payload.len() as u32,
                            syn: false,
                            ack: true,
                            psh: false,
                            payload: b"",
                        },
                    ))
                    .await
                    .unwrap();
                }
            }
        }
    })
    .await
    .expect("each backend echo should return while the other TCP flows stay active");
    for ((client, _), payload) in flows.into_iter().zip(payloads) {
        assert_eq!(echoed.remove(&client).unwrap(), payload);
    }

    let (client, initial_sequence) = flows[0];
    let payload = payloads[0];
    let client_next = initial_sequence + 1 + payload.len() as u32;
    let server_next = server_sequences[&client] + 1 + payload.len() as u32;
    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_next,
            acknowledgment: server_next,
            syn: false,
            ack: true,
            psh: false,
            payload: b"",
        },
    ))
    .await
    .unwrap();
    peer.send_packet(&crate::tun_adapter::tcp_test_support::tcp_rst_packet(
        client,
        server,
        client_next,
        server_next,
    ))
    .await
    .unwrap();
    timeout(Duration::from_secs(2), closed_rx.recv())
        .await
        .unwrap()
        .unwrap();

    start_tcp_flow(&peer, overflow_client, server, 6000).await;
    assert_eq!(
        timeout(Duration::from_secs(2), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        server.port()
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
            payload: b"reused",
        },
    ))
    .await
    .unwrap();
    (client_sequence, server_sequence)
}

async fn recv_syn_ack_for(
    peer: &MemoryPacketDevice,
    client: SocketAddr,
    server: SocketAddr,
) -> std::io::Result<TcpSegment> {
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
