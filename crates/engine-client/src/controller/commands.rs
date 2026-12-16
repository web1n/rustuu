use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::controller::EngineController;
use crate::EngineEvent;

impl EngineController {
    pub async fn request_bound_check(&self) -> Result<(), String> {
        let client = { self.process.borrow().clone() }
            .ok_or_else(|| "engine process is not connected".to_string())?;
        client.request_bound_check().await
    }

    pub async fn reconnect(self: &Arc<Self>) -> Result<(), String> {
        if self.process.borrow().is_none() {
            self.start();
        }
        self.reconnecting.store(true, Ordering::Release);
        let _ = self.events.send(EngineEvent::Reconnecting);
        let client = match self.wait_for_client().await {
            Ok(client) => client,
            Err(error) => {
                self.reconnecting.store(false, Ordering::Release);
                let _ = self.events.send(EngineEvent::Failed(error.clone()));
                return Err(error);
            }
        };
        match client.reconnect().await {
            Ok(()) => {
                if let Ok(status) = client.snapshot().await {
                    self.apply_status(status);
                }
                Ok(())
            }
            Err(error) => {
                if let Ok(status) = client.snapshot().await {
                    self.apply_status(status);
                }
                self.reconnecting.store(false, Ordering::Release);
                tracing::error!(error = %error, "Engine reconnect failed");
                let _ = self.events.send(EngineEvent::Failed(error.clone()));
                Err(error)
            }
        }
    }
}
