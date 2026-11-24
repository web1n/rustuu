use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ControlClient, ControlClientError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterBinding {
    pub router_type: String,
    pub router_mac: String,
    pub router_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceSelection {
    pub device_type: String,
    pub device_mac: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SessionStatus {
    pub logged_in: bool,
}

impl ControlClient {
    pub async fn bind_router(&mut self, binding: &RouterBinding) -> Result<(), ControlClientError> {
        self.account
            .bind_router(
                &binding.router_type,
                &binding.router_mac,
                &binding.router_model,
            )
            .await?;
        Ok(())
    }

    pub async fn check_router_session(
        &mut self,
        binding: &RouterBinding,
    ) -> Result<SessionStatus, ControlClientError> {
        let logged_in = self
            .account
            .check_router_session(&binding.router_type, &binding.router_mac)
            .await?;
        Ok(SessionStatus { logged_in })
    }

    pub async fn unbind_router(&self) -> Result<(), ControlClientError> {
        self.account.unbind_router().await?;
        Ok(())
    }

}
