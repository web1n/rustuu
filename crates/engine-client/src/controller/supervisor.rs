use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use remoc::rch;

use crate::api::{EngineStatus, EngineUpdate};
use crate::client::EngineClient;
use crate::controller::EngineController;
use crate::EngineEvent;

const RESTART_DELAY: Duration = Duration::from_millis(500);

impl EngineController {
    pub(super) async fn supervise(self: Arc<Self>) {
        let mut last_error: Option<String> = None;
        let mut stop_requested = self.stop_requested.subscribe();
        while self.started.load(Ordering::Acquire) {
            let connection = self.connect().await;
            match connection {
                Ok((client, mut updates, status)) => {
                    if !self.started.load(Ordering::Acquire) {
                        client.shutdown().await;
                        client.wait_for_exit().await;
                        break;
                    }
                    self.apply_status(status);
                    let _ = self.events.send(EngineEvent::StatusChanged);
                    tracing::info!("engine subprocess connected");

                    let disconnect = self.forward_events(&client, &mut updates).await;
                    self.process.send_replace(None);
                    if !self.started.load(Ordering::Acquire) {
                        break;
                    }
                    self.set_disconnected();
                    let _ = self.events.send(EngineEvent::Failed(disconnect.clone()));
                    client.terminate().await;
                    last_error = Some(disconnect);
                }
                Err(error) => {
                    if !self.started.load(Ordering::Acquire) {
                        break;
                    }
                    self.set_disconnected();
                    if last_error.as_deref() != Some(error.as_str()) {
                        tracing::warn!(%error, "engine subprocess could not be started");
                        let _ = self.events.send(EngineEvent::Failed(error.clone()));
                        last_error = Some(error);
                    }
                }
            }
            tokio::select! {
                _ = stop_requested.changed() => break,
                _ = tokio::time::sleep(RESTART_DELAY) => {}
            }
        }
    }

    async fn connect(
        &self,
    ) -> Result<
        (
            Arc<EngineClient>,
            rch::broadcast::Receiver<EngineUpdate>,
            EngineStatus,
        ),
        String,
    > {
        let executable = self.executable.as_ref().map_err(Clone::clone)?;
        let options = self.options;
        let config = self.config.clone();
        let connection = EngineClient::spawn(
            executable,
            config.as_ref(),
            options,
            self.mixed_proxy_port,
            self.debug,
            self.stop_requested.subscribe(),
        )
        .await?;
        self.process.send_replace(Some(connection.0.clone()));
        Ok(connection)
    }

    async fn forward_events(
        &self,
        client: &EngineClient,
        updates: &mut rch::broadcast::Receiver<EngineUpdate>,
    ) -> String {
        loop {
            match updates.recv().await {
                Ok(update) => self.apply_update(update),
                Err(rch::broadcast::RecvError::Lagged) => {
                    tracing::warn!("Engine event receiver lagged; requesting a snapshot");
                    match client.snapshot().await {
                        Ok(status) => self.apply_status(status),
                        Err(error) => return error,
                    }
                }
                Err(error) => return format!("engine event stream ended: {error}"),
            }
        }
    }
}
