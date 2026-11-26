use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc, Mutex as StdMutex,
};

use tokio::sync::{broadcast, oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uu_control::ControlConfig;
use uu_runtime::LiveSession;

use crate::events::AcceleratorEvent;
use crate::proxy::BackendSlot;
use crate::state::TunLifecycle;
use crate::tun::TunTunnel;

const RECONNECT_ATTEMPTS: usize = 5;
const RECONNECT_DELAY: tokio::time::Duration = tokio::time::Duration::from_secs(1);

pub struct AcceleratorCore {
    pub(crate) config: Option<ControlConfig>,
    pub(crate) live: Arc<Mutex<Option<LiveSession>>>,
    pub(crate) tun: Mutex<Option<TunTunnel>>,
    pub(crate) tun_status: Arc<AtomicU8>,
    pub(crate) proxy: Arc<Mutex<Option<rustuu_common::ProxyInfo>>>,
    pub(crate) proxy_backend: Arc<BackendSlot>,
    pub(crate) tun_backend: Arc<BackendSlot>,
    pub(crate) proxy_port: u16,
    pub(crate) reconnecting: AtomicBool,
    pub(crate) started: AtomicBool,
    pub(crate) startup_cancel: CancellationToken,
    start_gate: StdMutex<()>,
    transition: Mutex<()>,
    reconnect_lock: Mutex<()>,
    pub(crate) proxy_stop: Mutex<Option<oneshot::Sender<()>>>,
    pub(crate) proxy_task: Mutex<Option<JoinHandle<()>>>,
    pub(crate) events: broadcast::Sender<AcceleratorEvent>,
}

impl AcceleratorCore {
    pub fn new(config: Option<ControlConfig>) -> Arc<Self> {
        Self::new_with_proxy_port(config, rustuu_common::DEFAULT_MIXED_PROXY_PORT)
    }

    pub fn new_with_proxy_port(config: Option<ControlConfig>, proxy_port: u16) -> Arc<Self> {
        let (events, _) = broadcast::channel(32);
        Arc::new(Self {
            config,
            live: Arc::new(Mutex::new(None)),
            tun: Mutex::new(None),
            tun_status: Arc::new(AtomicU8::new(TunLifecycle::Idle.as_u8())),
            proxy: Arc::new(Mutex::new(None)),
            proxy_backend: BackendSlot::new(),
            tun_backend: BackendSlot::new(),
            proxy_port,
            reconnecting: AtomicBool::new(false),
            started: AtomicBool::new(false),
            startup_cancel: CancellationToken::new(),
            start_gate: StdMutex::new(()),
            transition: Mutex::new(()),
            reconnect_lock: Mutex::new(()),
            proxy_stop: Mutex::new(None),
            proxy_task: Mutex::new(None),
            events,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AcceleratorEvent> {
        self.events.subscribe()
    }

    pub fn start(self: &Arc<Self>) {
        let _start_gate = self.start_gate.lock().unwrap();
        if self.startup_cancel.is_cancelled() {
            return;
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let core = self.clone();
        tokio::spawn(async move {
            if !core.started.load(Ordering::Acquire) {
                return;
            }
            if let Err(error) = core.start_once().await {
                if !core.started.load(Ordering::Acquire) {
                    return;
                }
                tracing::error!(error = %error, "Accelerator startup failed");
                core.emit(AcceleratorEvent::Failed(error.clone()));
                if let Err(error) = core.reconnect().await {
                    if !core.started.load(Ordering::Acquire) {
                        return;
                    }
                    tracing::error!(error = %error, "Accelerator reconnect failed");
                    core.emit(AcceleratorEvent::Failed(error));
                }
                return;
            }
            loop {
                if !core.wait_for_disconnect().await {
                    return;
                }
                if let Err(error) = core.reconnect_if_disconnected().await {
                    core.emit(AcceleratorEvent::Failed(error));
                    return;
                }
            }
        });
    }

    pub async fn reconnect(&self) -> Result<(), String> {
        self.reconnect_with(true).await
    }

    async fn reconnect_if_disconnected(&self) -> Result<(), String> {
        self.reconnect_with(false).await
    }

    async fn reconnect_with(&self, force: bool) -> Result<(), String> {
        let _reconnect = self.reconnect_lock.lock().await;
        self.reconnect_locked(force).await
    }

    async fn reconnect_locked(&self, force: bool) -> Result<(), String> {
        if !self.started.load(Ordering::Acquire) {
            return Err("accelerator is not running".into());
        }
        if !force && self.snapshot().await.connected {
            return Ok(());
        }
        self.reconnecting.store(true, Ordering::Release);
        self.emit(AcceleratorEvent::Reconnecting);
        {
            let _transition = self.transition.lock().await;
            self.stop_session().await;
        }
        let mut last_error = "Reconnect failed".to_string();
        for attempt in 1..=RECONNECT_ATTEMPTS {
            if attempt > 1 {
                tokio::select! {
                    _ = self.startup_cancel.cancelled() => break,
                    _ = tokio::time::sleep(RECONNECT_DELAY) => {}
                }
            }
            if !self.started.load(Ordering::Acquire) {
                break;
            }
            match self.start_once().await {
                Ok(()) => {
                    self.reconnecting.store(false, Ordering::Release);
                    self.emit(AcceleratorEvent::StatusChanged);
                    return Ok(());
                }
                Err(error) => {
                    last_error = error;
                    if self.startup_cancel.is_cancelled() {
                        break;
                    }
                    tracing::warn!(
                        attempt,
                        max_attempts = RECONNECT_ATTEMPTS,
                        error = %last_error,
                        "Accelerator reconnect attempt failed"
                    );
                    let _transition = self.transition.lock().await;
                    self.stop_session().await;
                }
            }
        }
        self.reconnecting.store(false, Ordering::Release);
        if !self.started.load(Ordering::Acquire) || self.startup_cancel.is_cancelled() {
            return Err("accelerator reconnect cancelled".into());
        }
        self.emit(AcceleratorEvent::Failed(last_error.clone()));
        Err(last_error)
    }

    pub async fn start_tun(&self) -> Result<(), String> {
        if !self.started.load(Ordering::Acquire) {
            return Err("accelerator is not running".into());
        }
        if self.reconnecting.load(Ordering::Acquire) {
            return Err("accelerator is reconnecting".into());
        }
        {
            let live = self.live.lock().await;
            let session = live
                .as_ref()
                .ok_or_else(|| "control session is not running".to_string())?;
            if !session.is_connected() {
                return Err("control session is disconnected".to_string());
            }
        }
        let backend: Arc<dyn uu_proxy::Backend> = self.tun_backend.clone();

        let mut tun = self.tun.lock().await;
        if !self.started.load(Ordering::Acquire) {
            return Err("accelerator is not running".into());
        }
        if self.reconnecting.load(Ordering::Acquire) {
            return Err("accelerator is reconnecting".into());
        }
        if let Some(current) = tun.as_mut() {
            if current.is_running() {
                return Ok(());
            }
            let result = current.stop().await;
            if current.cleanup_complete() {
                tun.take();
            }
            result?;
        }
        if TunLifecycle::from_u8(self.tun_status.load(Ordering::Acquire))
            == TunLifecycle::CleanupPending
        {
            return Err("TUN route cleanup is still pending".into());
        }
        self.tun_status
            .store(TunLifecycle::Idle.as_u8(), Ordering::Release);
        match TunTunnel::start(backend, self.events.clone(), self.tun_status.clone()).await {
            Ok(tunnel) => *tun = Some(tunnel),
            Err(error) => {
                if TunLifecycle::from_u8(self.tun_status.load(Ordering::Acquire))
                    != TunLifecycle::CleanupPending
                {
                    self.tun_status
                        .store(TunLifecycle::Failed.as_u8(), Ordering::Release);
                }
                self.emit(AcceleratorEvent::StatusChanged);
                return Err(error);
            }
        }
        self.emit(AcceleratorEvent::StatusChanged);
        Ok(())
    }

    pub async fn stop_tun(&self) -> Result<(), String> {
        let mut tun = self.tun.lock().await;
        if let Some(current) = tun.as_mut() {
            let result = current.stop().await;
            if current.cleanup_complete() {
                tun.take();
            }
            self.emit(AcceleratorEvent::StatusChanged);
            if let Err(error) = &result {
                self.emit(AcceleratorEvent::TunFailed(error.clone()));
            }
            result?;
        } else if TunLifecycle::from_u8(self.tun_status.load(Ordering::Acquire))
            == TunLifecycle::CleanupPending
        {
            let error = "TUN route cleanup is still pending";
            self.emit(AcceleratorEvent::TunFailed(error.to_string()));
            return Err(error.into());
        }
        Ok(())
    }

    pub async fn stop(&self) {
        {
            let _start_gate = self.start_gate.lock().unwrap();
            self.started.store(false, Ordering::Release);
            self.startup_cancel.cancel();
        }
        let _transition = self.transition.lock().await;
        self.stop_current().await;
        self.stop_proxy().await;
        self.emit(AcceleratorEvent::StatusChanged);
    }

    pub fn is_reconnecting(&self) -> bool {
        self.reconnecting.load(Ordering::Acquire)
    }

    async fn start_once(&self) -> Result<(), String> {
        let _transition = self.transition.lock().await;
        if !self.started.load(Ordering::Acquire) {
            return Err("accelerator startup cancelled".into());
        }
        self.start_proxy().await;
        let config = self
            .config
            .clone()
            .ok_or_else(|| "Router MAC is not configured".to_string())?;
        tracing::info!("Starting live accelerator session");
        let session = tokio::select! {
            _ = self.startup_cancel.cancelled() => return Err("accelerator startup cancelled".into()),
            result = LiveSession::start(config) => result.map_err(|error| error.to_string())?,
        };
        if !self.started.load(Ordering::Acquire) {
            return Err("accelerator startup cancelled".into());
        }
        self.install_session(session).await
    }

    pub(crate) fn emit(&self, event: AcceleratorEvent) {
        let _ = self.events.send(event);
    }
}
