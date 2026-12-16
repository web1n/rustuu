use std::sync::Arc;

use remoc::rch;

use crate::api::{EngineStatus, EngineUpdate};
use crate::client::EngineClient;
use crate::controller::EngineController;
use crate::EngineEvent;

impl EngineController {
    pub(super) async fn supervise(self: Arc<Self>) {
        let connection = self.connect().await;
        let (client, mut updates, status) = match connection {
            Ok(connection) => connection,
            Err(error) => {
                self.set_disconnected();
                if self.started.load(std::sync::atomic::Ordering::Acquire) {
                    self.startup_error.send_replace(Some(error.clone()));
                    tracing::error!(error = %error, "Engine subprocess could not be started");
                    let _ = self.events.send(EngineEvent::Failed(error));
                }
                self.started
                    .store(false, std::sync::atomic::Ordering::Release);
                return;
            }
        };

        if !self.started.load(std::sync::atomic::Ordering::Acquire) {
            client.shutdown().await;
            client.wait_for_exit().await;
            return;
        }
        self.startup_error.send_replace(None);
        self.apply_status(status);
        let _ = self.events.send(EngineEvent::StatusChanged);
        tracing::info!("Engine subprocess connected");

        let disconnect = self.forward_events(&client, &mut updates).await;
        self.process.send_replace(None);
        if !self.started.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        self.set_disconnected();
        self.startup_error.send_replace(Some(disconnect.clone()));
        tracing::error!(error = %disconnect, "Engine IPC connection ended");
        let _ = self.events.send(EngineEvent::Failed(disconnect));
        client.terminate().await;
        self.started
            .store(false, std::sync::atomic::Ordering::Release);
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
