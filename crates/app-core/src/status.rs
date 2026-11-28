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
