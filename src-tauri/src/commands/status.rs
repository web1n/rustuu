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
