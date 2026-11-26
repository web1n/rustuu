use std::sync::atomic::Ordering;
use std::sync::Arc;

use rustuu_common::AccelerationPhase;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Duration;

use uu_control::{ControlConfig, ControlConnection};

use crate::backend::{LiveBackend, LiveState};
use crate::error::RuntimeError;

mod acc;

pub(crate) use acc::open_acc_sessions;

pub(crate) const MAX_NODE_ATTEMPTS: usize = 4;
pub(crate) const ACC_REPLY_TIMEOUT: Duration = Duration::from_secs(4);
pub(crate) const ACC_NODE_TIMEOUT: Duration = Duration::from_millis(1500);
pub(crate) const ECHO_INTERVAL: Duration = Duration::from_secs(30);
pub(crate) const MAINLINK_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(20);
pub(crate) const DEVICE_LIST_INITIAL_DELAY: Duration = Duration::from_secs(60);
pub(crate) const DEVICE_LIST_INTERVAL: Duration = Duration::from_secs(60);
pub(crate) const ECHO_REPLY_TIMEOUT: Duration = Duration::from_millis(400);
const SESSION_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) type StopAccelerationReply = oneshot::Sender<Result<(), String>>;

pub struct LiveSession {
    backend: Arc<LiveBackend>,
    task: Option<JoinHandle<()>>,
    state: LiveState,
    bound_checks: mpsc::Sender<()>,
    stop_accelerations: mpsc::Sender<StopAccelerationReply>,
}

impl LiveSession {
    pub async fn start(config: ControlConfig) -> Result<Self, RuntimeError> {
        let control = ControlConnection::connect(config).await?;
        let (bound_checks, bound_check_rx) = mpsc::channel(4);
        let (stop_accelerations, stop_acceleration_rx) = mpsc::channel::<StopAccelerationReply>(4);
        let state = LiveState::new(control.is_bound());
        let task_state = state.clone();
        let task = tokio::spawn(crate::session_loop::run_session(
            control,
            task_state,
            bound_check_rx,
            stop_acceleration_rx,
        ));
        Ok(Self {
            backend: Arc::new(LiveBackend::new(state.clone())),
            task: Some(task),
            state,
            bound_checks,
            stop_accelerations,
        })
    }

    pub fn backend(&self) -> Arc<dyn uu_proxy::Backend> {
        self.backend.clone()
    }

    pub fn backend_for_tun(&self) -> Arc<dyn uu_proxy::Backend> {
        Arc::new(LiveBackend::for_tun(self.state.clone()))
    }

    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.state.updates.subscribe()
    }

    pub async fn status(&self) -> LiveStatus {
        let routing = self.state.routing.load_full();
        LiveStatus {
            bound: *self.state.bound.read().await,
            connected: self.state.connected.load(Ordering::Acquire),
            connected_nodes: routing.configs.len(),
            phase: routing.phase,
            game: routing.game.clone(),
            zone: routing.zone.clone(),
        }
    }

    pub fn request_bound_check(&self) -> Result<(), String> {
        self.bound_checks.try_send(()).map_err(|error| match error {
            mpsc::error::TrySendError::Full(()) => "bound check queue is full".to_string(),
            mpsc::error::TrySendError::Closed(()) => "control session has stopped".to_string(),
        })
    }

    pub async fn stop_acceleration(&self) -> Result<(), String> {
        let (reply, response) = oneshot::channel();
        self.stop_accelerations
            .send(reply)
            .await
            .map_err(|_| "The control session has stopped".to_string())?;
        response
            .await
            .map_err(|_| "The control session has stopped".to_string())?
    }

    pub async fn shutdown(mut self) {
        self.state.session_cancel.cancel();
        if let Some(mut task) = self.task.take() {
            match tokio::time::timeout(SESSION_SHUTDOWN_TIMEOUT, &mut task).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%error, "Control session task failed during shutdown");
                }
                Err(_) => {
                    tracing::warn!("Control session cleanup timed out; aborting task");
                    task.abort();
                    let _ = task.await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use super::{
        Duration, LiveSession, DEVICE_LIST_INITIAL_DELAY, DEVICE_LIST_INTERVAL, ECHO_INTERVAL,
        MAINLINK_KEEPALIVE_INTERVAL,
    };
    use crate::backend::{LiveBackend, LiveState};

    #[test]
    fn control_event_intervals_match_protocol_schedule() {
        assert_eq!(ECHO_INTERVAL, Duration::from_secs(30));
        assert_eq!(MAINLINK_KEEPALIVE_INTERVAL, Duration::from_secs(20));
        assert_eq!(DEVICE_LIST_INITIAL_DELAY, Duration::from_secs(60));
        assert_eq!(DEVICE_LIST_INTERVAL, Duration::from_secs(60));
    }

    #[tokio::test]
    async fn shutdown_cancels_and_waits_for_session_cleanup() {
        let state = LiveState::new(None);
        let cleaned_up = Arc::new(AtomicBool::new(false));
        let task_cancel = state.session_cancel.clone();
        let task_cleanup = cleaned_up.clone();
        let task = tokio::spawn(async move {
            task_cancel.cancelled().await;
            task_cleanup.store(true, Ordering::Release);
        });
        let (bound_checks, _) = mpsc::channel(1);
        let (stop_accelerations, _) = mpsc::channel(1);
        let session = LiveSession {
            backend: Arc::new(LiveBackend::new(state.clone())),
            task: Some(task),
            state,
            bound_checks,
            stop_accelerations,
        };

        session.shutdown().await;

        assert!(cleaned_up.load(Ordering::Acquire));
    }
}

#[derive(Debug, Clone)]
pub struct LiveStatus {
    pub bound: Option<bool>,
    pub connected: bool,
    pub connected_nodes: usize,
    pub phase: AccelerationPhase,
    pub game: Option<String>,
    pub zone: Option<String>,
}

impl LiveSession {
    pub fn is_connected(&self) -> bool {
        self.state.connected.load(Ordering::Acquire)
    }

    pub fn is_accelerating(&self) -> bool {
        self.state.routing.load().phase == AccelerationPhase::Active
    }
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        self.state.session_cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub(crate) async fn invalidate_udp_runtime(state: &LiveState) {
    let generation = state.udp_generation.fetch_add(1, Ordering::AcqRel) + 1;
    let slot = state.udp_runtime.write().await.take();
    if let Some(slot) = slot {
        slot.close();
        slot.manager.clear().await;
    }
    tracing::debug!(generation, "Invalidated live UDP runtime");
}
