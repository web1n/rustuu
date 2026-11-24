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

    pub async fn devices(&self) -> Result<Vec<Value>, ControlClientError> {
        Ok(self.account.router_devices().await?)
    }

    pub async fn saved_device_selection(
        &self,
        selection: &DeviceSelection,
    ) -> Result<Option<crate::SavedSelection>, ControlClientError> {
        Ok(self
            .account
            .router_device_selection(&selection.device_type, &selection.device_mac)
            .await?)
    }

    pub(crate) async fn device_info(&self, mac: &str) -> Result<Value, ControlClientError> {
        let devices = self.devices().await?;
        find_device_info(&devices, mac)
    }
}

fn find_device_info(devices: &[Value], mac: &str) -> Result<Value, ControlClientError> {
    if let Some(device) = devices
        .iter()
        .filter_map(|device| device.get("deviceinfo"))
        .find(|device| {
            device
                .get("mac")
                .and_then(Value::as_str)
                .is_some_and(|value| value.eq_ignore_ascii_case(mac))
        })
        .cloned()
    {
        return Ok(device);
    }

    let available = devices
        .iter()
        .filter_map(|device| device.get("deviceinfo"))
        .filter_map(|device| device.get("mac").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(", ");
    Err(ControlClientError::DeviceNotFound {
        mac: mac.to_string(),
        available,
    })
}

#[cfg(test)]
mod tests {
    use super::find_device_info;
    use serde_json::json;

    #[test]
    fn finds_device_mac_case_insensitively() {
        let devices = vec![json!({"deviceinfo": {"mac": "AA:BB:CC:DD:EE:FF"}})];
        let device = find_device_info(&devices, "aa:bb:cc:dd:ee:ff").unwrap();
        assert_eq!(device["mac"], "AA:BB:CC:DD:EE:FF");
    }

    #[test]
    fn reports_available_devices_when_mac_is_missing() {
        let devices = vec![json!({"deviceinfo": {"mac": "11:22:33:44:55:66"}})];
        let error = find_device_info(&devices, "aa:bb:cc:dd:ee:ff").unwrap_err();
        assert!(error.to_string().contains("11:22:33:44:55:66"));
    }
}
