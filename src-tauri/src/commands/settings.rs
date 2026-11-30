use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::{app_setting_definitions, SettingData, SettingInfo};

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
    state
        .update_setting(&key, value)
        .await
        .map_err(|error| error.to_string())
}
