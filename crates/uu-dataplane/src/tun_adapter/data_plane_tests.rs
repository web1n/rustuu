use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use etherparse::{NetSlice, PacketBuilder, SlicedPacket, TransportSlice};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError, UdpSession};
use uu_tun::{MemoryPacketDevice, PacketDevice};

use super::super::tcp_test_support::{recv_tcp_segment, tcp_packet, TcpPacketSpec};
use super::{run_tun_data_plane, TunDataPlaneConfig};

struct EchoBackend;

struct EchoSession {
    sender: mpsc::Sender<(Vec<u8>, Endpoint)>,
    receiver: Mutex<mpsc::Receiver<(Vec<u8>, Endpoint)>>,
}

#[async_trait]
impl Backend for EchoBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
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

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        let (sender, receiver) = mpsc::channel(4);
        Ok(Box::new(EchoSession {
            sender,
            receiver: Mutex::new(receiver),
        }))
    }
}

#[async_trait]
impl UdpSession for EchoSession {
    async fn send_to(
        &self,
        payload: &[u8],
        _source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        self.sender
            .send((payload.to_vec(), target.clone()))
            .await
            .map_err(|error| ProxyError::Unsupported(error.to_string()))
    }

    async fn recv_from(&self, buffer: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let (payload, endpoint) = self
            .receiver
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| ProxyError::Unsupported("echo session closed".to_owned()))?;
        if payload.len() > buffer.len() {
            return Err(ProxyError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "echo response exceeds buffer",
            )));
        }
        buffer[..payload.len()].copy_from_slice(&payload);
        Ok((payload.len(), endpoint))
    }
}

#[tokio::test]
async fn data_plane_routes_udp_and_stops_as_one_unit() {
    let (device, peer) = MemoryPacketDevice::pair(4).unwrap();
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(EchoBackend),
        TunDataPlaneConfig::default(),
        cancellation.clone(),
    ));

    let client_ip = Ipv4Addr::new(192, 0, 2, 2);
    let server_ip = Ipv4Addr::new(198, 51, 100, 53);
    let client = SocketAddr::from((client_ip, 41000));
    let server = SocketAddr::from((server_ip, 53));
    let request = udp_packet(client, server, b"query");
    peer.send_packet(&request).await.unwrap();

    let mut response = [0u8; 1500];
    let response_len = timeout(Duration::from_secs(2), peer.recv_packet(&mut response))
        .await
        .unwrap()
        .unwrap();
    let parsed = SlicedPacket::from_ip(&response[..response_len]).unwrap();
    match parsed.net.unwrap() {
        NetSlice::Ipv4(ip) => {
            assert_eq!(ip.header().source_addr(), server_ip);
            assert_eq!(ip.header().destination_addr(), client_ip);
        }
        other => panic!("expected IPv4 packet, got {other:?}"),
    }
    match parsed.transport.unwrap() {
        TransportSlice::Udp(udp) => {
            assert_eq!(udp.source_port(), server.port());
            assert_eq!(udp.destination_port(), client.port());
            assert_eq!(udp.payload(), b"query");
        }
        other => panic!("expected UDP response, got {other:?}"),
    }

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn data_plane_runs_tcp_and_multiple_udp_flows_together() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(EchoBackend),
        TunDataPlaneConfig::default(),
        cancellation.clone(),
    ));

    let tcp_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 30), 41030));
    let tcp_server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 80), 443));
    let client_isn = 4000;
    peer.send_packet(&tcp_packet(
        tcp_client,
        tcp_server,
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
    let syn_ack = timeout(Duration::from_secs(2), recv_tcp_segment(&peer))
        .await
        .unwrap()
        .unwrap();
    assert!(syn_ack.syn && syn_ack.ack);
    let client_sequence = client_isn + 1;
    let server_sequence = syn_ack.sequence + 1;

    let udp_server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 5353));
    let udp_clients = [
        SocketAddr::from((Ipv4Addr::new(192, 0, 2, 31), 41031)),
        SocketAddr::from((Ipv4Addr::new(192, 0, 2, 32), 41032)),
    ];
    peer.send_packet(&udp_packet(udp_clients[0], udp_server, b"udp-one"))
        .await
        .unwrap();
    peer.send_packet(&udp_packet(udp_clients[1], udp_server, b"udp-two"))
        .await
        .unwrap();
    peer.send_packet(&tcp_packet(
        tcp_client,
        tcp_server,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: true,
            payload: b"tcp-data",
        },
    ))
    .await
    .unwrap();

    let mut tcp_reply_received = false;
    let mut udp_replies = HashMap::new();
    timeout(Duration::from_secs(3), async {
        while !tcp_reply_received || udp_replies.len() < 2 {
            let mut packet = [0u8; 1500];
            let size = peer.recv_packet(&mut packet).await.unwrap();
            let parsed = SlicedPacket::from_ip(&packet[..size]).unwrap();
            let (source_ip, destination_ip) = match parsed.net.unwrap() {
                NetSlice::Ipv4(ip) => (
                    IpAddr::V4(ip.header().source_addr()),
                    IpAddr::V4(ip.header().destination_addr()),
                ),
                other => panic!("expected IPv4 packet, got {other:?}"),
            };
            match parsed.transport.unwrap() {
                TransportSlice::Tcp(tcp) if !tcp.payload().is_empty() => {
                    assert_eq!(source_ip, tcp_server.ip());
                    assert_eq!(destination_ip, tcp_client.ip());
                    assert_eq!(tcp.source_port(), tcp_server.port());
                    assert_eq!(tcp.destination_port(), tcp_client.port());
                    assert_eq!(tcp.payload(), b"tcp-data");
                    tcp_reply_received = true;
                }
                TransportSlice::Udp(udp) => {
                    assert_eq!(source_ip, udp_server.ip());
                    assert_eq!(udp.source_port(), udp_server.port());
                    let client = udp_clients
                        .iter()
                        .find(|client| client.port() == udp.destination_port())
                        .expect("reply should target one of the UDP flows");
                    assert_eq!(destination_ip, client.ip());
                    let expected_payload = if client.port() == 41031 {
                        b"udp-one".as_slice()
                    } else {
                        b"udp-two".as_slice()
                    };
                    assert_eq!(udp.payload(), expected_payload);
                    udp_replies.insert(udp.destination_port(), udp.payload().to_vec());
                }
                _ => {}
            }
        }
    })
    .await
    .expect("TCP and both UDP replies should return through the shared packet device");

    assert_eq!(
        udp_replies.get(&41031).map(Vec::as_slice),
        Some(b"udp-one".as_slice())
    );
    assert_eq!(
        udp_replies.get(&41032).map(Vec::as_slice),
        Some(b"udp-two".as_slice())
    );

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn data_plane_rejects_unbounded_flow_configuration() {
    let (device, _peer) = MemoryPacketDevice::pair(1).unwrap();
    let error = run_tun_data_plane(
        device,
        Arc::new(EchoBackend),
        TunDataPlaneConfig {
            max_udp_flows: usize::MAX,
            ..TunDataPlaneConfig::default()
        },
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

fn udp_packet(source: SocketAddr, destination: SocketAddr, payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::new();
    PacketBuilder::ipv4(
        source
            .ip()
            .to_string()
            .parse::<Ipv4Addr>()
            .unwrap()
            .octets(),
        destination
            .ip()
            .to_string()
            .parse::<Ipv4Addr>()
            .unwrap()
            .octets(),
        20,
    )
    .udp(source.port(), destination.port())
    .write(&mut packet, payload)
    .unwrap();
    packet
}
