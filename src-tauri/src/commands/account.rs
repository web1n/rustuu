use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::AppStatus;

#[tauri::command]
pub(crate) async fn request_verification_code(
    state: tauri::State<'_, Arc<AppCore>>,
    phone: String,
    country: String,
) -> Result<(), String> {
    state
        .inner()
        .request_verification_code(&phone, &country)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn login_and_bind(
    state: tauri::State<'_, Arc<AppCore>>,
    phone: String,
    country: String,
    code: String,
) -> Result<AppStatus, String> {
    state
        .inner()
        .login_and_bind(&phone, &country, &code)
        .await
        .map_err(|error| error.to_string())?;
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn unbind(state: tauri::State<'_, Arc<AppCore>>) -> Result<AppStatus, String> {
    state
        .inner()
        .unbind()
        .await
        .map_err(|error| error.to_string())?;
    state
        .inner()
        .status()
        .await
        .map_err(|error| error.to_string())
}
