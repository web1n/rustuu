use std::sync::Arc;

use rustuu_app_core::AppCore;
use rustuu_common::AppStatus;

#[tauri::command]
pub(crate) async fn request_verification_code(
    state: tauri::State<'_, Arc<AppCore>>,
    phone: String,
    country: String,
) -> Result<(), String> {
    match state
        .inner()
        .request_verification_code(&phone, &country)
        .await
    {
        Ok(()) => {
            tracing::info!("Verification code sent");
            Ok(())
        }
        Err(error) => {
            tracing::error!(error = %error, "Failed to request verification code");
            Err(error.to_string())
        }
    }
}

#[tauri::command]
pub(crate) async fn login_and_bind(
    state: tauri::State<'_, Arc<AppCore>>,
    phone: String,
    country: String,
    code: String,
) -> Result<AppStatus, String> {
    if let Err(error) = state.inner().login_and_bind(&phone, &country, &code).await {
        tracing::error!(error = %error, "Login failed");
        return Err(error.to_string());
    }
    state.inner().status().await.map_err(|error| {
        tracing::error!(error = %error, "Failed to read status after login");
        error.to_string()
    })
}

#[tauri::command]
pub(crate) async fn unbind(state: tauri::State<'_, Arc<AppCore>>) -> Result<AppStatus, String> {
    if let Err(error) = state.inner().unbind().await {
        tracing::error!(error = %error, "Failed to log out");
        return Err(error.to_string());
    }
    tracing::info!("Logged out");
    state.inner().status().await.map_err(|error| {
        tracing::error!(error = %error, "Failed to read status after logout");
        error.to_string()
    })
}
