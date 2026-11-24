use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use etherparse::{NetSlice, PacketBuilder, SlicedPacket, TransportSlice};
use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query};
use hickory_resolver::proto::rr::{Name, RecordType};
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError, UdpSession};
use uu_tun::{build_ip_stack, run_packet_io, IpStack, MemoryPacketDevice, PacketDevice};

use super::run_udp_dispatcher;

#[path = "udp_tests/backend_open.rs"]
mod backend_open;
#[path = "udp_tests/concurrency.rs"]
mod concurrency;
#[path = "udp_tests/limits.rs"]
mod limits;
#[path = "udp_tests/support.rs"]
mod support;

struct EchoBackend {
    observed: mpsc::UnboundedSender<(u16, Endpoint)>,
}

struct EchoSession {
    observed: mpsc::UnboundedSender<(u16, Endpoint)>,
    responses: mpsc::Sender<(Vec<u8>, Endpoint)>,
    incoming: Mutex<mpsc::Receiver<(Vec<u8>, Endpoint)>>,
}

struct BlockingDnsEchoBackend {
    observed: mpsc::UnboundedSender<(u16, Endpoint)>,
    dns_started: mpsc::UnboundedSender<()>,
    release_dns: Arc<Notify>,
}

#[async_trait]
impl Backend for EchoBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported("unused in UDP test".to_owned()))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        let (responses, incoming) = mpsc::channel(8);
        Ok(Box::new(EchoSession {
            observed: self.observed.clone(),
            responses,
            incoming: Mutex::new(incoming),
        }))
    }
}

#[async_trait]
impl Backend for BlockingDnsEchoBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported("unused in UDP test".to_owned()))
    }

    async fn resolve_dns_query(&self, _query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        let _ = self.dns_started.send(());
        self.release_dns.notified().await;
        Ok(None)
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        let (responses, incoming) = mpsc::channel(8);
        Ok(Box::new(EchoSession {
            observed: self.observed.clone(),
            responses,
            incoming: Mutex::new(incoming),
        }))
    }
}

#[async_trait]
impl UdpSession for EchoSession {
    async fn send_to(
        &self,
        payload: &[u8],
        source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        self.observed
            .send((source_port, target.clone()))
            .map_err(|error| ProxyError::Unsupported(error.to_string()))?;
        self.responses
            .send((payload.to_vec(), target.clone()))
            .await
            .map_err(|error| ProxyError::Unsupported(error.to_string()))
    }

    async fn recv_from(&self, buffer: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let (payload, source) = self
            .incoming
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| ProxyError::Unsupported("echo session closed".to_owned()))?;
        if payload.len() > buffer.len() {
            return Err(ProxyError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "echo payload exceeds buffer",
            )));
        }
        buffer[..payload.len()].copy_from_slice(&payload);
        Ok((payload.len(), source))
    }
}

#[tokio::test]
async fn dispatcher_echoes_udp_through_a_per_flow_backend_session() {
    let (device, peer) = MemoryPacketDevice::pair(4).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let runner_task = tokio::spawn(runner);
    let packet_task = tokio::spawn(run_packet_io(device, packets));
    let (observed_tx, mut observed_rx) = mpsc::unbounded_channel();
    let backend: Arc<dyn Backend> = Arc::new(EchoBackend {
        observed: observed_tx,
    });
    let cancellation = CancellationToken::new();
    let udp_task = tokio::spawn(run_udp_dispatcher(
        udp,
        backend,
        16,
        Duration::from_secs(10),
        cancellation.clone(),
    ));

    let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let mut query = Message::new(17, MessageType::Query, OpCode::Query);
    query.add_query(Query::query(
        Name::from_ascii("ordinary.example").unwrap(),
        RecordType::A,
    ));
    let query = query.to_vec().unwrap();
    let request = udp_packet(client, server, &query);
    peer.send_packet(&request).await.unwrap();

    let (source_port, target) = timeout(Duration::from_secs(1), observed_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source_port, client.port());
    assert_eq!(target.host, server.ip().to_string());
    assert_eq!(target.port, server.port());

    let mut response = [0u8; 1500];
    let response_len = timeout(Duration::from_secs(1), peer.recv_packet(&mut response))
        .await
        .unwrap()
        .unwrap();
    let parsed = SlicedPacket::from_ip(&response[..response_len]).unwrap();
    let (source_ip, destination_ip) = match parsed.net.unwrap() {
        NetSlice::Ipv4(ip) => (
            std::net::IpAddr::V4(ip.header().source_addr()),
            std::net::IpAddr::V4(ip.header().destination_addr()),
        ),
        NetSlice::Ipv6(ip) => (
            std::net::IpAddr::V6(ip.header().source_addr()),
            std::net::IpAddr::V6(ip.header().destination_addr()),
        ),
    };
    assert_eq!(source_ip, server.ip());
    assert_eq!(destination_ip, client.ip());
    match parsed.transport.unwrap() {
        TransportSlice::Udp(udp) => {
            assert_eq!(udp.source_port(), server.port());
            assert_eq!(udp.destination_port(), client.port());
            assert_eq!(udp.payload(), query);
        }
        other => panic!("expected UDP response, got {other:?}"),
    }

    cancellation.cancel();
    udp_task.await.unwrap().unwrap();
    packet_task.abort();
    runner_task.abort();
}

#[tokio::test]
async fn slow_selective_dns_does_not_block_unrelated_udp_flows() {
    let (device, peer) = MemoryPacketDevice::pair(8).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let runner_task = tokio::spawn(runner);
    let packet_task = tokio::spawn(run_packet_io(device, packets));
    let (observed_tx, mut observed_rx) = mpsc::unbounded_channel();
    let (dns_started_tx, mut dns_started_rx) = mpsc::unbounded_channel();
    let release_dns = Arc::new(Notify::new());
    let backend: Arc<dyn Backend> = Arc::new(BlockingDnsEchoBackend {
        observed: observed_tx,
        dns_started: dns_started_tx,
        release_dns: release_dns.clone(),
    });
    let cancellation = CancellationToken::new();
    let udp_task = tokio::spawn(run_udp_dispatcher(
        udp,
        backend,
        16,
        Duration::from_secs(10),
        cancellation.clone(),
    ));

    let dns_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let dns_server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let mut query = Message::new(17, MessageType::Query, OpCode::Query);
    query.add_query(Query::query(
        Name::from_ascii("ordinary.example").unwrap(),
        RecordType::A,
    ));
    peer.send_packet(&udp_packet(
        dns_client,
        dns_server,
        &query.to_vec().unwrap(),
    ))
    .await
    .unwrap();
    timeout(Duration::from_secs(1), dns_started_rx.recv())
        .await
        .unwrap()
        .unwrap();

    let regular_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 3), 41001));
    let regular_server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 54), 12345));
    peer.send_packet(&udp_packet(regular_client, regular_server, b"ordinary UDP"))
        .await
        .unwrap();
    let (source_port, target) = timeout(Duration::from_secs(1), observed_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source_port, regular_client.port());
    assert_eq!(target.port, regular_server.port());

    release_dns.notify_one();
    let (source_port, target) = timeout(Duration::from_secs(1), observed_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source_port, dns_client.port());
    assert_eq!(target.port, dns_server.port());

    cancellation.cancel();
    udp_task.await.unwrap().unwrap();
    packet_task.abort();
    runner_task.abort();
}

#[tokio::test]
async fn dispatcher_keeps_udp_flows_with_same_remote_separate() {
    let (device, peer) = MemoryPacketDevice::pair(8).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let runner_task = tokio::spawn(runner);
    let packet_task = tokio::spawn(run_packet_io(device, packets));
    let (observed_tx, mut observed_rx) = mpsc::unbounded_channel();
    let backend: Arc<dyn Backend> = Arc::new(EchoBackend {
        observed: observed_tx,
    });
    let cancellation = CancellationToken::new();
    let udp_task = tokio::spawn(run_udp_dispatcher(
        udp,
        backend,
        16,
        Duration::from_secs(10),
        cancellation.clone(),
    ));

    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let clients = [
        SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000)),
        SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41001)),
    ];
    peer.send_packet(&udp_packet(clients[0], server, b"first"))
        .await
        .unwrap();
    peer.send_packet(&udp_packet(clients[1], server, b"second"))
        .await
        .unwrap();

    let mut observed_ports = Vec::new();
    for _ in 0..2 {
        let (source_port, target) = timeout(Duration::from_secs(1), observed_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(target.host, server.ip().to_string());
        observed_ports.push(source_port);
    }
    observed_ports.sort_unstable();
    assert_eq!(observed_ports, vec![41000, 41001]);

    let mut responses = std::collections::HashMap::new();
    for _ in 0..2 {
        let mut packet = [0u8; 1500];
        let size = timeout(Duration::from_secs(1), peer.recv_packet(&mut packet))
            .await
            .unwrap()
            .unwrap();
        let parsed = SlicedPacket::from_ip(&packet[..size]).unwrap();
        let TransportSlice::Udp(udp) = parsed.transport.unwrap() else {
            panic!("expected UDP response");
        };
        responses.insert(udp.destination_port(), udp.payload().to_vec());
    }
    assert_eq!(
        responses.get(&41000).map(Vec::as_slice),
        Some(b"first".as_slice())
    );
    assert_eq!(
        responses.get(&41001).map(Vec::as_slice),
        Some(b"second".as_slice())
    );

    cancellation.cancel();
    udp_task.await.unwrap().unwrap();
    packet_task.abort();
    runner_task.abort();
}

fn udp_packet(source: SocketAddr, destination: SocketAddr, payload: &[u8]) -> Vec<u8> {
    let source_ip = source.ip().to_string().parse::<Ipv4Addr>().unwrap();
    let destination_ip = destination.ip().to_string().parse::<Ipv4Addr>().unwrap();
    let mut packet = Vec::new();
    PacketBuilder::ipv4(source_ip.octets(), destination_ip.octets(), 20)
        .udp(source.port(), destination.port())
        .write(&mut packet, payload)
        .unwrap();
    packet
}
