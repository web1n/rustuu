use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rustuu_common::{AccountServiceState, AppPreferences};
use rustuu_control_client::{ControlClient, GameCatalog, SavedSelection};
use rustuu_engine_client::{EngineController, EngineEvent, EngineOptions};
use tokio::sync::{broadcast, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uu_control::ControlConfig;

use crate::account;
use crate::config::{build_runtime_config, load_settings};
use crate::events::{AppEvent, AppNotification, AppNotificationKind};

pub struct AppCore {
    pub(crate) account_state: Mutex<AccountState>,
    pub(crate) control: AsyncMutex<ControlClient>,
    pub(crate) catalog: AsyncMutex<Option<GameCatalog>>,
    pub(crate) selection: AsyncMutex<Option<SavedSelection>>,
    pub(crate) code_requested_at: AsyncMutex<Option<Instant>>,
    pub(crate) config: Option<ControlConfig>,
    pub(crate) config_error: Option<String>,
    pub(crate) config_path: PathBuf,
    pub(crate) config_write_lock: Mutex<()>,
    pub(crate) router_mac: String,
    pub(crate) preferences: Mutex<AppPreferences>,
    pub(crate) settings_write_lock: AsyncMutex<()>,
    pub(crate) accelerator: Arc<EngineController>,
    pub(crate) events: broadcast::Sender<AppEvent>,
    pub(crate) started: Mutex<bool>,
    pub(crate) account_monitor_cancel: CancellationToken,
    pub(crate) account_monitor_task: Mutex<Option<JoinHandle<()>>>,
    pub(crate) event_forwarder_cancel: CancellationToken,
    pub(crate) event_forwarder_task: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Clone)]
pub(crate) struct AccountStateSnapshot {
    pub(crate) account: Option<String>,
    pub(crate) avatar: Option<String>,
    pub(crate) service: AccountServiceState,
}

pub(crate) struct AccountState {
    pub(crate) account: Option<String>,
    pub(crate) avatar: Option<String>,
    pub(crate) service: AccountServiceState,
    pub(crate) session_valid: bool,
}

impl AccountState {
    fn snapshot(&self) -> AccountStateSnapshot {
        AccountStateSnapshot {
            account: self.account.clone(),
            avatar: self.avatar.clone(),
            service: self.service,
        }
    }
}

impl AppCore {
    pub fn load(config_path: PathBuf) -> Arc<Self> {
        Self::load_with_engine(config_path, None, false)
    }

    pub fn load_with_engine(
        config_path: PathBuf,
        engine_executable: Option<PathBuf>,
        debug: bool,
    ) -> Arc<Self> {
        let (settings, settings_error) = load_settings(&config_path);
        let (config, config_error, router_mac) = build_runtime_config(&settings);
        let config_error = match (settings_error, config_error) {
            (Some(settings), Some(config)) => Some(format!("{settings}; {config}")),
            (Some(error), None) | (None, Some(error)) => Some(error),
            (None, None) => None,
        };
        let device_id = crate::config::generate_device_id(&router_mac);
        let preferences = settings.preferences;
        let control = ControlClient::new(device_id).with_router_session(settings.sess);
        let options = EngineOptions {
            auto_system_proxy: preferences.auto_system_proxy,
            auto_tun: preferences.auto_tun,
        };
        let accelerator = EngineController::new_with_executable(
            config.clone(),
            engine_executable,
            options,
            preferences.mixed_proxy_port,
            debug,
        );
        let (events, _) = broadcast::channel(32);
        let account_monitor_cancel = CancellationToken::new();
        let event_forwarder_cancel = CancellationToken::new();
        Arc::new(Self {
            account_state: Mutex::new(AccountState {
                account: settings.account,
                avatar: settings.avatar,
                service: AccountServiceState::Unknown,
                session_valid: false,
            }),
            control: AsyncMutex::new(control),
            catalog: AsyncMutex::new(None),
            selection: AsyncMutex::new(None),
            code_requested_at: AsyncMutex::new(None),
            config,
            config_error,
            config_path,
            config_write_lock: Mutex::new(()),
            router_mac,
            preferences: Mutex::new(preferences),
            settings_write_lock: AsyncMutex::new(()),
            accelerator,
            events,
            started: Mutex::new(false),
            account_monitor_cancel,
            account_monitor_task: Mutex::new(None),
            event_forwarder_cancel,
            event_forwarder_task: Mutex::new(None),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.events.subscribe()
    }

    pub fn start(self: &Arc<Self>) {
        let mut started = self
            .started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *started {
            return;
        }
        *started = true;

        tracing::info!(
            router_type = uu_control::UU_ROUTER_TYPE,
            router_model = uu_control::UU_ROUTER_MODEL,
            router_mac = %self.router_mac,
            "Router identity"
        );
        let account_monitor =
            account::start_session_monitor(self, self.account_monitor_cancel.clone());
        *self
            .account_monitor_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(account_monitor);

        let mut updates = self.accelerator.subscribe();
        self.accelerator.start();
        let events = self.events.clone();
        let cancellation = self.event_forwarder_cancel.clone();
        let event_forwarder = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancellation.cancelled() => break,
                    event = updates.recv() => match event {
                        Ok(event) => publish_accelerator_event(&events, event),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        });
        *self
            .event_forwarder_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(event_forwarder);
    }

    pub async fn shutdown(&self) {
        *self
            .started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.account_monitor_cancel.cancel();
        self.accelerator.stop().await;
        self.event_forwarder_cancel.cancel();

        let account_monitor = self
            .account_monitor_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let event_forwarder = self
            .event_forwarder_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        for task in [account_monitor, event_forwarder].into_iter().flatten() {
            if let Err(error) = task.await {
                tracing::warn!(%error, "AppCore background task failed during shutdown");
            }
        }
    }

    pub(crate) fn set_account_service_state(&self, state: AccountServiceState) {
        let changed = self
            .account_state
            .lock()
            .map(|mut current| {
                if current.service == state {
                    false
                } else {
                    current.service = state;
                    true
                }
            })
            .unwrap_or(false);
        if changed {
            self.emit_status_changed();
        }
    }

    pub(crate) fn account_service_is_available(&self) -> bool {
        self.account_state
            .lock()
            .map(|state| state.service == AccountServiceState::Available)
            .unwrap_or(false)
    }

    pub(crate) fn account_session_is_valid(&self) -> bool {
        self.account_state
            .lock()
            .map(|state| state.session_valid)
            .unwrap_or(false)
    }

    pub(crate) fn set_account_session_valid(&self, valid: bool) {
        if let Ok(mut state) = self.account_state.lock() {
            state.session_valid = valid;
        }
    }

    pub(crate) fn account_state_snapshot(
        &self,
    ) -> Result<AccountStateSnapshot, crate::error::AppError> {
        self.account_state
            .lock()
            .map(|state| state.snapshot())
            .map_err(|_| crate::error::AppError::State("Account state lock is poisoned".into()))
    }

    pub(crate) async fn account_data_needs_refresh(&self) -> bool {
        !self.account_service_is_available() || self.catalog.lock().await.is_none()
    }

    pub(crate) fn emit_status_changed(&self) {
        let _ = self.events.send(AppEvent::StatusChanged);
    }
}

fn publish_accelerator_event(events: &broadcast::Sender<AppEvent>, event: EngineEvent) {
    let notification = match event {
        EngineEvent::Failed(message) => Some((
            AppNotificationKind::Error,
            format!("Acceleration engine failed: {message}"),
        )),
        _ => None,
    };
    let _ = events.send(AppEvent::StatusChanged);
    if let Some((kind, message)) = notification {
        let _ = events.send(AppEvent::Notification(AppNotification { kind, message }));
    }
}

#[cfg(test)]
mod tests {
    use super::AppCore;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn start_is_idempotent_and_shutdown_reaps_background_tasks() {
        let directory = tempfile::tempdir().unwrap();
        let app = AppCore::load(directory.path().join("config.json"));

        app.start();
        app.start();
        assert!(app.account_monitor_task.lock().unwrap().is_some());
        assert!(app.event_forwarder_task.lock().unwrap().is_some());

        timeout(Duration::from_secs(2), app.shutdown())
            .await
            .expect("AppCore shutdown should finish promptly");
        assert!(app.account_monitor_task.lock().unwrap().is_none());
        assert!(app.event_forwarder_task.lock().unwrap().is_none());

        app.start();
        assert!(app.account_monitor_task.lock().unwrap().is_none());
        assert!(app.event_forwarder_task.lock().unwrap().is_none());
    }
}
