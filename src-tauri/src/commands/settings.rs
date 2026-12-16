use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::{app_setting_definitions, SettingData, SettingInfo};

pub(crate) struct SettingsOpenRequest(AtomicBool);

impl Default for SettingsOpenRequest {
    fn default() -> Self {
        Self(AtomicBool::new(false))
    }
}

impl SettingsOpenRequest {
    pub(crate) fn request(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(crate) fn consume(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}

#[tauri::command]
pub(crate) fn get_app_setting_definitions() -> Vec<SettingInfo> {
    app_setting_definitions()
}

#[tauri::command]
pub(crate) fn get_app_setting(
    state: tauri::State<'_, Arc<AppCore>>,
    key: String,
) -> Result<SettingData, String> {
    state.setting(&key).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn update_app_setting(
    state: tauri::State<'_, Arc<AppCore>>,
    key: String,
    value: SettingData,
) -> Result<SettingData, String> {
    match state.update_setting(&key, value).await {
        Ok(value) => Ok(value),
        Err(error) => {
            tracing::error!(setting = %key, error = %error, "Failed to save setting");
            Err(error.to_string())
        }
    }
}

#[tauri::command]
pub(crate) fn consume_settings_open_request(state: tauri::State<'_, SettingsOpenRequest>) -> bool {
    state.consume()
}
