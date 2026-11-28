use crate::error::{AppError, AppResult};
use crate::state::AppCore;

impl AppCore {
    pub async fn reconnect(&self) -> AppResult<()> {
        self.accelerator
            .reconnect()
            .await
            .map_err(AppError::Session)?;
        self.emit_status_changed();
        Ok(())
    }
}
