use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::AppStatus;

#[tauri::command]
pub(crate) async fn stop_acceleration(
    state: tauri::State<'_, Arc<AppCore>>,
) -> Result<AppStatus, String> {
    if let Err(error) = state.inner().stop_acceleration().await {
        tracing::error!(error = %error, "Failed to stop acceleration");
        return Err(error.to_string());
    }
    state.inner().status().await.map_err(|error| {
        tracing::error!(error = %error, "Failed to read status after stopping acceleration");
        error.to_string()
    })
}

#[tauri::command]
pub(crate) async fn start_acceleration(
    state: tauri::State<'_, Arc<AppCore>>,
    game_id: String,
    zone_id: String,
    server_id: Option<String>,
) -> Result<AppStatus, String> {
    if let Err(error) = state
        .inner()
        .start_acceleration(game_id, zone_id, server_id)
        .await
    {
        tracing::error!(error = %error, "Failed to start acceleration");
        return Err(error.to_string());
    }
    state.inner().status().await.map_err(|error| {
        tracing::error!(error = %error, "Failed to read status after starting acceleration");
        error.to_string()
    })
}
