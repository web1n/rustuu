use std::sync::Arc;

use rustuu_app_core::{AppCore, CatalogResponse};

#[tauri::command]
pub(crate) async fn get_game_catalog(
    state: tauri::State<'_, Arc<AppCore>>,
) -> Result<CatalogResponse, String> {
    Ok(state.inner().game_catalog().await)
}
