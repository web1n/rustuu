use rustuu_common::{
    AccelerationPhase, AccelerationStatus, AppStatus, ConnectionState, RouterInfo,
};
use uu_control::{ControlConfig, UU_ROUTER_MODEL, UU_ROUTER_TYPE};

use crate::error::AppResult;
use crate::state::AppCore;

fn router(config: Option<&ControlConfig>) -> RouterInfo {
    let Some(config) = config else {
        return RouterInfo {
            mac: "Not configured".to_string(),
            model: "Not configured".to_string(),
            r#type: "Not configured".to_string(),
        };
    };
    RouterInfo {
        mac: config.router_mac.clone(),
        model: UU_ROUTER_MODEL.to_string(),
        r#type: UU_ROUTER_TYPE.to_string(),
    }
}

impl AppCore {
    pub async fn status(&self) -> AppResult<AppStatus> {
        let account_state = self.account_state_snapshot()?;
        let snapshot = self.accelerator.snapshot().await;
        let connection = if self.accelerator.is_reconnecting() {
            ConnectionState::Reconnecting
        } else if snapshot.connected {
            ConnectionState::Connected
        } else {
            ConnectionState::Disconnected
        };
        Ok(AppStatus {
            connection,
            account_service: account_state.service,
            is_bound: account_state.account.is_some(),
            control_bound: snapshot.bound.unwrap_or(false),
            acceleration: AccelerationStatus {
                phase: snapshot.phase,
                game: snapshot.game,
                zone: snapshot.zone,
            },
            router: router(self.config.as_ref()),
            account: account_state.account,
            avatar: account_state.avatar,
            message: self.config_error.clone().or_else(|| {
                (snapshot.phase == AccelerationPhase::Idle).then_some(
                    "Control plane has not provided a valid acceleration session or mainlink"
                        .to_string(),
                )
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn config_dir(test: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rustuu-status-{test}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[tokio::test]
    async fn initial_status_projects_disconnected_unconfigured_runtime() {
        let directory = config_dir("initial");
        let app = AppCore::load(directory.join("config.json"));

        let status = app.status().await.unwrap();

        assert!(matches!(status.connection, ConnectionState::Disconnected));
        assert_eq!(
            status.account_service,
            rustuu_common::AccountServiceState::Unknown
        );
        assert!(!status.is_bound);
        assert!(!status.control_bound);
        assert_eq!(status.acceleration.phase, AccelerationPhase::Idle);
        assert!(status
            .message
            .as_deref()
            .is_some_and(|message| message.contains("valid acceleration session")));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn invalid_router_config_is_visible_in_status() {
        let directory = config_dir("invalid");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("config.json");
        std::fs::write(&path, r#"{"router_mac":"not-a-mac"}"#).unwrap();
        let app = AppCore::load(path);

        let status = app.status().await.unwrap();

        assert_eq!(status.router.mac, "Not configured");
        assert!(status.message.as_deref().is_some_and(|message| {
            message != "Control plane has not provided a valid acceleration session or mainlink"
        }));

        let _ = std::fs::remove_dir_all(directory);
    }
}
