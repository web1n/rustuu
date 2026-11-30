use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::AppStatus;

#[tauri::command]
pub(crate) async fn stop_acceleration(
    state: tauri::State<'_, Arc<AppCore>>,
) -> Result<AppStatus, String> {
    state
        .inner()
        .stop_acceleration()
        .await
        .map_err(|error| error.to_string())?;
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn start_acceleration(
    state: tauri::State<'_, Arc<AppCore>>,
    game_id: String,
    zone_id: String,
    server_id: Option<String>,
) -> Result<AppStatus, String> {
    state
        .inner()
        .start_acceleration(game_id, zone_id, server_id)
        .await
        .map_err(|error| error.to_string())?;
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}
