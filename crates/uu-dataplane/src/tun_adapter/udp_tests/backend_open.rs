use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError, UdpSession};
use uu_tun::PacketDevice;

use super::support::{start_dispatcher, start_dispatcher_with_timeout};
use super::udp_packet;

struct FirstOpenHangsBackend {
    opened: mpsc::UnboundedSender<usize>,
    attempts: AtomicUsize,
    sent: mpsc::UnboundedSender<Vec<u8>>,
}

struct FirstOpenFailsBackend {
    opened: mpsc::UnboundedSender<usize>,
    attempts: AtomicUsize,
    sent: mpsc::UnboundedSender<Vec<u8>>,
}

struct OpenTimeoutSession {
    sent: mpsc::UnboundedSender<Vec<u8>>,
}

#[async_trait]
impl Backend for FirstOpenHangsBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported(
            "TCP unused in UDP open timeout test".to_owned(),
        ))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.opened.send(attempt);
        if attempt == 1 {
            return std::future::pending().await;
        }
        Ok(Box::new(OpenTimeoutSession {
            sent: self.sent.clone(),
        }))
    }
}

#[async_trait]
impl UdpSession for OpenTimeoutSession {
    async fn send_to(
        &self,
        payload: &[u8],
        _source_port: u16,
        _target: &Endpoint,
    ) -> Result<(), ProxyError> {
        self.sent
            .send(payload.to_vec())
            .map_err(|error| ProxyError::Unsupported(error.to_string()))
    }

    async fn recv_from(&self, _buffer: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        std::future::pending().await
    }
}

#[async_trait]
impl Backend for FirstOpenFailsBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported(
            "TCP unused in UDP open failure test".to_owned(),
        ))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.opened.send(attempt);
        if attempt == 1 {
            return Err(ProxyError::Unsupported("fake backend unavailable".into()));
        }
        Ok(Box::new(OpenTimeoutSession {
            sent: self.sent.clone(),
        }))
    }
}

#[tokio::test]
async fn timed_out_backend_open_does_not_block_later_udp_flows() {
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    let (sent_tx, mut sent_rx) = mpsc::unbounded_channel();
    let backend: Arc<dyn Backend> = Arc::new(FirstOpenHangsBackend {
        opened: opened_tx,
        attempts: AtomicUsize::new(0),
        sent: sent_tx,
    });
    let harness = start_dispatcher_with_timeout(
        backend,
        1,
        Duration::from_secs(10),
        Duration::from_millis(30),
    );
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));
    let first_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41000));
    let second_client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 41001));

    harness
        .peer
        .send_packet(&udp_packet(first_client, server, b"hang"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        1
    );

    tokio::time::sleep(Duration::from_millis(60)).await;
    harness
        .peer
        .send_packet(&udp_packet(second_client, server, b"after timeout"))
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), opened_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        2
    );
    assert_eq!(
        timeout(Duration::from_secs(1), sent_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        b"after timeout"
    );

    harness.stop().await;
}

#[tokio::test]
async fn failed_backend_open_does_not_stop_later_udp_flows() {
    let (opened_tx, mut opened_rx) = mpsc::unbounded_channel();
    let (sent_tx, mut sent_rx) = mpsc::unbounded_channel();
    let backend: Arc<dyn Backend> = Arc::new(FirstOpenFailsBackend {
        opened: opened_tx,
        attempts: AtomicUsize::new(0),
        sent: sent_tx,
    });
    let harness = start_dispatcher(backend, 1, Duration::from_secs(10));
    let server = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53));

    for (port, payload) in [
        (41000, b"fails".as_slice()),
        (41001, b"recovers".as_slice()),
    ] {
        let client = SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), port));
        harness
            .peer
            .send_packet(&udp_packet(client, server, payload))
            .await
            .unwrap();
        assert_eq!(
            timeout(Duration::from_secs(1), opened_rx.recv())
                .await
                .unwrap()
                .unwrap(),
            if port == 41000 { 1 } else { 2 }
        );
    }

    assert_eq!(
        timeout(Duration::from_secs(1), sent_rx.recv())
            .await
            .unwrap()
            .unwrap(),
        b"recovers"
    );
    harness.stop().await;
}
