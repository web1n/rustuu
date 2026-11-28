use rustuu_control_client::{StartAccelerationRequest, StopAccelerationRequest};

use crate::error::{AppError, AppResult};
use crate::state::AppCore;

impl AppCore {
    pub async fn start_acceleration(
        &self,
        game_id: String,
        zone_id: String,
        server_id: Option<String>,
    ) -> AppResult<()> {
        if self.accelerator.is_reconnecting() {
            return Err(AppError::Validation(
                "Wait for the acceleration service to reconnect before starting acceleration"
                    .into(),
            ));
        }
        if !self.account_service_is_available() {
            return Err(AppError::AccountServiceUnavailable);
        }
        if !self.account_session_is_valid() {
            return Err(AppError::AccountSessionInvalid);
        }
        let snapshot = self.accelerator.snapshot().await;
        if !snapshot.connected || !snapshot.bound.unwrap_or(false) {
            return Err(AppError::AccelerationServiceNotReady);
        }
        if game_id.trim().is_empty() || zone_id.trim().is_empty() {
            return Err(AppError::Validation(
                "Select a game and zone before starting acceleration".to_string(),
            ));
        }
        let catalog = self
            .catalog
            .lock()
            .await
            .clone()
            .ok_or_else(|| AppError::Validation("Game catalog is not loaded".to_string()))?;
        let device_mac = self.device_mac_for_acceleration()?;
        let request = StartAccelerationRequest {
            platform: "pc".to_string(),
            device_type: uu_control::CLIENT_DEVICE_TYPE.to_string(),
            device_mac,
            game_id,
            zone_id,
            server_id,
        };
        let mut control = self.control.lock().await;
        match control.start_acceleration(&catalog, &request).await {
            Ok(_) => {}
            Err(error) if error.is_session_expired() => {
                self.clear_account_state(&mut control).await?;
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        }
        drop(control);
        self.emit_status_changed();
        Ok(())
    }

    pub async fn stop_acceleration(&self) -> AppResult<()> {
        if !self.account_service_is_available() {
            return Err(AppError::AccountServiceUnavailable);
        }
        if !self.account_session_is_valid() {
            return Err(AppError::AccountSessionInvalid);
        }
        if !self.accelerator.snapshot().await.bound.unwrap_or(false) {
            return Err(AppError::AccelerationServiceNotReady);
        }
        let device_mac = self.device_mac_for_acceleration()?;
        let mut control = self.control.lock().await;
        match control
            .stop_acceleration(&StopAccelerationRequest { device_mac })
            .await
        {
            Ok(_) => {}
            Err(error) if error.is_session_expired() => {
                self.clear_account_state(&mut control).await?;
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        }
        drop(control);
        self.emit_status_changed();
        Ok(())
    }

    fn device_mac_for_acceleration(&self) -> AppResult<String> {
        let config = self.config.as_ref().ok_or(AppError::RouterNotConfigured)?;
        uu_control::VirtualDevice::from_router_mac(&config.router_mac, &config.router_hostname)
            .map(|device| device.mac)
            .map_err(|error| AppError::Validation(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustuu_common::AccountServiceState;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn acceleration_commands_stop_at_each_account_and_binding_gate() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let config_dir = std::env::temp_dir().join(format!(
            "rustuu-acceleration-{}-{nonce}",
            std::process::id()
        ));
        let config_path = config_dir.join("config.json");
        let app = AppCore::load(config_path);

        assert!(matches!(
            app.start_acceleration("game".into(), "zone".into(), None)
                .await,
            Err(AppError::AccountServiceUnavailable)
        ));
        assert!(matches!(
            app.stop_acceleration().await,
            Err(AppError::AccountServiceUnavailable)
        ));

        app.set_account_service_state(AccountServiceState::Available);
        assert!(matches!(
            app.start_acceleration("game".into(), "zone".into(), None)
                .await,
            Err(AppError::AccountSessionInvalid)
        ));
        assert!(matches!(
            app.stop_acceleration().await,
            Err(AppError::AccountSessionInvalid)
        ));

        app.set_account_session_valid(true);
        assert!(matches!(
            app.start_acceleration("game".into(), "zone".into(), None)
                .await,
            Err(AppError::AccelerationServiceNotReady)
        ));
        assert!(matches!(
            app.stop_acceleration().await,
            Err(AppError::AccelerationServiceNotReady)
        ));

        let _ = std::fs::remove_dir_all(config_dir);
    }
}
