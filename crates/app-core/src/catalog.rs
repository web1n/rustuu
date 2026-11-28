use rustuu_control_client::{GameCatalog, SavedSelection};
use serde::Serialize;

use crate::state::AppCore;

#[derive(Debug, Clone, Serialize)]
pub struct CatalogResponse {
    pub catalog: Option<GameCatalog>,
    pub selection: Option<SavedSelection>,
}

impl AppCore {
    pub async fn game_catalog(&self) -> CatalogResponse {
        CatalogResponse {
            catalog: self.catalog.lock().await.clone(),
            selection: self.selection.lock().await.clone(),
        }
    }
}
