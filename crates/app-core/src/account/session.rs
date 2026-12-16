use rustuu_common::AccountServiceState;
use rustuu_control_client::DeviceSelection;

use crate::error::{AppError, AppResult};
use crate::state::AppCore;

use super::profile;

impl AppCore {
    pub async fn check_account_session(&self) -> AppResult<()> {
        self.check_account_session_inner(true).await
    }

    pub(crate) async fn check_account_session_for_monitor(
        &self,
        refresh_account_data: bool,
    ) -> AppResult<()> {
        self.check_account_session_inner(refresh_account_data).await
    }

    async fn check_account_session_inner(&self, refresh_account_data: bool) -> AppResult<()> {
        let binding = profile::router_binding(self)?;
        let mut control = self.control.lock().await;
        let logged_in = match control.check_router_session(&binding).await {
            Ok(status) => {
                if status.logged_in {
                    self.set_account_session_valid(true);
                }
                status.logged_in
            }
            Err(error) if error.is_session_expired() => {
                self.clear_account_state(&mut control).await?;
                self.set_account_service_state(AccountServiceState::Available);
                return Ok(());
            }
            Err(error) => {
                self.set_account_service_state(AccountServiceState::Unavailable);
                return Err(error.into());
            }
        };
        if !logged_in {
            self.clear_account_state(&mut control).await?;
            self.set_account_service_state(AccountServiceState::Available);
            return Ok(());
        }
        profile::save_router_session(self, control.router_session().map(str::to_string))?;
        if !refresh_account_data {
            self.set_account_service_state(AccountServiceState::Available);
            return Ok(());
        }
        match self.refresh_account_data(&mut control).await {
            Ok(()) => {
                self.set_account_service_state(AccountServiceState::Available);
                Ok(())
            }
            Err(error) => {
                self.set_account_service_state(AccountServiceState::Unavailable);
                Err(error)
            }
        }
    }

    pub(crate) async fn has_router_session(&self) -> bool {
        self.control.lock().await.router_session().is_some()
    }

    pub async fn unbind(&self) -> AppResult<()> {
        let mut control = self.control.lock().await;
        let remote_error = match control.unbind_router().await {
            Ok(()) => None,
            Err(error) if error.is_session_expired() => None,
            Err(error) => Some(error),
        };
        self.clear_account_state(&mut control).await?;
        match remote_error {
            Some(error) => {
                self.set_account_service_state(AccountServiceState::Unavailable);
                Err(error.into())
            }
            None => {
                self.set_account_service_state(AccountServiceState::Available);
                Ok(())
            }
        }
    }

    async fn refresh_account_data(
        &self,
        control: &mut rustuu_control_client::ControlClient,
    ) -> AppResult<()> {
        let userinfo = match control.user_info().await {
            Ok(userinfo) => userinfo,
            Err(error) if error.is_session_expired() => {
                self.clear_account_state(control).await?;
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        profile::set_account_profile(self, &userinfo, None, None)?;
        profile::save_router_session(self, control.router_session().map(str::to_string))?;
        match control.game_catalog("pc").await {
            Ok(catalog) => {
                *self.catalog.lock().await = Some(catalog);
                let device_mac = profile::device_mac(self)?;
                match control
                    .saved_device_selection(&DeviceSelection {
                        device_type: uu_control::CLIENT_DEVICE_TYPE.to_string(),
                        device_mac,
                    })
                    .await
                {
                    Ok(selection) => *self.selection.lock().await = selection,
                    Err(error) if error.is_session_expired() => {
                        self.clear_account_state(control).await?
                    }
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            "Saved game selection refresh failed"
                        )
                    }
                }
            }
            Err(error) if error.is_session_expired() => self.clear_account_state(control).await?,
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub(crate) async fn clear_account_state(
        &self,
        control: &mut rustuu_control_client::ControlClient,
    ) -> AppResult<()> {
        control.clear_sessions();
        {
            let mut state = self
                .account_state
                .lock()
                .map_err(|_| AppError::State("Account state lock is poisoned".into()))?;
            state.session_valid = false;
            state.account = None;
            state.avatar = None;
        }
        *self.catalog.lock().await = None;
        *self.selection.lock().await = None;
        profile::save_router_session(self, None)?;
        self.emit_status_changed();
        Ok(())
    }
}
