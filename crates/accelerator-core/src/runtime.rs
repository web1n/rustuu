use std::sync::Arc;

use tokio::sync::oneshot;
use uu_runtime::LiveSession;

use crate::events::AcceleratorEvent;
use crate::lifecycle::AcceleratorCore;
use crate::proxy::bind_listener;

impl AcceleratorCore {
    pub(crate) async fn install_session(&self, session: LiveSession) -> Result<(), String> {
        let backend = session.backend();
        self.tun_backend.replace(session.backend_for_tun());
        let mut updates = session.subscribe();
        self.proxy_backend.replace(backend);
        *self.live.lock().await = Some(session);
        self.emit(AcceleratorEvent::StatusChanged);
        let events = self.events.clone();
        tokio::spawn(async move {
            let _ = events.send(AcceleratorEvent::StatusChanged);
            while updates.changed().await.is_ok() {
                let _ = events.send(AcceleratorEvent::StatusChanged);
            }
            let _ = events.send(AcceleratorEvent::Disconnected);
        });
        Ok(())
    }

    pub(crate) async fn start_proxy(&self) {
        if self.proxy_task.lock().await.is_some() {
            return;
        }
        let (listener, address) = match bind_listener(self.proxy_port).await {
            Ok(value) => value,
            Err(error) => {
                let message = format!(
                    "failed to bind mixed proxy on port {}: {error}",
                    self.proxy_port
                );
                tracing::warn!(
                    error = %error,
                    port = self.proxy_port,
                    "Mixed proxy bind failed"
                );
                self.emit(AcceleratorEvent::ProxyFailed(message));
                return;
            }
        };
        let host = address.ip().to_string();
        tracing::info!(host = %host, port = address.port(), "Mixed proxy listening");
        *self.proxy.lock().await = Some(rustuu_common::ProxyInfo {
            host,
            port: address.port(),
        });
        let (shutdown, shutdown_rx) = oneshot::channel();
        *self.proxy_stop.lock().await = Some(shutdown);
        let proxy_state = self.proxy.clone();
        let events = self.events.clone();
        let backend = self.proxy_backend.clone();
        let task = tokio::spawn(async move {
            let failure =
                match uu_proxy::serve(listener, backend, uu_proxy::Mode::Mixed, 32, shutdown_rx)
                    .await
                {
                    Ok(()) => None,
                    Err(error) => Some(format!("mixed proxy failed: {error}")),
                };
            if let Some(error) = failure {
                tracing::warn!(error = %error, "Mixed proxy stopped");
                let _ = events.send(AcceleratorEvent::ProxyFailed(error));
            } else {
                tracing::info!("Mixed proxy stopped");
            }
            *proxy_state.lock().await = None;
            let _ = events.send(AcceleratorEvent::StatusChanged);
        });
        *self.proxy_task.lock().await = Some(task);
    }

    pub(crate) async fn stop_current(&self) {
        let has_tun = self.tun.lock().await.is_some();
        if has_tun {
            if let Err(error) = self.stop_tun().await {
                tracing::warn!(%error, "Failed to stop TUN before accelerator session shutdown");
            }
        }
        self.stop_session().await;
        self.tun_backend.replace(Arc::new(uu_proxy::DirectBackend));
    }

    pub(crate) async fn stop_session(&self) {
        self.proxy_backend
            .replace(Arc::new(uu_proxy::DirectBackend));
        let live = self.live.lock().await.take();
        if let Some(live) = live {
            live.shutdown().await;
        }
    }

    pub(crate) async fn stop_proxy(&self) {
        if let Some(shutdown) = self.proxy_stop.lock().await.take() {
            let _ = shutdown.send(());
        }
        if let Some(task) = self.proxy_task.lock().await.take() {
            let _ = task.await;
        }
        *self.proxy.lock().await = None;
    }
}
