pub use uu_account::{GameCatalog, GameOption, SavedSelection, ServerOption, ZoneOption};

use crate::{ControlClient, ControlClientError};

impl ControlClient {
    pub async fn game_catalog(&self, platform: &str) -> Result<GameCatalog, ControlClientError> {
        Ok(self.account.router_game_catalog(platform).await?)
    }
}
