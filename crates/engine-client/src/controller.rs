mod commands;
mod status;
mod supervisor;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use uu_control::ControlConfig;

use crate::client::EngineClient;
use crate::{EngineEvent, EngineOptions, EngineSnapshot};

const CLIENT_START_TIMEOUT: Duration = Duration::from_secs(30);

pub struct EngineController {
    pub(super) config: Option<ControlConfig>,
    pub(super) mixed_proxy_port: u16,
    pub(super) options: EngineOptions,
    pub(super) debug: bool,
    pub(super) executable: Result<PathBuf, String>,
    pub(super) process: watch::Sender<Option<Arc<EngineClient>>>,
    pub(super) startup_error: watch::Sender<Option<String>>,
    pub(super) snapshot: watch::Sender<EngineSnapshot>,
    pub(super) events: broadcast::Sender<EngineEvent>,
    pub(super) reconnecting: AtomicBool,
    pub(super) started: AtomicBool,
    pub(super) stop_requested: watch::Sender<bool>,
    pub(super) supervisor: Mutex<Option<JoinHandle<()>>>,
}

impl EngineController {
    pub fn new(config: Option<ControlConfig>) -> Arc<Self> {
        Self::new_with_executable(
            config,
            None,
            EngineOptions::default(),
            crate::DEFAULT_MIXED_PROXY_PORT,
            false,
        )
    }

    pub fn new_with_executable(
        config: Option<ControlConfig>,
        bundled_executable: Option<PathBuf>,
        options: EngineOptions,
        mixed_proxy_port: u16,
        debug: bool,
    ) -> Arc<Self> {
        let (process, _) = watch::channel(None);
        let (startup_error, _) = watch::channel(None);
        let (snapshot, _) = watch::channel(EngineSnapshot::default());
        let (events, _) = broadcast::channel(32);
        let (stop_requested, _) = watch::channel(false);
        let executable = bundled_executable
            .filter(|path| path.is_file())
            .map(Ok)
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .map(|path| {
                        path.with_file_name(format!(
                            "rustuu-engine{}",
                            std::env::consts::EXE_SUFFIX
                        ))
                    })
                    .map_err(|error| format!("failed to locate rustuu-engine: {error}"))
            });
        Arc::new(Self {
            config,
            mixed_proxy_port,
            options,
            debug,
            executable,
            process,
            startup_error,
            snapshot,
            events,
            reconnecting: AtomicBool::new(false),
            started: AtomicBool::new(false),
            stop_requested,
            supervisor: Mutex::new(None),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }

    pub fn start(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop_requested.send_replace(false);
        self.startup_error.send_replace(None);
        tracing::info!("Starting engine controller");
        let controller = self.clone();
        let supervisor = tokio::spawn(async move {
            controller.supervise().await;
        });
        if let Ok(mut slot) = self.supervisor.lock() {
            *slot = Some(supervisor);
        } else {
            supervisor.abort();
        }
    }

    pub async fn stop(&self) {
        self.started.store(false, Ordering::Release);
        self.stop_requested.send_replace(true);
        let client = self.process.send_replace(None);
        if let Some(client) = client.as_ref() {
            client.shutdown().await;
            client.wait_for_exit().await;
        }
        let supervisor = self.supervisor.lock().ok().and_then(|mut slot| slot.take());
        if let Some(supervisor) = supervisor {
            let _ = supervisor.await;
        }
        self.set_disconnected();
        tracing::info!("Engine controller stopped");
    }

    pub async fn snapshot(&self) -> EngineSnapshot {
        self.snapshot.borrow().clone()
    }

    pub fn is_reconnecting(&self) -> bool {
        self.reconnecting.load(Ordering::Acquire)
    }

    pub(super) async fn wait_for_client(&self) -> Result<Arc<EngineClient>, String> {
        let mut process = self.process.subscribe();
        let mut startup_error = self.startup_error.subscribe();
        tokio::time::timeout(CLIENT_START_TIMEOUT, async {
            loop {
                if let Some(client) = process.borrow().clone() {
                    return Ok(client);
                }
                if let Some(error) = startup_error.borrow().clone() {
                    return Err(error);
                }
                if !self.started.load(Ordering::Acquire) {
                    return Err(startup_error
                        .borrow()
                        .clone()
                        .unwrap_or_else(|| "engine controller is not running".to_string()));
                }
                tokio::select! {
                    changed = process.changed() => {
                        changed.map_err(|_| "engine process channel closed".to_string())?;
                    }
                    changed = startup_error.changed() => {
                        changed.map_err(|_| "engine startup status channel closed".to_string())?;
                    }
                }
            }
        })
        .await
        .map_err(|_| "engine process startup timed out".to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[tokio::test(start_paused = true)]
    async fn stop_interrupts_supervisor_restart_backoff() {
        let mut controller = EngineController::new(None);
        Arc::get_mut(&mut controller)
            .expect("controller should not be shared before start")
            .executable = Err("forced startup failure".into());
        let mut events = controller.subscribe();
        controller.start();

        timeout(Duration::from_secs(1), async {
            loop {
                if matches!(events.recv().await, Ok(EngineEvent::Failed(_))) {
                    break;
                }
            }
        })
        .await
        .expect("supervisor should report its failed start");

        timeout(Duration::from_millis(499), controller.stop())
            .await
            .expect("stop should cancel the 500 ms restart wait")
    }
}
