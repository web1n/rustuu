use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uu_proxy::{Backend, BoxStream, BoxUdpSession, Endpoint, ProxyError, UdpSession};
use uu_tun::{build_ip_stack, run_packet_io, IpStack, MemoryPacketDevice};

use super::super::{run_udp_dispatcher_with_cache, DEFAULT_UDP_CONNECT_TIMEOUT};

struct TrackingBackend {
    opened: Arc<AtomicUsize>,
    sent: mpsc::UnboundedSender<Vec<u8>>,
}

struct TrackingSession {
    sent: mpsc::UnboundedSender<Vec<u8>>,
}

struct QueueProbeState {
    first_send_started: Mutex<Option<oneshot::Sender<()>>>,
    release_first_send: Mutex<Option<oneshot::Receiver<()>>>,
    first_send_claimed: AtomicBool,
    sent: mpsc::UnboundedSender<Vec<u8>>,
}

struct QueueProbeBackend {
    state: Arc<QueueProbeState>,
}

struct QueueProbeSession {
    state: Arc<QueueProbeState>,
}

#[async_trait]
impl Backend for TrackingBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported(
            "unused in UDP flow limit test".to_owned(),
        ))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(TrackingSession {
            sent: self.sent.clone(),
        }))
    }
}

#[async_trait]
impl UdpSession for TrackingSession {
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
impl Backend for QueueProbeBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported(
            "unused in UDP queue test".to_owned(),
        ))
    }

    fn supports_udp(&self) -> bool {
        true
    }

    async fn open_udp(&self) -> Result<BoxUdpSession, ProxyError> {
        Ok(Box::new(QueueProbeSession {
            state: self.state.clone(),
        }))
    }
}

#[async_trait]
impl UdpSession for QueueProbeSession {
    async fn send_to(
        &self,
        payload: &[u8],
        _source_port: u16,
        _target: &Endpoint,
    ) -> Result<(), ProxyError> {
        if !self.state.first_send_claimed.swap(true, Ordering::SeqCst) {
            if let Some(started) = self.state.first_send_started.lock().await.take() {
                let _ = started.send(());
            }
            let release = self.state.release_first_send.lock().await.take();
            if let Some(release) = release {
                release.await.map_err(|error| {
                    ProxyError::Unsupported(format!("queue test release failed: {error}"))
                })?;
            }
        }

        self.state
            .sent
            .send(payload.to_vec())
            .map_err(|error| ProxyError::Unsupported(error.to_string()))
    }

    async fn recv_from(&self, _buffer: &mut [u8]) -> Result<(usize, Endpoint), ProxyError> {
        std::future::pending().await
    }
}

pub(super) struct DispatcherHarness {
    pub(super) peer: MemoryPacketDevice,
    cancellation: CancellationToken,
    pub(super) dispatcher: JoinHandle<io::Result<()>>,
    packet_loop: JoinHandle<io::Result<()>>,
    runner: JoinHandle<io::Result<()>>,
}

pub(super) fn start_dispatcher(
    backend: Arc<dyn Backend>,
    max_flows: usize,
    idle_timeout: Duration,
) -> DispatcherHarness {
    start_dispatcher_with_timeout(
        backend,
        max_flows,
        idle_timeout,
        DEFAULT_UDP_CONNECT_TIMEOUT,
    )
}

pub(super) fn start_dispatcher_with_timeout(
    backend: Arc<dyn Backend>,
    max_flows: usize,
    idle_timeout: Duration,
    connect_timeout: Duration,
) -> DispatcherHarness {
    let (device, peer) = MemoryPacketDevice::pair(16).unwrap();
    let IpStack {
        packets,
        runner,
        udp,
        tcp: _,
    } = build_ip_stack(1500).unwrap();
    let cancellation = CancellationToken::new();

    DispatcherHarness {
        peer,
        cancellation: cancellation.clone(),
        dispatcher: tokio::spawn(run_udp_dispatcher_with_cache(
            udp,
            backend,
            Arc::new(Default::default()),
            max_flows,
            idle_timeout,
            connect_timeout,
            cancellation,
        )),
        packet_loop: tokio::spawn(run_packet_io(device, packets)),
        runner: tokio::spawn(runner),
    }
}

impl DispatcherHarness {
    pub(super) async fn stop(self) {
        self.cancellation.cancel();
        timeout(Duration::from_secs(1), self.dispatcher)
            .await
            .expect("UDP dispatcher should stop after cancellation")
            .expect("UDP dispatcher task should not panic")
            .expect("UDP dispatcher should stop successfully");
        self.packet_loop.abort();
        self.runner.abort();
        let _ = self.packet_loop.await;
        let _ = self.runner.await;
    }
}

pub(super) fn tracking_backend() -> (
    Arc<dyn Backend>,
    Arc<AtomicUsize>,
    mpsc::UnboundedReceiver<Vec<u8>>,
) {
    let opened = Arc::new(AtomicUsize::new(0));
    let (sent, received) = mpsc::unbounded_channel();
    (
        Arc::new(TrackingBackend {
            opened: opened.clone(),
            sent,
        }),
        opened,
        received,
    )
}

pub(super) struct QueueProbe {
    pub(super) backend: Arc<dyn Backend>,
    pub(super) first_send_started: oneshot::Receiver<()>,
    pub(super) release_first_send: oneshot::Sender<()>,
    pub(super) sent: mpsc::UnboundedReceiver<Vec<u8>>,
}

pub(super) fn queue_probe_backend() -> QueueProbe {
    let (started, started_receiver) = oneshot::channel();
    let (release, release_receiver) = oneshot::channel();
    let (sent, sent_receiver) = mpsc::unbounded_channel();
    let state = Arc::new(QueueProbeState {
        first_send_started: Mutex::new(Some(started)),
        release_first_send: Mutex::new(Some(release_receiver)),
        first_send_claimed: AtomicBool::new(false),
        sent,
    });

    QueueProbe {
        backend: Arc::new(QueueProbeBackend { state }),
        first_send_started: started_receiver,
        release_first_send: release,
        sent: sent_receiver,
    }
}
