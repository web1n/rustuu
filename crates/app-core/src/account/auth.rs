use std::time::{Duration, Instant};

use rustuu_common::AccountServiceState;
use rustuu_control_client::DeviceSelection;

use crate::error::{AppError, AppResult};
use crate::state::AppCore;

use super::profile;

const CODE_COOLDOWN: Duration = Duration::from_secs(60);

impl AppCore {
    pub async fn request_verification_code(&self, phone: &str, country: &str) -> AppResult<()> {
        let mut requested_at = self.lock_code_request().await?;
        let mut control = self.control.lock().await;
        match control.request_verification_code(phone, country).await {
            Ok(()) => {}
            Err(error) if error.is_session_expired() => {
                self.clear_account_state(&mut control).await?;
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        }
        drop(control);
        self.set_account_service_state(AccountServiceState::Available);
        *requested_at = Some(Instant::now());
        Ok(())
    }

    async fn lock_code_request(&self) -> AppResult<tokio::sync::MutexGuard<'_, Option<Instant>>> {
        let requested_at = self.code_requested_at.lock().await;
        if let Some(last_request) = *requested_at {
            let elapsed = last_request.elapsed();
            if elapsed < CODE_COOLDOWN {
                let remaining = CODE_COOLDOWN.as_secs() - elapsed.as_secs();
                return Err(AppError::Validation(format!(
                    "Verification code request is too frequent; retry in {remaining} seconds"
                )));
            }
        }
        Ok(requested_at)
    }

    pub async fn login_and_bind(&self, phone: &str, country: &str, code: &str) -> AppResult<()> {
        let binding = profile::router_binding(self)?;
        let mut control = self.control.lock().await;
        let login = control.login(phone, country, code).await?;
        control.bind_router(&binding).await?;
        profile::save_router_session(self, control.router_session().map(str::to_string))?;
        let catalog = control.game_catalog("pc").await?;
        *self.catalog.lock().await = Some(catalog);
        let device_mac = profile::device_mac(self)?;
        let selection = control
            .saved_device_selection(&DeviceSelection {
                device_type: uu_control::CLIENT_DEVICE_TYPE.to_string(),
                device_mac,
            })
            .await?;
        *self.selection.lock().await = selection;
        let userinfo = control.user_info().await?;
        let account =
            profile::account_name(&login.raw, &userinfo).unwrap_or_else(|| phone.to_string());
        profile::set_account_profile(self, &userinfo, Some(account), Some(true))?;
        let router_session = control.router_session().map(str::to_string);
        drop(control);
        self.set_account_service_state(AccountServiceState::Available);
        profile::save_router_session(self, router_session)?;
        let accelerator = self.accelerator.clone();
        tokio::spawn(async move {
            if let Err(error) = accelerator.request_bound_check().await {
                tracing::debug!(%error, "Could not refresh execution binding after login");
            }
        });
        self.emit_status_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_CONFIG_ID: AtomicU64 = AtomicU64::new(0);

    fn config_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "rustuu-auth-{}-{}",
            std::process::id(),
            NEXT_CONFIG_ID.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[tokio::test]
    async fn verification_code_cooldown_rejects_before_control_request() {
        let config_dir = config_dir();
        let app = AppCore::load(config_dir.join("config.json"));
        *app.code_requested_at.lock().await = Some(Instant::now());

        let error = app
            .request_verification_code("13800138000", "86")
            .await
            .expect_err("a recent successful request must be rate limited");
        assert!(
            matches!(&error, AppError::Validation(message) if message.contains("too frequent"))
        );
        assert!(error.to_string().contains("retry in"));

        let _ = std::fs::remove_dir_all(config_dir);
    }

    #[tokio::test]
    async fn verification_code_cooldown_serializes_concurrent_requests() {
        let config_dir = config_dir();
        let app = AppCore::load(config_dir.join("config.json"));

        let mut first_request = app.lock_code_request().await.unwrap();
        let waiting_app = app.clone();
        let second_request =
            tokio::spawn(async move { waiting_app.lock_code_request().await.map(|_| ()) });
        tokio::task::yield_now().await;
        *first_request = Some(Instant::now());
        drop(first_request);

        assert!(matches!(
            second_request.await.unwrap(),
            Err(AppError::Validation(message)) if message.contains("too frequent")
        ));
        let _ = std::fs::remove_dir_all(config_dir);
    }
}
