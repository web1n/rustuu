use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::Endpoint;
use uu_tun::{MemoryPacketDevice, PacketDevice};

use crate::tun_adapter::tcp_test_support::{
    recv_tcp_segment, tcp_packet, EchoBackend, TcpPacketSpec,
};
use crate::tun_adapter::{run_tun_data_plane, TunDataPlaneConfig};

#[tokio::test]
async fn memory_packet_client_completes_tcp_handshake_and_round_trip() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let (opened_tx, mut opened_rx) = mpsc::channel(1);
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(EchoBackend { opened: opened_tx }),
        TunDataPlaneConfig::default(),
        cancellation.clone(),
    ));

    let client_ip = Ipv4Addr::new(192, 0, 2, 22);
    let server_ip = Ipv4Addr::new(198, 51, 100, 22);
    let client = SocketAddr::from((client_ip, 41022));
    let server = SocketAddr::from((server_ip, 443));
    let client_isn = 1000;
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

    let syn_ack = timeout(Duration::from_secs(2), recv_tcp_segment(&peer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(syn_ack.source, IpAddr::V4(server_ip));
    assert_eq!(syn_ack.destination, IpAddr::V4(client_ip));
    assert!(syn_ack.syn && syn_ack.ack);
    assert_eq!(syn_ack.acknowledgment, client_isn + 1);

    let client_sequence = client_isn + 1;
    let server_sequence = syn_ack.sequence + 1;
    for payload in [b"".as_slice(), b"hello".as_slice()] {
        peer.send_packet(&tcp_packet(
            client,
            server,
            TcpPacketSpec {
                sequence: client_sequence,
                acknowledgment: server_sequence,
                syn: false,
                ack: true,
                psh: !payload.is_empty(),
                payload,
            },
        ))
        .await
        .unwrap();
    }

    let mut echoed = Vec::new();
    while echoed.len() < 5 {
        let segment = timeout(Duration::from_secs(2), recv_tcp_segment(&peer))
            .await
            .unwrap()
            .unwrap();
        if segment.source == IpAddr::V4(server_ip)
            && segment.destination == IpAddr::V4(client_ip)
            && segment.source_port == server.port()
            && segment.destination_port == client.port()
        {
            echoed.extend_from_slice(&segment.payload);
        }
    }
    assert_eq!(echoed, b"hello");

    let (target, sni) = timeout(Duration::from_secs(2), opened_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        target,
        Endpoint {
            host: server_ip.to_string(),
            port: server.port(),
        }
    );
    assert_eq!(sni, None);

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn dispatcher_times_out_a_partial_client_hello_and_replays_its_bytes() {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let (opened_tx, mut opened_rx) = mpsc::channel(1);
    let cancellation = CancellationToken::new();
    let task = tokio::spawn(run_tun_data_plane(
        device,
        Arc::new(EchoBackend { opened: opened_tx }),
        TunDataPlaneConfig::default(),
        cancellation.clone(),
    ));

    let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 32), 41032));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 32), 443));
    let client_isn = 2000;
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
    let syn_ack = timeout(Duration::from_secs(2), recv_tcp_segment(&peer))
        .await
        .unwrap()
        .unwrap();
    let client_sequence = client_isn + 1;
    let server_sequence = syn_ack.sequence + 1;

    // A valid TLS record and ClientHello header whose body arrives only in part.
    let partial_hello = [
        0x16, 0x03, 0x03, 0x00, 0x20, // handshake record with 32-byte payload
        0x01, 0x00, 0x00, 0x1c, // ClientHello with a 28-byte body
        0x03, 0x03, // only the legacy version has arrived
    ];
    let probe_started = tokio::time::Instant::now();
    peer.send_packet(&tcp_packet(
        client,
        server,
        TcpPacketSpec {
            sequence: client_sequence,
            acknowledgment: server_sequence,
            syn: false,
            ack: true,
            psh: true,
            payload: &partial_hello,
        },
    ))
    .await
    .unwrap();

    let (target, sni) = timeout(Duration::from_secs(3), opened_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(probe_started.elapsed() >= Duration::from_millis(800));
    assert_eq!(
        target,
        Endpoint {
            host: server.ip().to_string(),
            port: server.port(),
        }
    );
    assert_eq!(sni, None);

    let echoed = timeout(Duration::from_secs(2), async {
        let mut echoed = Vec::new();
        while echoed.len() < partial_hello.len() {
            let segment = recv_tcp_segment(&peer).await.unwrap();
            if segment.source_port == server.port() && segment.destination_port == client.port() {
                echoed.extend_from_slice(&segment.payload);
            }
        }
        echoed
    })
    .await
    .unwrap();
    assert_eq!(echoed, partial_hello);

    cancellation.cancel();
    timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
