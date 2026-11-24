use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use etherparse::{NetSlice, SlicedPacket, TransportSlice};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError, UdpSession};
use uu_tun::{build_ip_stack, run_packet_io, IpStack, MemoryPacketDevice, PacketDevice};

use super::super::run_udp_dispatcher;
use super::udp_packet;

const FLOW_COUNT: usize = 16;

struct SentDatagram {
    source_port: u16,
    target: Endpoint,
    payload: Vec<u8>,
    replies: mpsc::Sender<(Vec<u8>, Endpoint)>,
}

struct ReorderingBackend {
    opened: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
    sent: mpsc::UnboundedSender<SentDatagram>,
}

struct ReorderingSession {
    closed: Arc<AtomicUsize>,
    sent: mpsc::UnboundedSender<SentDatagram>,
    replies: mpsc::Sender<(Vec<u8>, Endpoint)>,
    incoming: Mutex<mpsc::Receiver<(Vec<u8>, Endpoint)>>,
}

impl Drop for ReorderingSession {
    fn drop(&mut self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl Backend for ReorderingBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported(
            "unused in UDP concurrency test".to_owned(),
        ))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let (replies, incoming) = mpsc::channel(1);
        Ok(Box::new(ReorderingSession {
            closed: self.closed.clone(),
            sent: self.sent.clone(),
            replies,
            incoming: Mutex::new(incoming),
        }))
    }
}

#[async_trait]
impl UdpSession for ReorderingSession {
    async fn send_to(
        &self,
        payload: &[u8],
        source_port: u16,
        target: &Endpoint,
    ) -> Result<(), ProxyError> {
        self.sent
            .send(SentDatagram {
                source_port,
                target: target.clone(),
                payload: payload.to_vec(),
                replies: self.replies.clone(),
            })
            .map_err(|error| ProxyError::Unsupported(error.to_string()))
    }

    async fn recv_from(&self, buffer: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        let (payload, source) = self
            .incoming
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| ProxyError::Unsupported("UDP flow closed".to_owned()))?;
        if payload.len() > buffer.len() {
            return Err(ProxyError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "response exceeds the UDP packet buffer",
            )));
        }
        buffer[..payload.len()].copy_from_slice(&payload);
        Ok((payload.len(), source))
    }
}

struct Harness {
    peer: MemoryPacketDevice,
    cancellation: CancellationToken,
    dispatcher: JoinHandle<io::Result<()>>,
    packet_loop: JoinHandle<io::Result<()>>,
    runner: JoinHandle<io::Result<()>>,
}

fn start_dispatcher(backend: Arc<dyn Backend>) -> Harness {
    let (device, peer) = MemoryPacketDevice::pair(FLOW_COUNT * 2).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let cancellation = CancellationToken::new();

    Harness {
        peer,
        cancellation: cancellation.clone(),
        dispatcher: tokio::spawn(run_udp_dispatcher(
            udp,
            backend,
            FLOW_COUNT,
            Duration::from_secs(10),
            cancellation,
        )),
        packet_loop: tokio::spawn(run_packet_io(device, packets)),
        runner: tokio::spawn(runner),
    }
}

impl Harness {
    async fn stop(self) {
        self.cancellation.cancel();
        timeout(Duration::from_secs(2), self.dispatcher)
            .await
            .expect("dispatcher should stop after cancellation")
            .expect("dispatcher task should not panic")
            .expect("dispatcher should stop successfully");
        self.packet_loop.abort();
        self.runner.abort();
        let _ = self.packet_loop.await;
        let _ = self.runner.await;
    }
}

#[tokio::test]
async fn concurrent_flows_keep_responses_isolated_and_respect_flow_limit() {
    let (sent, mut sent_rx) = mpsc::unbounded_channel();
    let opened = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicUsize::new(0));
    let backend: Arc<dyn Backend> = Arc::new(ReorderingBackend {
        opened: opened.clone(),
        closed: closed.clone(),
        sent,
    });
    let harness = start_dispatcher(backend);
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let first_port = 41000;

    for index in 0..FLOW_COUNT {
        let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), first_port + index as u16));
        let payload = format!("query-{index:02}");
        harness
            .peer
            .send_packet(&udp_packet(client, server, payload.as_bytes()))
            .await
            .unwrap();
    }

    let mut datagrams = Vec::with_capacity(FLOW_COUNT);
    for _ in 0..FLOW_COUNT {
        datagrams.push(
            timeout(Duration::from_secs(2), sent_rx.recv())
                .await
                .expect("every admitted UDP flow should reach its backend")
                .expect("backend channel should stay open"),
        );
    }

    let observed_ports: HashSet<_> = datagrams.iter().map(|packet| packet.source_port).collect();
    assert_eq!(observed_ports.len(), FLOW_COUNT);
    assert_eq!(opened.load(Ordering::SeqCst), FLOW_COUNT);
    for packet in &datagrams {
        assert_eq!(packet.target.host, server.ip().to_string());
        assert_eq!(packet.target.port, server.port());
        let index = usize::from(packet.source_port - first_port);
        assert_eq!(packet.payload, format!("query-{index:02}").into_bytes());
    }

    let overflow = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), first_port + FLOW_COUNT as u16));
    let existing = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), first_port));
    harness
        .peer
        .send_packet(&udp_packet(overflow, server, b"overflow"))
        .await
        .unwrap();
    harness
        .peer
        .send_packet(&udp_packet(existing, server, b"sentinel"))
        .await
        .unwrap();
    let sentinel = timeout(Duration::from_secs(2), sent_rx.recv())
        .await
        .expect("existing flow should still forward after rejecting overflow")
        .expect("backend channel should stay open");
    assert_eq!(sentinel.source_port, existing.port());
    assert_eq!(sentinel.payload, b"sentinel");
    assert_eq!(opened.load(Ordering::SeqCst), FLOW_COUNT);

    // Hold all replies until every flow is live, then release them in reverse
    // order to exercise cross-flow response reordering through the shared writer.
    for packet in datagrams.iter().rev() {
        let index = usize::from(packet.source_port - first_port);
        let reply = format!("reply-{index:02}").into_bytes();
        packet
            .replies
            .send((reply, packet.target.clone()))
            .await
            .unwrap();
    }
    sentinel
        .replies
        .send((b"reply-sentinel".to_vec(), sentinel.target.clone()))
        .await
        .unwrap();

    let mut responses = HashMap::<u16, Vec<(u16, Vec<u8>)>>::new();
    for _ in 0..FLOW_COUNT + 1 {
        let mut packet = [0u8; 1500];
        let size = timeout(
            Duration::from_secs(2),
            harness.peer.recv_packet(&mut packet),
        )
        .await
        .expect("all independent UDP replies should be emitted")
        .unwrap();
        let parsed = SlicedPacket::from_ip(&packet[..size]).unwrap();
        let NetSlice::Ipv4(ip) = parsed.net.unwrap() else {
            panic!("expected IPv4 reply");
        };
        assert_eq!(ip.header().source_addr(), Ipv4Addr::new(198, 51, 100, 53));
        assert_eq!(ip.header().destination_addr(), Ipv4Addr::new(192, 0, 2, 2));
        let TransportSlice::Udp(udp) = parsed.transport.unwrap() else {
            panic!("expected UDP reply");
        };
        assert_eq!(udp.source_port(), server.port());
        responses
            .entry(udp.destination_port())
            .or_default()
            .push((udp.source_port(), udp.payload().to_vec()));
    }
    for index in 0..FLOW_COUNT {
        let port = first_port + index as u16;
        let payloads = responses.get(&port).unwrap();
        assert!(payloads
            .iter()
            .any(|(_, payload)| { payload == format!("reply-{index:02}").as_bytes() }));
    }
    let existing_payloads: HashSet<_> = responses
        .get(&existing.port())
        .unwrap()
        .iter()
        .map(|(_, payload)| payload.as_slice())
        .collect();
    assert_eq!(existing_payloads.len(), 2);
    assert!(existing_payloads.contains(b"reply-00".as_slice()));
    assert!(existing_payloads.contains(b"reply-sentinel".as_slice()));
    assert!(!responses.contains_key(&overflow.port()));

    harness.stop().await;
    timeout(Duration::from_secs(2), async {
        while closed.load(Ordering::SeqCst) != FLOW_COUNT {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("cancellation should close all per-flow backend sessions");
}
