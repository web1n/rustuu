use std::collections::HashSet;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_tun::{build_ip_stack, IpStack, PacketDevice};

use super::super::{run_udp_dispatcher, FLOW_QUEUE_CAPACITY};
use super::support::{queue_probe_backend, start_dispatcher, tracking_backend};
use super::udp_packet;

#[tokio::test]
async fn dispatcher_rejects_zero_flow_capacity() {
    let IpStack { udp, .. } = build_ip_stack(1500).unwrap();
    let (backend, _, _) = tracking_backend();

    let error = run_udp_dispatcher(
        udp,
        backend,
        0,
        Duration::from_secs(1),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[tokio::test]
async fn dispatcher_drops_new_flow_when_configured_capacity_is_full() {
    let (backend, opened, mut sent) = tracking_backend();
    let harness = start_dispatcher(backend, 1, Duration::from_secs(10));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let first_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let overflow_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41001));

    harness
        .peer
        .send_packet(&udp_packet(first_client, server, b"first"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), sent.recv())
            .await
            .unwrap()
            .unwrap(),
        b"first"
    );

    harness
        .peer
        .send_packet(&udp_packet(overflow_client, server, b"overflow"))
        .await
        .unwrap();
    // This packet uses the existing flow. Observing it confirms the dispatcher
    // has already consumed and rejected the preceding new flow.
    harness
        .peer
        .send_packet(&udp_packet(first_client, server, b"sentinel"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), sent.recv())
            .await
            .unwrap()
            .unwrap(),
        b"sentinel"
    );
    assert_eq!(opened.load(Ordering::SeqCst), 1);

    harness.stop().await;
}

#[tokio::test]
async fn dispatcher_reopens_same_tuple_after_idle_expiration() {
    let (backend, opened, mut sent) = tracking_backend();
    let idle_timeout = Duration::from_millis(30);
    let harness = start_dispatcher(backend, 1, idle_timeout);
    let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));

    harness
        .peer
        .send_packet(&udp_packet(client, server, b"before idle"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), sent.recv())
            .await
            .unwrap()
            .unwrap(),
        b"before idle"
    );

    tokio::time::sleep(idle_timeout * 5).await;
    harness
        .peer
        .send_packet(&udp_packet(client, server, b"after idle"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), sent.recv())
            .await
            .unwrap()
            .unwrap(),
        b"after idle"
    );
    assert_eq!(opened.load(Ordering::SeqCst), 2);

    harness.stop().await;
}

#[tokio::test]
async fn dispatcher_drops_datagrams_when_per_flow_queue_is_full() {
    let mut probe = queue_probe_backend();
    let harness = start_dispatcher(probe.backend, 2, Duration::from_secs(10));
    let first_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let barrier_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41001));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));

    harness
        .peer
        .send_packet(&udp_packet(first_client, server, b"hold"))
        .await
        .unwrap();
    timeout(Duration::from_secs(1), probe.first_send_started)
        .await
        .expect("first backend send should start")
        .expect("first-send signal should not be dropped");

    let queued: Vec<Vec<u8>> = (0..FLOW_QUEUE_CAPACITY)
        .map(|index| format!("queued-{index:02}").into_bytes())
        .collect();
    for payload in &queued {
        harness
            .peer
            .send_packet(&udp_packet(first_client, server, payload))
            .await
            .unwrap();
    }
    harness
        .peer
        .send_packet(&udp_packet(first_client, server, b"overflow"))
        .await
        .unwrap();

    // A second flow is an ordered barrier: when the backend observes it, the
    // dispatcher has already offered every preceding first-flow packet to its
    // full bounded queue.
    harness
        .peer
        .send_packet(&udp_packet(barrier_client, server, b"barrier"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), probe.sent.recv())
            .await
            .expect("barrier flow should reach the backend")
            .expect("backend should remain open"),
        b"barrier"
    );

    probe
        .release_first_send
        .send(())
        .expect("blocked first send should still be waiting");
    let mut observed = HashSet::new();
    for _ in 0..FLOW_QUEUE_CAPACITY + 1 {
        let payload = timeout(Duration::from_secs(1), probe.sent.recv())
            .await
            .expect("queued packet should be forwarded")
            .expect("backend should remain open");
        observed.insert(payload);
    }
    assert!(observed.contains(b"hold".as_slice()));
    for payload in queued {
        assert!(observed.contains(payload.as_slice()));
    }
    assert!(!observed.contains(b"overflow".as_slice()));

    harness
        .peer
        .send_packet(&udp_packet(first_client, server, b"after overflow"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), probe.sent.recv())
            .await
            .expect("dispatcher should continue after a queue drop")
            .expect("backend should remain open"),
        b"after overflow"
    );
    assert!(!harness.dispatcher.is_finished());

    harness.stop().await;
}
