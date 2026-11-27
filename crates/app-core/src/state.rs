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
use crate::events::AppEvent;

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
