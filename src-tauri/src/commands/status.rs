use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::AppStatus;

#[tauri::command]
pub(crate) async fn get_status(state: tauri::State<'_, Arc<AppCore>>) -> Result<AppStatus, String> {
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn check_account_session(
    state: tauri::State<'_, Arc<AppCore>>,
) -> Result<AppStatus, String> {
    state
        .inner()
        .check_account_session()
        .await
        .map_err(|error| error.to_string())?;
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn reconnect(state: tauri::State<'_, Arc<AppCore>>) -> Result<AppStatus, String> {
    state
        .inner()
        .reconnect()
        .await
        .map_err(|error| error.to_string())?;
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}
