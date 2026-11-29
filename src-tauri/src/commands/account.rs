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
